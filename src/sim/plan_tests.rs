use super::*;
use crate::sim::predictor::{OutcomeProbs, Predictor, outcome_index};
use crate::sim::state::PITCH_LIMIT_STEPS;

/// A model that gives the same distribution for every window.
struct Fixed(OutcomeProbs);

impl OutcomeModel for Fixed {
    fn outcome_probs(
        &self,
        _context: &InputContext,
        _window_tick: u64,
    ) -> OutcomeProbs {
        return self.0;
    }
}

fn probs(pairs: &[(Option<Action>, f32)]) -> OutcomeProbs {
    let mut probs = [0.0; OUTCOMES];
    for &(outcome, prob) in pairs {
        probs[outcome_index(outcome)] = prob;
    }
    return probs;
}

fn limits(windows: u8) -> PlanLimits {
    return PlanLimits {
        windows,
        beam: MAX_BEAM,
        min_prob: 0.001,
    };
}

#[test]
fn actions_with_the_same_effect_merge_into_one_branch() {
    let mut root = WorldState::default();
    for _ in 0..PITCH_LIMIT_STEPS {
        root = root.apply(Action::PitchUp);
    }
    let model = Fixed(probs(&[(None, 0.5), (Some(Action::PitchUp), 0.5)]));
    let mut planner = Planner::new();
    let branches = planner.plan(
        root,
        Phase::Open,
        InputContext::default(),
        0,
        &model,
        limits(1),
    );

    // PitchUp does nothing at the limit, so both outcomes lead to the same ticked state.
    assert_eq!(branches.len(), 1);
    assert_eq!(branches[0].state, root.tick());
    assert!((branches[0].prob - 1.0).abs() < 1e-6);
}

#[test]
fn next_window_ranks_before_deeper_windows() {
    let model = Fixed(probs(&[(None, 0.9), (Some(Action::YawLeft), 0.1)]));
    let mut planner = Planner::new();
    let root = WorldState::default();
    let branches = planner.plan(
        root,
        Phase::Open,
        InputContext::default(),
        0,
        &model,
        limits(3),
    );

    let windows: Vec<u8> = branches.iter().map(|b| b.window).collect();
    let mut sorted = windows.clone();
    sorted.sort();
    assert_eq!(windows, sorted);
    let yaw = root.apply(Action::YawLeft);
    assert!(branches.iter().any(|b| b.window == 0 && b.state == yaw));
    // Yaw and tick commute, so "yaw then tick" is also reached through window 1 and merges.
    let merged = branches.iter().find(|b| b.state == yaw.tick()).unwrap();
    assert_eq!(merged.window, 0);
    assert!((merged.prob - (0.1 + 0.9 * 0.1)).abs() < 1e-5);
    assert!(branches.iter().all(|b| b.state != root));
}

#[test]
fn idle_chain_is_always_planned_as_a_fallback() {
    // A model sure of a key every window still leaves the "no key" tick frames in the plan.
    let model = Fixed(probs(&[(Some(Action::YawRight), 1.0)]));
    let mut planner = Planner::new();
    let root = WorldState::default();
    let branches = planner.plan(
        root,
        Phase::Open,
        InputContext::default(),
        0,
        &model,
        limits(3),
    );
    let mut idle = root;
    for window in 0..3 {
        idle = idle.tick();
        let fallback = branches.iter().find(|b| b.state == idle).unwrap();
        assert_eq!(fallback.window, window);
    }
}

#[test]
fn seen_phase_only_ticks_the_current_window() {
    let model = Fixed(probs(&[(Some(Action::YawRight), 1.0)]));
    let mut planner = Planner::new();
    let root = WorldState::default().apply(Action::DollyIn);
    let branches = planner.plan(
        root,
        Phase::Seen(Action::DollyIn),
        InputContext::default(),
        0,
        &model,
        limits(1),
    );
    assert_eq!(branches.len(), 1);
    assert_eq!(branches[0].state, root.tick());
}

