use crate::sim::predictor::{InputContext, OUTCOMES, OutcomeModel, outcome_action};
use crate::sim::rng::mix64;
use crate::sim::state::{Action, WorldState, YAW_STEPS_PER_TURN};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

pub const MAX_BRANCHES: usize = 48;
pub const MAX_BEAM: usize = 16;
/// Deep enough for a remote host to plan one 250 ms round trip ahead at 32 ms ticks.
pub const MAX_WINDOWS: u8 = 12;
pub const MAX_WORKERS: usize = 16;

/// One future state that may need a frame, with its deadline window and probability.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Branch {
    pub state: WorldState,
    /// Tick windows from now: 0 is the window before the next tick.
    pub window: u8,
    pub prob: f32,
    /// True when the state appears the moment a key event arrives, not at a tick.
    pub from_input: bool,
}

/// Whether the current tick window already had a key event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Open,
    Seen(Action),
}

#[derive(Clone, Copy, Debug)]
pub struct PlanLimits {
    pub windows: u8,
    pub beam: usize,
    pub min_prob: f32,
}

#[derive(Clone, Copy)]
struct Hypothesis {
    state: WorldState,
    context: InputContext,
    prob: f32,
}

/// Expands likely futures into a bounded, ranked branch list. Buffers are reused across
/// calls, so planning does not allocate after the first call.
pub struct Planner {
    hyps: Vec<Hypothesis>,
    next: Vec<Hypothesis>,
    branches: Vec<Branch>,
}

impl Planner {
    /// A placeholder with no buffers, used while the real planner is borrowed.
    pub fn new_empty() -> Self {
        return Self {
            hyps: Vec::new(),
            next: Vec::new(),
            branches: Vec::new(),
        };
    }

    pub fn new() -> Self {
        return Self {
            hyps: Vec::with_capacity(MAX_BEAM),
            next: Vec::with_capacity(MAX_BEAM * OUTCOMES),
            branches: Vec::with_capacity(MAX_BRANCHES),
        };
    }

    /// Ranks distinct future states: earlier windows first, then input states, then by
    /// probability. Actions with the same effect merge into one branch.
    pub fn plan(
        &mut self,
        root: WorldState,
        phase: Phase,
        context: InputContext,
        window_tick: u64,
        model: &dyn OutcomeModel,
        limits: PlanLimits,
    ) -> &[Branch] {
        self.branches.clear();
        self.hyps.clear();
        self.hyps.push(Hypothesis {
            state: root,
            context,
            prob: 1.0,
        });
        let windows = limits.windows.min(MAX_WINDOWS);
        let beam = limits.beam.clamp(1, MAX_BEAM);

        for window in 0..windows {
            self.next.clear();
            for index in 0..self.hyps.len() {
                let hyp = self.hyps[index];
                let seen = if window == 0 { phase } else { Phase::Open };
                self.expand(root, hyp, seen, window, window_tick, model, limits);
            }
            keep_top(&mut self.next, beam);
            std::mem::swap(&mut self.hyps, &mut self.next);
        }

        // Tick frames are hard deadlines. A key near a tick boundary can land in either
        // window, so the "no key" chain is always kept as a fallback, ranked last in its window.
        let mut idle = root;
        for window in 0..windows {
            idle = idle.tick();
            ensure_branch(&mut self.branches, root, idle, window);
        }

        self.branches.sort_by(|a, b| {
            a.window
                .cmp(&b.window)
                .then(b.from_input.cmp(&a.from_input))
                .then(b.prob.total_cmp(&a.prob))
        });
        return &self.branches;
    }

    fn expand(
        &mut self,
        root: WorldState,
        hyp: Hypothesis,
        seen: Phase,
        window: u8,
        window_tick: u64,
        model: &dyn OutcomeModel,
        limits: PlanLimits,
    ) {
        if let Phase::Seen(action) = seen {
            // The root already holds this window's input. Only the tick is left.
            self.follow(root, hyp, Some(action), window);
            return;
        }
        let probs = model.outcome_probs(&hyp.context, window_tick + window as u64);
        for (outcome, prob) in probs.iter().enumerate() {
            let prob = prob * hyp.prob;
            if prob < limits.min_prob {
                continue;
            }
            let action = outcome_action(outcome);
            let mut state = hyp.state;
            if let Some(action) = action {
                state = state.apply(action);
                add_branch(&mut self.branches, root, state, window, prob, true);
            }
            let after = Hypothesis {
                state,
                context: hyp.context,
                prob,
            };
            self.follow(root, after, action, window);
        }
    }

