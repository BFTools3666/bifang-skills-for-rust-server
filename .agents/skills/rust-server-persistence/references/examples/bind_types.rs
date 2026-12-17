//! One bounded sampler per statement cache. Only call from debug or targeted tests.
#![cfg(any(debug_assertions, test))]
use std::collections::HashMap;

pub struct BindTypes<T> {
    slots: HashMap<u64, Vec<T>>,
    limit: usize,
}

#[derive(Debug, PartialEq)]
pub enum Observation {
    Recorded,
    Matched,
    ChangedAt(usize),
    Unsampled,
}

impl<T: PartialEq> BindTypes<T> {
    pub fn new(limit: usize) -> Self {
        Self {
            slots: HashMap::new(),
            limit,
        }
    }

    pub fn check(&mut self, fingerprint: u64, types: Vec<T>) -> Observation {
        if let Some(first) = self.slots.get(&fingerprint) {
            if let Some(index) = first.iter().zip(&types).position(|(a, b)| a != b) {
                return Observation::ChangedAt(index + 1);
            }
            return if first.len() == types.len() {
                Observation::Matched
            } else {
                Observation::ChangedAt(first.len().min(types.len()) + 1)
            };
        }
        if self.slots.len() == self.limit {
            return Observation::Unsampled;
        }
        self.slots.insert(fingerprint, types);
        Observation::Recorded
    }
}

#[test]
fn detects_width_and_arity_without_replacing_the_baseline() {
    use Observation::*;
    let mut seen = BindTypes::new(1);
    assert_eq!(seen.check(7, vec!["text", "i16"]), Recorded);
    assert_eq!(seen.check(7, vec!["text", "i32"]), ChangedAt(2));
    assert_eq!(seen.check(7, vec!["text"]), ChangedAt(2));
    assert_eq!(seen.check(8, vec!["text"]), Unsampled);
    assert_eq!(seen.check(7, vec!["text", "i16"]), Matched);
}