#[test]
fn plan_stays_within_bounds_for_a_flat_model() {
    let model = Fixed([1.0 / OUTCOMES as f32; OUTCOMES]);
    let mut planner = Planner::new();
    let branches = planner.plan(
        WorldState::default(),
        Phase::Open,
        InputContext::default(),
        0,
        &model,
        PlanLimits {
            windows: 200,
            beam: 1_000,
            min_prob: 0.0,
        },
    );
    assert!(branches.len() <= MAX_BRANCHES);
    assert!(branches.iter().all(|b| b.window < MAX_WINDOWS));
    assert!(planner.hyps.len() <= MAX_BEAM);
    assert_eq!(planner.branches.capacity(), MAX_BRANCHES);
}

#[test]
fn planner_runs_with_the_learned_predictor() {
    let predictor = Predictor::new();
    let mut planner = Planner::new();
    let branches = planner.plan(
        WorldState::default(),
        Phase::Open,
        InputContext::default(),
        0,
        &predictor,
        limits(4),
    );
    // With an idle prior the most likely branch is the plain next tick.
    let top = branches
        .iter()
        .max_by(|a, b| a.prob.total_cmp(&b.prob))
        .unwrap();
    assert_eq!(top.state, WorldState::default().tick());
}

fn budget(max_jobs: usize) -> Budget {
    return Budget {
        to_first_deadline: Duration::from_millis(30),
        tick: Duration::from_millis(32),
        render_estimate: Duration::from_millis(20),
        max_jobs,
    };
}

fn chain(count: usize) -> Vec<Branch> {
    let mut state = WorldState::default();
    let mut branches = Vec::new();
    for window in 0..count {
        state = state.tick();
        branches.push(Branch {
            state,
            window: window as u8,
            prob: 1.0,
            from_input: false,
        });
    }
    return branches;
}

#[test]
fn admission_respects_deadlines_and_lanes() {
    let branches = chain(6);
    let mut out = Vec::with_capacity(16);
    admit(
        &branches,
        budget(16),
        &[Duration::ZERO],
        |_| false,
        &mut out,
    );
    // One lane, 20 ms each: starts at 0, 20, 40, 60, 80, 100 against deadlines 30 + 32 w.
    // Every start is before its deadline (30, 62, 94, 126, 158, 190), so all six fit.
    assert_eq!(out, vec![0, 1, 2, 3, 4, 5]);

    let busy = [Duration::from_millis(100)];
    admit(&branches, budget(16), &busy, |_| false, &mut out);
    // The lane is busy for 100 ms, so windows 0 to 2 are already too late.
    assert_eq!(out, vec![3, 4, 5]);
}

#[test]
fn admission_is_bounded_and_skips_available_frames() {
    let branches = chain(6);
    let lanes = [Duration::ZERO; 4];
    let mut out = Vec::with_capacity(16);
    admit(&branches, budget(2), &lanes, |_| false, &mut out);
    assert_eq!(out.len(), 2);

    let first = branches[0].state;
    admit(&branches, budget(16), &lanes, |s| *s == first, &mut out);
    assert!(!out.contains(&0));

    let mut small = Vec::with_capacity(1);
    admit(&branches, budget(16), &lanes, |_| false, &mut small);
    assert_eq!(small.len(), 1);
    assert_eq!(small.capacity(), 1);
}

#[test]
fn forced_rate_is_close_to_target_and_stable() {
    let mut branches = chain(MAX_BRANCHES);
    let original = branches.clone();
    force_hit_rate(&mut branches, 400, 7);
    let kept = branches
        .iter()
        .zip(&original)
        .filter(|(a, b)| a.state == b.state)
        .count();
    assert!((8..=32).contains(&kept), "kept {kept} of {MAX_BRANCHES}");

    let mut again = original.clone();
    force_hit_rate(&mut again, 400, 7);
    assert_eq!(again, branches);
}