    // Closes the window with a tick and keeps the result as a hypothesis for the next one.
    fn follow(
        &mut self,
        root: WorldState,
        hyp: Hypothesis,
        outcome: Option<Action>,
        window: u8,
    ) {
        let state = hyp.state.tick();
        add_branch(&mut self.branches, root, state, window, hyp.prob, false);
        let mut context = hyp.context;
        context.observe(outcome);
        // Capacity is beam * outcomes, so this push never drops a hypothesis.
        if self.next.len() < self.next.capacity() {
            self.next.push(Hypothesis {
                state,
                context,
                prob: hyp.prob,
            });
        }
    }
}

fn add_branch(
    branches: &mut Vec<Branch>,
    root: WorldState,
    state: WorldState,
    window: u8,
    prob: f32,
    from_input: bool,
) {
    if state == root {
        return;
    }
    if let Some(existing) = branches.iter_mut().find(|b| b.state == state) {
        existing.prob += prob;
        existing.window = existing.window.min(window);
        existing.from_input |= from_input;
        return;
    }
    let branch = Branch {
        state,
        window,
        prob,
        from_input,
    };
    if branches.len() < MAX_BRANCHES {
        branches.push(branch);
        return;
    }
    let weakest = (0..branches.len())
        .min_by(|&a, &b| branches[a].prob.total_cmp(&branches[b].prob))
        .unwrap_or(0);
    if branches[weakest].prob < prob {
        branches[weakest] = branch;
    }
}

fn ensure_branch(
    branches: &mut Vec<Branch>,
    root: WorldState,
    state: WorldState,
    window: u8,
) {
    if state == root || branches.iter().any(|b| b.state == state) {
        return;
    }
    let branch = Branch {
        state,
        window,
        prob: 0.0,
        from_input: false,
    };
    if branches.len() < MAX_BRANCHES {
        branches.push(branch);
        return;
    }
    // Full: the fallback replaces the least likely branch of a later window.
    let weakest = (0..branches.len())
        .filter(|&i| branches[i].window > window)
        .min_by(|&a, &b| branches[a].prob.total_cmp(&branches[b].prob));
    if let Some(weakest) = weakest {
        branches[weakest] = branch;
    }
}

fn keep_top(
    hyps: &mut Vec<Hypothesis>,
    beam: usize,
) {
    let mut merged = 0;
    for index in 0..hyps.len() {
        let hyp = hyps[index];
        match hyps[..merged]
            .iter()
            .position(|h| h.state == hyp.state && h.context == hyp.context)
        {
            Some(found) => hyps[found].prob += hyp.prob,
            None => {
                hyps[merged] = hyp;
                merged += 1;
            }
        }
    }
    hyps.truncate(merged);
    hyps.sort_by(|a, b| b.prob.total_cmp(&a.prob));
    hyps.truncate(beam);
}

/// Time left in the frame budget and the cost model for admission.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub to_first_deadline: Duration,
    pub tick: Duration,
    pub render_estimate: Duration,
    pub max_jobs: usize,
}

/// Picks branches that can start before their deadline on the given worker lanes.
/// `lanes_busy` holds the time until each worker is free. Writes branch indices to `out`.
pub fn admit(
    branches: &[Branch],
    budget: Budget,
    lanes_busy: &[Duration],
    available: impl Fn(&WorldState) -> bool,
    out: &mut Vec<usize>,
) {
    out.clear();
    let lane_count = lanes_busy.len().min(MAX_WORKERS);
    if lane_count == 0 {
        return;
    }
    let mut lanes = [Duration::ZERO; MAX_WORKERS];
    lanes[..lane_count].copy_from_slice(&lanes_busy[..lane_count]);

    for (index, branch) in branches.iter().enumerate() {
        if out.len() >= budget.max_jobs || out.len() == out.capacity() {
            return;
        }
        if available(&branch.state) {
            continue;
        }
        let deadline = budget.to_first_deadline + budget.tick * branch.window as u32;
        let lane = (0..lane_count).min_by_key(|&l| lanes[l]).unwrap_or(0);
        if lanes[lane] >= deadline {
            continue;
        }
        lanes[lane] += budget.render_estimate;
        out.push(index);
    }
}

/// Bench control: keeps each branch with a fixed chance and swaps the rest for a wrong
/// state of the same cost. The choice depends only on the state, so it is stable on replans.
pub fn force_hit_rate(
    branches: &mut [Branch],
    keep_permille: u32,
    seed: u64,
) {
    for branch in branches.iter_mut() {
        let mut hasher = DefaultHasher::new();
        branch.state.hash(&mut hasher);
        if mix64(hasher.finish() ^ seed) % 1000 < keep_permille as u64 {
            continue;
        }
        let half_turn = YAW_STEPS_PER_TURN / 2;
        branch.state.yaw_steps = (branch.state.yaw_steps + half_turn) % YAW_STEPS_PER_TURN;
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
