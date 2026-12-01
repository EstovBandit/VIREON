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

/// Adds `[from, to)` to `runs` (sorted, disjoint, half-open), joining it with every run it
/// overlaps or lies within `gap` bytes of. Runs farther apart than `gap` stay apart, so a
/// refresh of two distant reads does not cover (and look at, and copy) the bytes between
/// them. Allocation-free when the run joins an existing one; `runs` is the caller's
/// reusable storage.
pub fn push_run(runs: &mut Vec<(usize, usize)>, from: usize, to: usize, gap: usize) {
    if from >= to {
        return;
    }
    // Fast path: most refreshes of a copy come in address order, next to the last run.
    if let Some(last) = runs.last_mut() {
        if from >= last.0 && from <= last.1.saturating_add(gap) {
            last.1 = last.1.max(to);
            return;
        }
        if from > last.1.saturating_add(gap) {
            runs.push((from, to));
            return;
        }
    }
    // The first run whose end (plus gap) reaches `from`.
    let i = runs.partition_point(|&(_, e)| e.saturating_add(gap) < from);
    let mut j = i;
    let (mut lo, mut hi) = (from, to);
    while j < runs.len() && runs[j].0 <= hi.saturating_add(gap) {
        lo = lo.min(runs[j].0);
        hi = hi.max(runs[j].1);
        j += 1;
    }
    runs.splice(i..j, [(lo, hi)]);
}

/// Whether `[from, to)` lies inside one run of `runs` (sorted, disjoint).
pub fn runs_cover(runs: &[(usize, usize)], from: usize, to: usize) -> bool {
    let i = runs.partition_point(|&(_, e)| e < to);
    runs.get(i).is_some_and(|&(a, b)| a <= from && to <= b)
}

#[cfg(test)]
mod run_tests {
    use super::{push_run, runs_cover};

    const KB: usize = 1024;

    /// Two reads at both ends of a 174 MB buffer, the bytes between them dirty: the runs
    /// stay two, and the dirty gap is not covered (so not looked at or copied for them).
    #[test]
    fn distant_reads_keep_a_dirty_gap_out() {
        let mut runs = Vec::new();
        push_run(&mut runs, 0, 4 * KB, 64 * KB);
        push_run(&mut runs, 174 << 20, (174 << 20) + 256, 64 * KB);
        assert_eq!(runs, vec![(0, 4 * KB), (174 << 20, (174 << 20) + 256)]);
        assert!(!runs_cover(&runs, 64 * KB, 128 * KB));
        assert_eq!(runs.iter().map(|r| r.1 - r.0).sum::<usize>(), 4 * KB + 256);
    }

    #[test]
    fn near_and_overlapping_runs_join() {
        let mut runs = Vec::new();
        push_run(&mut runs, 100, 200, 16);
        push_run(&mut runs, 210, 300, 16); // within the gap
        push_run(&mut runs, 1000, 1100, 16);
        push_run(&mut runs, 150, 1050, 16); // bridges both
        assert_eq!(runs, vec![(100, 1100)]);
        push_run(&mut runs, 5000, 5001, 16);
        push_run(&mut runs, 0, 10, 16); // before everything, out of order
        assert_eq!(runs, vec![(0, 10), (100, 1100), (5000, 5001)]);
        assert!(runs_cover(&runs, 120, 1100) && !runs_cover(&runs, 120, 1101) && !runs_cover(&runs, 10, 11));
    }

    /// Against a bitmap: every byte asked for is covered, and nothing is covered that is
    /// farther than `gap` from a byte asked for.
    #[test]
    fn runs_cover_what_was_asked_and_no_more_than_the_gaps() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        for gap in [0, 3, 40] {
            for _ in 0..300 {
                let (mut runs, mut asked) = (Vec::new(), vec![false; 2000]);
                for _ in 0..30 {
                    let a = next() % 1990;
                    let b = a + 1 + next() % 10;
                    push_run(&mut runs, a, b, gap);
                    asked[a..b].iter_mut().for_each(|x| *x = true);
                }
                assert!(runs.windows(2).all(|w| w[0].1 + gap < w[1].0), "{runs:?}");
                for (i, &was) in asked.iter().enumerate() {
                    let covered = runs.iter().any(|&(a, b)| a <= i && i < b);
                    if was {
                        assert!(covered);
                    }
                    if covered && !was {
                        // A covered byte not asked for lies in a joined gap: asked bytes on
                        // both sides within `gap`.
                        let left = (i.saturating_sub(gap)..i).any(|k| asked[k]);
                        let right = (i + 1..(i + 1 + gap).min(2000)).any(|k| asked[k]);
                        assert!(left && right, "byte {i} covered for nothing (gap {gap})");
                    }
                }
            }
        }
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
