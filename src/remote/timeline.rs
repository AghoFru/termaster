//! What the host knows of the client's game: the confirmed state of every closed window and
//! the keys of the open window. Shared by the host and the offline coverage simulator.

use crate::sim::plan::Phase;
use crate::sim::predictor::{InputContext, Predictor};
use crate::sim::state::{Action, WorldState};
use std::collections::BTreeMap;

const MAX_OPEN_INPUTS: usize = 4096;

pub struct HostTimeline {
    confirmed: WorldState,
    closed: u64,
    open_inputs: BTreeMap<u64, Vec<Action>>,
    pub predictor: Predictor,
    pub context: InputContext,
}

impl HostTimeline {
    pub fn new(initial: WorldState) -> Self {
        return Self {
            confirmed: initial,
            closed: 0,
            open_inputs: BTreeMap::new(),
            predictor: Predictor::new(),
            context: InputContext::default(),
        };
    }

    /// The first window the client has not closed yet.
    pub fn closed(&self) -> u64 {
        return self.closed;
    }

    /// Records a key. Returns true when it changes the root of the plan.
    pub fn on_input(
        &mut self,
        window: u64,
        action: Action,
    ) -> bool {
        let queued: usize = self.open_inputs.values().map(Vec::len).sum();
        if window < self.closed || queued >= MAX_OPEN_INPUTS {
            return false;
        }
        self.open_inputs.entry(window).or_default().push(action);
        return window == self.closed;
    }

    /// Closes every window up to `window`: applies its keys, learns, and ticks.
    pub fn on_close(
        &mut self,
        window: u64,
    ) {
        while self.closed <= window {
            let inputs = self.open_inputs.remove(&self.closed).unwrap_or_default();
            for &action in &inputs {
                self.confirmed = self.confirmed.apply(action);
            }
            let first = inputs.first().copied();
            self.predictor.learn(&self.context, first);
            self.context.observe(first);
            self.confirmed = self.confirmed.tick();
            self.closed += 1;
        }
    }

    /// The confirmed state at the start of window `closed()`.
    pub fn confirmed(&self) -> WorldState {
        return self.confirmed;
    }

    /// The real state now as far as the host knows: confirmed plus the open window's keys.
    pub fn root(&self) -> (WorldState, Phase) {
        let open = self.open_inputs.get(&self.closed);
        let mut root = self.confirmed;
        for &action in open.into_iter().flatten() {
            root = root.apply(action);
        }
        let phase = match open.and_then(|inputs| inputs.first()) {
            Some(&action) => Phase::Seen(action),
            None => Phase::Open,
        };
        return (root, phase);
    }
}
