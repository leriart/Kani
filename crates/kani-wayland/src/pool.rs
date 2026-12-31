//! Surface pooling / recycling model.
//!
//! Layer surfaces are frequently closed and recreated by the compositor
//! (output hotplug, shell reload, KWin reconfiguring panels).  The pool keys
//! idle slots by role/namespace/layer and hands the same [`SurfaceId`] back
//! with a bumped generation, so the client can recycle buffers and keep
//! stable window identities without leaking `wl_surface` objects.

use std::collections::HashMap;

use crate::spec::{Layer, SurfaceKind};
use crate::state::SurfaceId;

/// Identity of a recyclable surface slot.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SurfaceKey {
    pub kind: SurfaceKind,
    pub namespace: String,
    pub layer: Layer,
}

impl SurfaceKey {
    pub fn new(kind: SurfaceKind, namespace: impl Into<String>, layer: Layer) -> Self {
        Self {
            kind,
            namespace: namespace.into(),
            layer,
        }
    }
}

/// Metadata for one pooled slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolSlot {
    pub id: SurfaceId,
    pub generation: u32,
    pub key: SurfaceKey,
    pub in_use: bool,
}

/// Result of acquiring a slot from the pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcquiredSlot {
    pub id: SurfaceId,
    pub generation: u32,
    /// True when an idle slot was recycled instead of a fresh id allocated.
    pub reused: bool,
}

/// Pool of layer surface slots.
#[derive(Debug, Clone)]
pub struct SurfacePool {
    max_free: usize,
    slots: HashMap<SurfaceId, PoolSlot>,
    free: Vec<SurfaceId>,
    next_id: u64,
}

impl SurfacePool {
    /// Create a pool keeping at most `max_free` idle slots for reuse.
    pub fn new(max_free: usize) -> Self {
        Self {
            max_free,
            slots: HashMap::new(),
            free: Vec::new(),
            next_id: 1,
        }
    }

    /// Maximum number of idle slots retained.
    pub fn max_free(&self) -> usize {
        self.max_free
    }

    /// Adjust the idle-slot limit, evicting the oldest entries if needed.
    pub fn set_max_free(&mut self, max_free: usize) {
        self.max_free = max_free;
        while self.free.len() > self.max_free {
            let id = self.free.remove(0);
            self.slots.remove(&id);
        }
    }

    /// Acquire a slot compatible with `key`.
    ///
    /// Reuses the most recently released matching slot (LIFO) if available,
    /// bumping its generation; otherwise allocates a fresh [`SurfaceId`].
    pub fn acquire(&mut self, key: SurfaceKey) -> AcquiredSlot {
        if let Some(pos) = self.free.iter().rposition(|id| {
            self.slots
                .get(id)
                .is_some_and(|slot| slot.key == key)
        }) {
            let id = self.free.remove(pos);
            let slot = self.slots.get_mut(&id).expect("free list is in sync");
            slot.in_use = true;
            slot.generation = slot.generation.wrapping_add(1).max(1);
            return AcquiredSlot {
                id,
                generation: slot.generation,
                reused: true,
            };
        }
        let id = SurfaceId(self.next_id);
        self.next_id += 1;
        let generation = 1;
        self.slots.insert(
            id,
            PoolSlot {
                id,
                generation,
                key,
                in_use: true,
            },
        );
        AcquiredSlot {
            id,
            generation,
            reused: false,
        }
    }

    /// Return an in-use slot to the idle list.
    ///
    /// Returns `true` if the slot was retained for reuse, `false` if the slot
    /// was unknown, already idle, or evicted because the idle limit was
    /// reached (the entry is removed in the eviction case).
    pub fn release(&mut self, id: SurfaceId) -> bool {
        let Some(slot) = self.slots.get_mut(&id) else {
            return false;
        };
        if !slot.in_use {
            return false;
        }
        slot.in_use = false;
        if self.max_free == 0 || self.free.len() >= self.max_free {
            self.slots.remove(&id);
            return false;
        }
        self.free.push(id);
        true
    }

    /// Update the key of a slot after an in-place reload (namespace/layer
    /// change) so the slot is recycled for the new role identity.
    pub fn rekey(&mut self, id: SurfaceId, key: SurfaceKey) -> bool {
        match self.slots.get_mut(&id) {
            Some(slot) => {
                slot.key = key;
                true
            }
            None => false,
        }
    }

    /// Permanently drop a slot (no recycling).
    pub fn discard(&mut self, id: SurfaceId) -> bool {
        self.free.retain(|free_id| *free_id != id);
        self.slots.remove(&id).is_some()
    }

    /// Drop all idle slots, keeping the in-use ones.
    pub fn clear_free(&mut self) {
        for id in self.free.drain(..) {
            self.slots.remove(&id);
        }
    }

