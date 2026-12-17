//! Small bounded stores for recent snapshots and frames, and protocol id generators.

use std::collections::VecDeque;

/// Insertion-ordered store that forgets the oldest entries beyond `capacity`.
#[derive(Debug)]
pub struct Recent<T> {
    capacity: usize,
    items: VecDeque<(String, T)>,
}

impl<T> Recent<T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            items: VecDeque::new(),
        }
    }

    pub fn insert(&mut self, id: impl Into<String>, value: T) {
        let id = id.into();
        self.items.retain(|(k, _)| *k != id);
        self.items.push_back((id, value));
        while self.items.len() > self.capacity {
            self.items.pop_front();
        }
    }

    pub fn get(&self, id: &str) -> Option<&T> {
        self.items.iter().find(|(k, _)| k == id).map(|(_, v)| v)
    }

    pub fn latest(&self) -> Option<(&str, &T)> {
        self.items.back().map(|(k, v)| (k.as_str(), v))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.items.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }
}

/// Generates ids like `s1`, `f42` that match the protocol's id patterns (prefix + 1..=N digits).
#[derive(Debug)]
pub struct IdGen {
    prefix: char,
    next: u64,
    max: u64,
}

impl IdGen {
    pub fn new(prefix: char, max_digits: u32) -> Self {
        Self {
            prefix,
            next: 1,
            max: 10_u64.saturating_pow(max_digits.min(18)) - 1,
        }
    }

    pub fn next_id(&mut self) -> String {
        let id = format!("{}{}", self.prefix, self.next);
        self.next = if self.next >= self.max {
            1
        } else {
            self.next + 1
        };
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_keeps_the_newest() {
        let mut r = Recent::new(2);
        r.insert("a", 1);
        r.insert("b", 2);
        r.insert("c", 3);
        assert_eq!(r.get("a"), None);
        assert_eq!(r.get("b"), Some(&2));
        assert_eq!(r.latest(), Some(("c", &3)));
        r.insert("b", 20); // re-inserting refreshes the entry
        assert_eq!(r.iter().map(|(k, _)| k).collect::<Vec<_>>(), ["c", "b"]);
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn ids_wrap_within_their_digit_budget() {
        let mut ids = IdGen::new('e', 1);
        let all: Vec<String> = (0..10).map(|_| ids.next_id()).collect();
        assert_eq!(all[0], "e1");
        assert_eq!(all[8], "e9");
        assert_eq!(all[9], "e1");
    }
}
