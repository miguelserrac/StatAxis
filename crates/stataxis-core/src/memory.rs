//! Byte-budgeted LRU cache for in-memory datasets.

use std::collections::HashMap;

pub const DEFAULT_BUDGET_BYTES: usize = 512 * 1024 * 1024;

struct Entry<V> {
    value: V,
    bytes: usize,
    last_used: u64,
}

/// Least-recently-used store that evicts entries once the budget is exceeded.
pub struct MemoryBudget<V> {
    entries: HashMap<String, Entry<V>>,
    budget: usize,
    used: usize,
    clock: u64,
}

impl<V: Clone> MemoryBudget<V> {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            budget,
            used: 0,
            clock: 0,
        }
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    pub fn used(&self) -> usize {
        self.used
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    /// Changes the budget and returns the evicted keys.
    pub fn set_budget(&mut self, budget: usize) -> Vec<String> {
        self.budget = budget;
        self.shrink(None)
    }

    pub fn get(&mut self, key: &str) -> Option<V> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(key).map(|e| {
            e.last_used = clock;
            e.value.clone()
        })
    }

    /// Inserts a value and returns the evicted keys. The entry just inserted
    /// is never evicted, even if it alone exceeds the budget.
    pub fn insert(&mut self, key: &str, value: V, bytes: usize) -> Vec<String> {
        self.remove(key);
        self.clock += 1;
        self.used += bytes;
        self.entries.insert(
            key.to_string(),
            Entry {
                value,
                bytes,
                last_used: self.clock,
            },
        );
        self.shrink(Some(key))
    }

    pub fn remove(&mut self, key: &str) -> Option<V> {
        self.entries.remove(key).map(|e| {
            self.used -= e.bytes;
            e.value
        })
    }

    /// Drops everything and returns the number of bytes released.
    pub fn clear(&mut self) -> usize {
        self.entries.clear();
        std::mem::take(&mut self.used)
    }

    fn shrink(&mut self, keep: Option<&str>) -> Vec<String> {
        let mut evicted = Vec::new();
        while self.used > self.budget {
            let victim = self
                .entries
                .iter()
                .filter(|(k, _)| Some(k.as_str()) != keep)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone());
            match victim {
                Some(k) => {
                    self.remove(&k);
                    evicted.push(k);
                }
                None => break,
            }
        }
        evicted
    }
}

/// Physical memory used by the current process, in bytes.
pub fn process_memory_bytes() -> usize {
    memory_stats::memory_stats().map_or(0, |m| m.physical_mem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used() {
        let mut m = MemoryBudget::new(100);
        assert!(m.insert("a", 1, 40).is_empty());
        assert!(m.insert("b", 2, 40).is_empty());
        assert_eq!(m.get("a"), Some(1));
        assert_eq!(m.insert("c", 3, 40), vec!["b".to_string()]);
        assert_eq!(m.used(), 80);
        assert_eq!(m.set_budget(50), vec!["a".to_string()]);
        assert_eq!(m.clear(), 40);
        assert!(m.is_empty());
    }

    #[test]
    fn oversized_entry_is_kept_alone() {
        let mut m = MemoryBudget::new(10);
        m.insert("a", 1, 5);
        assert_eq!(m.insert("big", 2, 100), vec!["a".to_string()]);
        assert!(m.contains("big"));
    }

    #[test]
    fn reports_process_memory() {
        assert!(process_memory_bytes() > 0);
    }
}
