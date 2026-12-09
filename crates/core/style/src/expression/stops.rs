// The stops of an `interpolate` or a `step`, plus the stops that cover a
// zoom range.
//
// Keys are ordered with `<`: equivalent keys (-0 and +0) are one key.

use std::cmp::Ordering;

use crate::expression::Expr;
use crate::range::Range;

/// The stops of a curve: outputs by input key, in key order. The keys are
/// kept apart from the outputs, so that finding a stop reads only keys.
#[derive(Clone, Default, PartialEq, mln_wire::Wire)]
pub struct Stops {
    keys: Vec<f64>,
    outputs: Vec<Expr>,
}

impl Stops {
    #[must_use]
    pub fn new() -> Self {
        Stops::default()
    }

    /// The first index whose key is not less than `key`.
    #[must_use]
    pub(crate) fn lower_bound(&self, key: f64) -> usize {
        self.keys.partition_point(|k| *k < key)
    }

    /// The first index whose key is greater than `key`.
    #[must_use]
    pub(crate) fn upper_bound(&self, key: f64) -> usize {
        self.keys.partition_point(|k| key.partial_cmp(k) != Some(Ordering::Less))
    }

    /// Inserts `value` at `key` unless `key` is already present; returns
    /// whether it inserted.
    pub fn emplace(&mut self, key: f64, value: Expr) -> bool {
        let i = self.lower_bound(key);
        if i < self.keys.len() && key.partial_cmp(&self.keys[i]) != Some(Ordering::Less) {
            return false;
        }
        self.keys.insert(i, key);
        self.outputs.insert(i, value);
        true
    }

    /// Inserts `value` at `key`, or replaces the output there.
    #[cfg(any(test, feature = "dsl"))]
    pub(crate) fn insert_or_assign(&mut self, key: f64, value: Expr) {
        let i = self.lower_bound(key);
        if i < self.keys.len() && key.partial_cmp(&self.keys[i]) != Some(Ordering::Less) {
            self.outputs[i] = value;
        } else {
            self.keys.insert(i, key);
            self.outputs.insert(i, value);
        }
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.keys.len()
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    #[must_use]
    pub(crate) fn key(&self, i: usize) -> f64 {
        self.keys[i]
    }

    #[must_use]
    pub(crate) fn output(&self, i: usize) -> &Expr {
        &self.outputs[i]
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (f64, &Expr)> {
        self.keys.iter().copied().zip(&self.outputs)
    }

    pub(crate) fn values(&self) -> std::slice::Iter<'_, Expr> {
        self.outputs.iter()
    }
}

/// The smallest range of stops that covers the interval from `lower` to
/// `upper`.
#[must_use]
pub(crate) fn covering_stops(stops: &Stops, lower: f64, upper: f64) -> Range<f64> {
    debug_assert!(!stops.is_empty());
    covering_keys(&stops.keys, lower, upper)
}

/// The keys of the smallest range of `keys`, in ascending order, that covers
/// the interval from `lower` to `upper`: from the last key at or below
/// `lower` to the first at or above `upper`, or the keys at the ends where
/// there is none. NaN without keys.
fn covering_keys(keys: &[f64], lower: f64, upper: f64) -> Range<f64> {
    let Some(&last) = keys.last() else {
        return Range::new(f64::NAN, f64::NAN);
    };
    let lower_bound = |key: f64| keys.partition_point(|k| *k < key);
    let min_it = lower_bound(lower);
    let max_it = lower_bound(upper);

    // `min_it` is the first key at or above `lower`: the one before it is the
    // last at or below, unless it is `lower` itself.
    let min = match keys.get(min_it) {
        None => last,
        Some(&key) if min_it > 0 && key > lower => keys[min_it - 1],
        Some(&key) => key,
    };
    let max = keys.get(max_it).copied().unwrap_or(last);
    Range::new(min, max)
}

#[cfg(kani)]
#[path = "stops_proof.rs"]
mod proofs;