    /// Number of slots currently in use.
    pub fn in_use_count(&self) -> usize {
        self.slots.values().filter(|slot| slot.in_use).count()
    }

    /// Number of idle slots retained for reuse.
    pub fn free_count(&self) -> usize {
        self.free.len()
    }

    /// Get metadata for a slot.
    pub fn slot(&self, id: SurfaceId) -> Option<&PoolSlot> {
        self.slots.get(&id)
    }

    /// Whether the id is currently in use.
    pub fn is_in_use(&self, id: SurfaceId) -> bool {
        self.slots.get(&id).is_some_and(|slot| slot.in_use)
    }

    /// Iterate over all slots (used and idle).
    pub fn slots(&self) -> impl Iterator<Item = &PoolSlot> {
        self.slots.values()
    }
}

impl Default for SurfacePool {
    fn default() -> Self {
        Self::new(8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::WindowSpec;

    fn key(name: &str) -> SurfaceKey {
        WindowSpec::for_namespace(name).pool_key()
    }

    #[test]
    fn acquire_release_reuses_matching_slot_with_new_generation() {
        let mut pool = SurfacePool::new(4);
        let panel_key = key("panel");
        let first = pool.acquire(panel_key.clone());
        assert!(!first.reused);
        assert_eq!(first.generation, 1);
        assert_eq!(pool.in_use_count(), 1);

        assert!(pool.release(first.id));
        assert_eq!(pool.free_count(), 1);
        assert!(!pool.is_in_use(first.id));

        let second = pool.acquire(panel_key.clone());
        assert!(second.reused);
        assert_eq!(second.id, first.id);
        assert_eq!(second.generation, 2);

        // A different key does not reuse the panel slot.
        assert!(pool.release(second.id));
        let dock = pool.acquire(key("dock"));
        assert!(!dock.reused);
        assert_ne!(dock.id, first.id);
        assert_eq!(pool.in_use_count(), 1);
        assert_eq!(pool.free_count(), 1);
    }

    #[test]
    fn lifo_order_for_same_key() {
        let mut pool = SurfacePool::new(4);
        let k = key("panel");
        let a = pool.acquire(k.clone());
        let b = pool.acquire(k.clone());
        pool.release(a.id);
        pool.release(b.id);
        let reused = pool.acquire(k.clone());
        assert_eq!(reused.id, b.id);
        assert_eq!(reused.generation, 2);
    }

    #[test]
    fn max_free_evicts_oldest_slots() {
        let mut pool = SurfacePool::new(2);
        let k = key("panel");
        let a = pool.acquire(k.clone());
        let b = pool.acquire(k.clone());
        let c = pool.acquire(k.clone());
        assert!(pool.release(a.id));
        assert!(pool.release(b.id));
        // Pool full: releasing c evicts it permanently.
        assert!(!pool.release(c.id));
        assert_eq!(pool.free_count(), 2);
        assert!(pool.slot(c.id).is_none());

        // Nearest released slot (b) is reused first.
        let reused = pool.acquire(k.clone());
        assert_eq!(reused.id, b.id);
        assert!(pool.slot(a.id).is_some());
    }

    #[test]
    fn zero_limit_disables_recycling() {
        let mut pool = SurfacePool::new(0);
        let k = key("wallpaper");
        let slot = pool.acquire(k.clone());
        assert!(!pool.release(slot.id));
        assert!(pool.slot(slot.id).is_none());
        let next = pool.acquire(k);
        assert!(!next.reused);
        assert_ne!(next.id, slot.id);
    }

    #[test]
    fn rekey_updates_recycling_identity() {
        let mut pool = SurfacePool::new(4);
        let slot = pool.acquire(key("panel"));
        assert!(pool.release(slot.id));
        // Slot is keyed as panel; rekey to dock before reuse.
        let dock_key = key("dock");
        assert!(pool.rekey(slot.id, dock_key.clone()));
        // Panel acquire does not match the rekeyed slot.
        let panel2 = pool.acquire(key("panel"));
        assert!(!panel2.reused);
        assert_ne!(panel2.id, slot.id);
        // Dock acquire recycles the rekeyed slot.
        let dock = pool.acquire(dock_key);
        assert!(dock.reused);
        assert_eq!(dock.id, slot.id);
        assert_eq!(dock.generation, 2);
    }

    #[test]
    fn discard_and_clear_free() {
        let mut pool = SurfacePool::new(4);
        let k = key("notification");
        let a = pool.acquire(k.clone());
        let b = pool.acquire(k.clone());
        assert!(pool.release(a.id));
        assert!(pool.release(b.id));
        pool.clear_free();
        assert_eq!(pool.free_count(), 0);
        let c = pool.acquire(k);
        assert!(!c.reused);
        assert!(pool.discard(c.id));
        assert!(!pool.discard(c.id));
        assert_eq!(pool.in_use_count(), 0);
    }
}
