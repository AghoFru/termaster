use super::*;
use crate::game::player::snake_start_state;
use crate::sim::predictor::{OutcomeProbs, Predictor};

struct IdleModel;

impl OutcomeModel for IdleModel {
    fn outcome_probs(
        &self,
        _context: &InputContext,
        _window_tick: u64,
    ) -> OutcomeProbs {
        let mut probs = [0.0; OUTCOMES];
        probs[0] = 1.0;
        return probs;
    }
}

fn limits(depth: u16) -> TreeLimits {
    return TreeLimits {
        depth_windows: depth,
        min_window: 0,
        max_visit: MAX_VISIT,
        max_candidates: MAX_CANDIDATES,
        min_prob: 1e-9,
        key_floor: 0.05,
        second_key: 0.05,
    };
}

#[test]
fn floors_cover_keys_the_model_never_predicts() {
    let mut tree = OutcomeTree::new();
    let root = snake_start_state();
    let found = tree.plan(
        root,
        Phase::Open,
        InputContext::default(),
        0,
        &IdleModel,
        limits(2),
        |_| false,
    );
    let left = root.apply(Action::TurnLeft);
    assert!(
        found
            .iter()
            .any(|c| c.state == left && c.parent == root && c.window == 0)
    );
    // A key two windows deep, after a first key: the nested branch is in the graph.
    let nested = left.tick().apply(Action::TurnRight);
    assert!(found.iter().any(|c| c.state == nested));
}

#[test]
fn equal_states_are_one_node() {
    let mut tree = OutcomeTree::new();
    let root = snake_start_state();
    let found = tree.plan(
        root,
        Phase::Open,
        InputContext::default(),
        0,
        &IdleModel,
        limits(4),
        |_| false,
    );
    let mut states: Vec<WorldState> = found.iter().map(|c| c.state).collect();
    let count = states.len();
    states.sort_by_key(|s| format!("{s:?}"));
    states.dedup();
    assert_eq!(states.len(), count);
    // Turning left in window 0 or window 1 before the move gives one state after the move.
    let early = root.apply(Action::TurnLeft).tick().tick();
    let late = root.tick().apply(Action::TurnLeft).tick();
    assert_eq!(early, late);
    assert_eq!(found.iter().filter(|c| c.state == early).count(), 1);
}

#[test]
fn known_states_are_free_and_limits_hold() {
    let mut tree = OutcomeTree::new();
    let root = snake_start_state();
    let predictor = Predictor::new();
    let idle = root.tick();
    let found = tree.plan(
        root,
        Phase::Open,
        InputContext::default(),
        0,
        &predictor,
        limits(200),
        |s| *s == idle,
    );
    assert!(found.iter().all(|c| c.state != idle && c.state != root));
    assert!(found.iter().any(|c| c.parent == idle));
    assert!(found.len() <= MAX_CANDIDATES);
    assert!(found.iter().all(|c| c.window <= MAX_DEPTH_WINDOWS));
    let found = found.to_vec();
    assert!(tree.visited <= MAX_VISIT);
    assert!(!found.is_empty());
}
