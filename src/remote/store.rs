use crate::sim::state::WorldState;
use std::collections::VecDeque;

/// Frames by id, oldest first, with a fixed capacity. The host and the client insert the
/// same frames in the same order, so a base the host still holds is also on the client.
pub struct FrameStore {
    frames: VecDeque<(u32, WorldState, Vec<u8>)>,
    capacity: usize,
}

impl FrameStore {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(2);
        return Self {
            frames: VecDeque::with_capacity(capacity),
            capacity,
        };
    }

    /// Adds a frame. At capacity the oldest frame goes, except `pinned` (the frame on
    /// screen, which later diffs may use as a base).
    pub fn insert(
        &mut self,
        id: u32,
        state: WorldState,
        cells: Vec<u8>,
        pinned: Option<u32>,
    ) {
        if self.frames.len() >= self.capacity {
            let victim = self
                .frames
                .iter()
                .position(|(old, _, _)| Some(*old) != pinned)
                .unwrap_or(0);
            self.frames.remove(victim);
        }
        self.frames.push_back((id, state, cells));
    }

    pub fn get(
        &self,
        id: u32,
    ) -> Option<(&WorldState, &[u8])> {
        return self
            .frames
            .iter()
            .find(|(old, _, _)| *old == id)
            .map(|(_, state, cells)| (state, cells.as_slice()));
    }

    /// The newest frame for exactly this state.
    pub fn find_state(
        &self,
        state: &WorldState,
    ) -> Option<u32> {
        return self
            .frames
            .iter()
            .rev()
            .find(|(_, old, _)| old == state)
            .map(|(id, _, _)| *id);
    }

    pub fn contains_state(
        &self,
        state: &WorldState,
    ) -> bool {
        return self.find_state(state).is_some();
    }

    pub fn len(&self) -> usize {
        return self.frames.len();
    }

    pub fn is_empty(&self) -> bool {
        return self.frames.is_empty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(tick: u64) -> WorldState {
        return WorldState {
            anim_tick: tick,
            ..WorldState::default()
        };
    }

    #[test]
    fn evicts_oldest_but_keeps_the_pinned_frame() {
        let mut store = FrameStore::new(2);
        store.insert(1, state(1), vec![1], None);
        store.insert(2, state(2), vec![2], None);
        store.insert(3, state(3), vec![3], Some(1));
        assert_eq!(store.len(), 2);
        assert!(store.get(1).is_some());
        assert!(store.get(2).is_none());
        assert_eq!(store.find_state(&state(3)), Some(3));
        assert!(!store.contains_state(&state(2)));
    }
}
