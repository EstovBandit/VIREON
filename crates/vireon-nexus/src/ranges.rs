//! A set of byte ranges kept sorted and joined: what was written, what is owed, what a
//! flight declares. Half-open `[start, end)` throughout.

/// Sorted, disjoint, non-touching half-open ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RangeSet {
    runs: Vec<(u64, u64)>,
}

impl RangeSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub fn runs(&self) -> &[(u64, u64)] {
        &self.runs
    }

    /// Bytes covered.
    pub fn total(&self) -> u64 {
        self.runs.iter().map(|(a, b)| b - a).sum()
    }

    /// The index of the first run that ends at or after `at` (runs that touch `at` count).
    fn first_reaching(&self, at: u64) -> usize {
        self.runs.partition_point(|&(_, end)| end < at)
    }

    pub fn insert(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let i = self.first_reaching(start);
        let mut j = i;
        let (mut lo, mut hi) = (start, end);
        while j < self.runs.len() && self.runs[j].0 <= end {
            lo = lo.min(self.runs[j].0);
            hi = hi.max(self.runs[j].1);
            j += 1;
        }
        self.runs.splice(i..j, [(lo, hi)]);
    }

    pub fn remove(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let i = self.runs.partition_point(|&(_, e)| e <= start);
        let mut j = i;
        let mut keep = Vec::with_capacity(2);
        while j < self.runs.len() && self.runs[j].0 < end {
            let (a, b) = self.runs[j];
            if a < start {
                keep.push((a, start));
            }
            if b > end {
                keep.push((end, b));
            }
            j += 1;
        }
        self.runs.splice(i..j, keep);
    }

    /// Whether any byte of `[start, end)` is in the set.
    pub fn overlaps(&self, start: u64, end: u64) -> bool {
        let i = self.runs.partition_point(|&(_, e)| e <= start);
        start < end && self.runs.get(i).is_some_and(|&(a, _)| a < end)
    }

    /// Whether every byte of `[start, end)` is in the set.
    pub fn covers(&self, start: u64, end: u64) -> bool {
        if start >= end {
            return true;
        }
        let i = self.runs.partition_point(|&(_, e)| e <= start);
        self.runs.get(i).is_some_and(|&(a, b)| a <= start && b >= end)
    }

    /// The parts of `[start, end)` in the set.
    pub fn within(&self, start: u64, end: u64) -> impl Iterator<Item = (u64, u64)> + '_ {
        let i = self.runs.partition_point(|&(_, e)| e <= start);
        self.runs[i..].iter().take_while(move |&&(a, _)| a < end).map(move |&(a, b)| (a.max(start), b.min(end)))
    }
}

#[cfg(test)]
mod tests {
    use super::RangeSet;

    /// The set as a bitmap over `0..n`, the reference.
    fn bits(s: &RangeSet, n: u64) -> Vec<bool> {
        (0..n).map(|i| s.overlaps(i, i + 1)).collect()
    }

    #[test]
    fn matches_a_bitmap_under_random_edits() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..200 {
            let (mut s, mut r) = (RangeSet::new(), vec![false; 300]);
            for _ in 0..60 {
                let a = next() % 300;
                let b = (a + next() % 40).min(300);
                if next() % 3 == 0 {
                    s.remove(a, b);
                    r[a as usize..b as usize].fill(false);
                } else {
                    s.insert(a, b);
                    r[a as usize..b as usize].fill(true);
                }
                assert_eq!(bits(&s, 300), r);
                // Joined: no two runs touch.
                assert!(s.runs().windows(2).all(|w| w[0].1 < w[1].0));
                let (x, y) = (next() % 300, next() % 300);
                let (x, y) = (x.min(y), x.max(y));
                assert_eq!(s.covers(x, y), r[x as usize..y as usize].iter().all(|&b| b));
                assert_eq!(s.overlaps(x, y), r[x as usize..y as usize].iter().any(|&b| b));
                assert_eq!(s.within(x, y).map(|(a, b)| b - a).sum::<u64>(), r[x as usize..y as usize].iter().filter(|&&b| b).count() as u64);
            }
            assert_eq!(s.total(), r.iter().filter(|&&b| b).count() as u64);
        }
    }
}
