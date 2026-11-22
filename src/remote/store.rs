use crate::remote::proto::{decode_diff, encode_diff};
use crate::sim::state::WorldState;
use std::collections::{HashMap, VecDeque};

struct Stored {
    state: WorldState,
    /// The cells, deflated against a blank frame, so a frame costs about its wire size.
    packed: Vec<u8>,
}

/// Frames by id with an index by exact state, a fixed capacity, and pruning of past ticks.
/// The host keeps a subset of what the client keeps, so any base the host names is there.
pub struct FrameStore {
    frames: HashMap<u32, Stored>,
    order: VecDeque<u32>,
    by_state: HashMap<WorldState, u32>,
    capacity: usize,
    cell_len: usize,
}

impl FrameStore {
    pub fn new(
        capacity: usize,
        cell_len: usize,
    ) -> Self {
        let capacity = capacity.max(2);
        return Self {
            frames: HashMap::with_capacity(capacity),
            order: VecDeque::with_capacity(capacity),
            by_state: HashMap::with_capacity(capacity),
            capacity,
            cell_len,
        };
    }

    /// Stores a frame from its cells. `packed` may pass an existing blank-base encoding.
    pub fn insert_cells(
        &mut self,
        id: u32,
        state: WorldState,
        cells: &[u8],
        packed: Option<Vec<u8>>,
        pinned: &[u32],
    ) {
        let packed = packed.unwrap_or_else(|| {
            let mut out = Vec::new();
            encode_diff(None, cells, &mut out);
            out
        });
        while self.frames.len() >= self.capacity {
            let Some(victim) = self.order.iter().position(|old| !pinned.contains(old)) else {
                break;
            };
            if let Some(old) = self.order.remove(victim) {
                self.remove(old);
            }
        }
        // The index points at the newest frame for a state. An older id may still be a base.
        self.by_state.insert(state, id);
        self.frames.insert(id, Stored { state, packed });
        self.order.push_back(id);
    }

    fn remove(
        &mut self,
        id: u32,
    ) {
        if let Some(stored) = self.frames.remove(&id)
            && self.by_state.get(&stored.state) == Some(&id)
        {
            self.by_state.remove(&stored.state);
        }
    }

    /// Drops frames of ticks before `min_tick`, except `pinned`. Paused states keep their
    /// tick, so a paused frame stays while the game is paused.
    pub fn prune_before(
        &mut self,
        min_tick: u64,
        pinned: &[u32],
    ) {
        let frames = &self.frames;
        let stale: Vec<u32> = self
            .order
            .iter()
            .copied()
            .filter(|id| {
                !pinned.contains(id)
                    && frames
                        .get(id)
                        .is_some_and(|stored| stored.state.anim_tick < min_tick)
            })
            .collect();
        if stale.is_empty() {
            return;
        }
        for &id in &stale {
            self.remove(id);
        }
        let frames = &self.frames;
        self.order.retain(|id| frames.contains_key(id));
    }

    /// Forgets the frame for `state`, so it can be sent again.
    pub fn remove_state(
        &mut self,
        state: &WorldState,
    ) {
        if let Some(id) = self.by_state.get(state).copied() {
            self.remove(id);
            self.order.retain(|old| *old != id);
        }
    }

    /// The decoded cells of frame `id`.
    pub fn cells(
        &self,
        id: u32,
    ) -> Option<Vec<u8>> {
        let stored = self.frames.get(&id)?;
        return decode_diff(None, self.cell_len, &stored.packed);
    }

    pub fn state(
        &self,
        id: u32,
    ) -> Option<WorldState> {
        return self.frames.get(&id).map(|stored| stored.state);
    }

    pub fn contains(
        &self,
        id: u32,
    ) -> bool {
        return self.frames.contains_key(&id);
    }

    /// The newest frame for exactly this state.
    pub fn find_state(
        &self,
        state: &WorldState,
    ) -> Option<u32> {
        return self.by_state.get(state).copied();
    }

    pub fn contains_state(
        &self,
        state: &WorldState,
    ) -> bool {
        return self.by_state.contains_key(state);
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
    fn evicts_oldest_but_keeps_pinned_frames() {
        let mut store = FrameStore::new(2, 4);
        store.insert_cells(1, state(1), &[1; 4], None, &[]);
        store.insert_cells(2, state(2), &[2; 4], None, &[]);
        store.insert_cells(3, state(3), &[3; 4], None, &[1]);
        assert_eq!(store.len(), 2);
        assert_eq!(store.cells(1).unwrap(), vec![1; 4]);
        assert!(!store.contains(2));
        assert_eq!(store.find_state(&state(3)), Some(3));
        assert!(!store.contains_state(&state(2)));
    }

    #[test]
    fn an_old_shown_frame_survives_many_inserts() {
        // Regression: the client stayed on frame 1 while 200 frames arrived, then moved on.
        // The host can still name frame 1 as a base for one round trip.
        let mut store = FrameStore::new(8, 4);
        store.insert_cells(1, state(1), &[1; 4], None, &[]);
        for id in 2..200 {
            store.insert_cells(id, state(id as u64), &[0; 4], None, &[1]);
        }
        store.insert_cells(200, state(200), &[0; 4], None, &[199, 1]);
        store.insert_cells(201, state(201), &[0; 4], None, &[200, 199, 1]);
        assert!(store.contains(1));
        assert!(store.len() <= 8);
    }

    #[test]
    fn a_removed_state_can_be_stored_again() {
        let mut store = FrameStore::new(4, 4);
        store.insert_cells(1, state(1), &[1; 4], None, &[]);
        store.remove_state(&state(1));
        assert!(!store.contains_state(&state(1)));
        assert!(!store.contains(1));
        store.insert_cells(2, state(1), &[1; 4], None, &[]);
        assert_eq!(store.find_state(&state(1)), Some(2));
    }

    #[test]
    fn pruning_drops_past_ticks_but_not_pinned_ones() {
        let mut store = FrameStore::new(16, 4);
        for tick in 0..10 {
            store.insert_cells(tick as u32 + 1, state(tick), &[0; 4], None, &[]);
        }
        store.prune_before(6, &[2]);
        assert!(store.contains(2));
        assert!(!store.contains(3));
        assert!(store.contains_state(&state(6)));
        assert_eq!(store.len(), 5);
    }
}
