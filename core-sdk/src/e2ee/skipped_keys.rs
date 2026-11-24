//! Bounded FIFO skipped-message-key cache shared by `DoubleRatchet` & `Sender Keys`
//! (`database-design.md` §2.3 — hard cap `<= 256` entries to prevent RAM exhaustion).

use std::collections::{BTreeMap, VecDeque};

use super::crypto::SecretKey32;

/// Hard cap on skipped message keys retained per session (`database-design.md` §2.3).
pub const MAX_SKIP_MESSAGE_KEYS: usize = 256;

/// Hard cap on counter gap skipped within a single inbound message (anti-`DoS`).
pub const MAX_SKIP_PER_MESSAGE: u32 = 128;

/// Bounded FIFO map of out-of-order skipped message keys with automatic zeroization on eviction.
#[derive(Debug, Default)]
pub(crate) struct SkippedKeyCache<K: Ord + Clone> {
    entries: BTreeMap<K, SecretKey32>,
    insertion_order: VecDeque<K>,
}

impl<K: Ord + Clone> SkippedKeyCache<K> {
    pub(crate) fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            insertion_order: VecDeque::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn get(&self, key: &K) -> Option<&SecretKey32> {
        self.entries.get(key)
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<SecretKey32> {
        self.entries.remove(key)
    }

    pub(crate) fn insert(&mut self, key: K, msg_key: SecretKey32) {
        if self.entries.contains_key(&key) {
            return;
        }
        while self.entries.len() >= MAX_SKIP_MESSAGE_KEYS {
            let Some(oldest) = self.insertion_order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.entries.insert(key.clone(), msg_key);
        self.insertion_order.push_back(key);
    }
}
