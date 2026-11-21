use crate::geometry::FrameBuffer;
use crate::sim::state::FrameKey;

struct Slot {
    key: FrameKey,
    frame: FrameBuffer,
    last_used: u64,
}

/// Finished frames, matched on the full `FrameKey`. A lookup never returns a frame for a
/// different state, also when two states share a hash. Capacity is fixed.
pub struct FrameCache {
    slots: Vec<Slot>,
    capacity: usize,
    clock: u64,
}

impl FrameCache {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        return Self {
            slots: Vec::with_capacity(capacity),
            capacity,
            clock: 0,
        };
    }

    pub fn len(&self) -> usize {
        return self.slots.len();
    }

    pub fn is_empty(&self) -> bool {
        return self.slots.is_empty();
    }

    pub fn capacity(&self) -> usize {
        return self.capacity;
    }

    pub fn contains(
        &self,
        key: &FrameKey,
    ) -> bool {
        return self.slots.iter().any(|slot| slot.key == *key);
    }

    /// Returns the frame for `key` and marks it as recently used.
    pub fn get(
        &mut self,
        key: &FrameKey,
    ) -> Option<&FrameBuffer> {
        self.clock += 1;
        let clock = self.clock;
        let slot = self.slots.iter_mut().find(|slot| slot.key == *key)?;
        slot.last_used = clock;
        return Some(&slot.frame);
    }

    /// Marks `key` as recently used, so planned frames outlive stale ones.
    pub fn touch(
        &mut self,
        key: &FrameKey,
    ) {
        let _ = self.get(key);
    }

    /// Stores a frame. Returns the buffer that left the cache, if any, for reuse.
    pub fn insert(
        &mut self,
        key: FrameKey,
        frame: FrameBuffer,
    ) -> Option<FrameBuffer> {
        self.clock += 1;
        if let Some(slot) = self.slots.iter_mut().find(|slot| slot.key == key) {
            slot.last_used = self.clock;
            return Some(std::mem::replace(&mut slot.frame, frame));
        }
        let slot = Slot {
            key,
            frame,
            last_used: self.clock,
        };
        if self.slots.len() < self.capacity {
            self.slots.push(slot);
            return None;
        }
        let oldest = self.oldest(|_| true)?;
        return Some(std::mem::replace(&mut self.slots[oldest], slot).frame);
    }

    /// Removes the least recently used frame whose key passes `evictable`.
    pub fn evict_oldest(
        &mut self,
        evictable: impl Fn(&FrameKey) -> bool,
    ) -> Option<FrameBuffer> {
        let oldest = self.oldest(evictable)?;
        return Some(self.slots.swap_remove(oldest).frame);
    }

    fn oldest(
        &self,
        evictable: impl Fn(&FrameKey) -> bool,
    ) -> Option<usize> {
        return self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| evictable(&slot.key))
            .min_by_key(|(_, slot)| slot.last_used)
            .map(|(index, _)| index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::state::WorldState;

    fn key(tick: u64) -> FrameKey {
        return FrameKey {
            state: WorldState {
                anim_tick: tick,
                ..WorldState::default()
            },
            width: 4,
            height: 2,
        };
    }

    #[test]
    fn evicts_least_recently_used_at_capacity() {
        let mut cache = FrameCache::new(2);
        assert!(cache.insert(key(1), FrameBuffer::new()).is_none());
        assert!(cache.insert(key(2), FrameBuffer::new()).is_none());
        cache.touch(&key(1));
        assert!(cache.insert(key(3), FrameBuffer::new()).is_some());
        assert_eq!(cache.len(), 2);
        assert!(cache.contains(&key(1)));
        assert!(!cache.contains(&key(2)));
    }

    #[test]
    fn viewport_is_part_of_the_key() {
        let mut cache = FrameCache::new(4);
        cache.insert(key(1), FrameBuffer::new());
        let mut wider = key(1);
        wider.width += 1;
        assert!(cache.get(&wider).is_none());
    }

    #[test]
    fn evict_oldest_honours_the_filter() {
        let mut cache = FrameCache::new(4);
        cache.insert(key(1), FrameBuffer::new());
        cache.insert(key(2), FrameBuffer::new());
        assert!(cache.evict_oldest(|k| *k == key(2)).is_some());
        assert!(cache.contains(&key(1)));
        assert!(cache.evict_oldest(|_| false).is_none());
    }
}
