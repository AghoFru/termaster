//! Outcome graph for the remote host: nested speculation with merged outcomes.
//!
//! A node is an exact `WorldState`, so paths that reach the same state are one node and need
//! one frame. Edges are a key inside a tick window, or the tick that ends the window. Branches
//! grow from branch states, so a second or third key inside one round trip can still hit.
//! The search is best-first over path probability. It walks known states for free and reports
//! unknown ones as candidates, each with its window (its deadline) and its parent state.

use crate::sim::plan::Phase;
use crate::sim::predictor::{InputContext, OUTCOMES, OutcomeModel, outcome_action};
use crate::sim::state::{Action, WorldState};
use std::collections::{BinaryHeap, HashSet};

/// Hard limits, whatever the caller asks for.
pub const MAX_VISIT: usize = 8192;
pub const MAX_CANDIDATES: usize = 1024;
pub const MAX_DEPTH_WINDOWS: u16 = 32;

#[derive(Clone, Copy, Debug)]
pub struct TreeLimits {
    /// Windows below the root to search.
    pub depth_windows: u16,
    /// States before this window are walked but not reported: their frames would arrive
    /// after the client has passed them.
    pub min_window: u16,
    /// Nodes to pop at most.
    pub max_visit: usize,
    /// Unknown states to report at most.
    pub max_candidates: usize,
    /// Paths below this probability are not followed.
    pub min_prob: f32,
    /// Every key that changes the state gets at least this share of its parent's
    /// probability. A first press after idle time is rare in the model but cheap to cover.
    pub key_floor: f32,
    /// Share of the parent's probability for a second key in the same window.
    pub second_key: f32,
}

/// An unknown state the host may render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub state: WorldState,
    /// The state one edge before, whose frame is a good diff base.
    pub parent: WorldState,
    /// Window below the root where the state first appears.
    pub window: u16,
    pub prob: f32,
}

#[derive(Clone, Copy)]
struct Entry {
    prob: f32,
    order: u32,
    state: WorldState,
    parent: WorldState,
    window: u16,
    /// The first key of this window, if one happened on this path.
    first_key: Option<Action>,
    context: InputContext,
}

impl PartialEq for Entry {
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        return self.prob == other.prob && self.order == other.order;
    }
}

impl Eq for Entry {}

impl PartialOrd for Entry {
    fn partial_cmp(
        &self,
        other: &Self,
    ) -> Option<std::cmp::Ordering> {
        return Some(self.cmp(other));
    }
}

impl Ord for Entry {
    fn cmp(
        &self,
        other: &Self,
    ) -> std::cmp::Ordering {
        // Highest probability first; earlier pushes first on ties, so parents lead.
        return self
            .prob
            .total_cmp(&other.prob)
            .then(other.order.cmp(&self.order));
    }
}

/// Reuses its buffers between plans, so planning allocates only on growth.
pub struct OutcomeTree {
    heap: BinaryHeap<Entry>,
    seen: HashSet<WorldState>,
    candidates: Vec<Candidate>,
    order: u32,
    pub visited: usize,
}

impl OutcomeTree {
    pub fn new() -> Self {
        return Self {
            heap: BinaryHeap::new(),
            seen: HashSet::new(),
            candidates: Vec::new(),
            order: 0,
            visited: 0,
        };
    }

    /// Searches from `root` in window `root_window` and returns the unknown states in
    /// probability order. `known` states (already sent or in flight) cost nothing.
    pub fn plan(
        &mut self,
        root: WorldState,
        phase: Phase,
        context: InputContext,
        root_window: u64,
        model: &dyn OutcomeModel,
        limits: TreeLimits,
        known: impl Fn(&WorldState) -> bool,
    ) -> &[Candidate] {
        self.heap.clear();
        self.seen.clear();
        self.candidates.clear();
        self.order = 0;
        self.visited = 0;
        let depth = limits.depth_windows.min(MAX_DEPTH_WINDOWS);
        let max_visit = limits.max_visit.min(MAX_VISIT);
        let max_candidates = limits.max_candidates.min(MAX_CANDIDATES);
        let first_key = match phase {
            Phase::Seen(action) => Some(action),
            Phase::Open => None,
        };
        self.push(1.0, root, root, 0, first_key, context);
        while let Some(entry) = self.heap.pop() {
            if self.visited >= max_visit || self.candidates.len() >= max_candidates {
                break;
            }
            if !self.seen.insert(entry.state) {
                continue;
            }
            self.visited += 1;
            if entry.state != root && entry.window >= limits.min_window && !known(&entry.state) {
                self.candidates.push(Candidate {
                    state: entry.state,
                    parent: entry.parent,
                    window: entry.window,
                    prob: entry.prob,
                });
            }
            if entry.window < depth {
                self.expand(&entry, root_window, model, limits);
            }
        }
        return &self.candidates;
    }

    fn push(
        &mut self,
        prob: f32,
        state: WorldState,
        parent: WorldState,
        window: u16,
        first_key: Option<Action>,
        context: InputContext,
    ) {
        self.order = self.order.wrapping_add(1);
        self.heap.push(Entry {
            prob,
            order: self.order,
            state,
            parent,
            window,
            first_key,
            context,
        });
    }

    fn expand(
        &mut self,
        entry: &Entry,
        root_window: u64,
        model: &dyn OutcomeModel,
        limits: TreeLimits,
    ) {
        let state = entry.state;
        let mut tick_prob = entry.prob;
        if entry.first_key.is_none() {
            let probs = model.outcome_probs(&entry.context, root_window + entry.window as u64);
            tick_prob = entry.prob * probs[0];
            for (outcome, &p) in probs.iter().enumerate().take(OUTCOMES).skip(1) {
                let Some(action) = outcome_action(outcome) else {
                    continue;
                };
                let child = state.apply(action);
                if child == state {
                    // No effect here: this key merges into "no key".
                    tick_prob += entry.prob * p;
                    continue;
                }
                let prob = (entry.prob * p).max(entry.prob * limits.key_floor);
                if prob >= limits.min_prob {
                    self.push(
                        prob,
                        child,
                        state,
                        entry.window,
                        Some(action),
                        entry.context,
                    );
                }
            }
        } else {
            // A second key in a window the model does not cover: probe each effect.
            for action in Action::ALL {
                let child = state.apply(action);
                let prob = entry.prob * limits.second_key;
                if child != state && prob >= limits.min_prob {
                    self.push(
                        prob,
                        child,
                        state,
                        entry.window,
                        entry.first_key,
                        entry.context,
                    );
                }
            }
        }
        let mut context = entry.context;
        context.observe(entry.first_key);
        let next = state.tick();
        if tick_prob >= limits.min_prob {
            self.push(tick_prob, next, state, entry.window + 1, None, context);
        }
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
