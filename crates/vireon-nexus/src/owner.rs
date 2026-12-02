//! Who last wrote each part of a texture subresource: the host GPU (a copy or resolve into the
//! host copy, which title memory never sees) or the title's CPU (found by the write watch). An
//! upload from title memory must bring the CPU's newer parts and leave the GPU's alone.
//!
//! Why per subresource, with epochs (`victory-gpu` `texture::GpuWritten`, review 2026-12-03):
//! the texture used to keep one "owned since" epoch for all of its levels. A GPU write into mip B
//! moved it forward, so a CPU write into mip A that came *before* it (but after A's own GPU
//! write) no longer counted as newer than A's GPU data: A was left out whole and the CPU's
//! change vanished. Here every subresource keeps its own GPU coverage, each rectangle with the
//! epoch of its last GPU write, and its own baseline for the CPU's writes outside that coverage.
//!
//! Why rectangles that replace each other: the old record pushed every submitted rectangle, so
//! a bake that copies the same block on 4,096 submissions kept 4,096 copies of one rectangle
//! and cloned them on every refresh. [`Coverage`] holds disjoint rectangles; a write subtracts
//! itself from what is there and adds itself once, so the same rectangle written again is one
//! rectangle with a newer epoch, and the writer order stays exact.
//!
//! What a dirty page cannot say: the write watch tells 64 KiB pages (4 KiB parts at best), and
//! one page holds many compressed blocks. A page written after the GPU's rectangle may have
//! changed blocks inside it or only blocks beside it. Those blocks are **ambiguous** and keep
//! the GPU's data: title memory under a GPU rectangle never held the GPU's bytes, so copying a
//! whole page over it would bring stale bytes for every block the CPU did not touch. They are
//! counted ([`Plan::ambiguous`]) so a run shows whether it happens. Blocks of such a page
//! outside every GPU rectangle are the title's and are uploaded.

/// Texels `[x0, y0, x1, y1)` of one subresource.
pub type Rect = [u32; 4];

/// The rectangles a coverage keeps exactly before it falls back to one bounding rectangle.
pub const MAX_RECTS: usize = 256;

fn area(r: &Rect) -> u64 {
    u64::from(r[2].saturating_sub(r[0])) * u64::from(r[3].saturating_sub(r[1]))
}

fn is_empty(r: &Rect) -> bool {
    r[0] >= r[2] || r[1] >= r[3]
}

fn intersect(a: &Rect, b: &Rect) -> Option<Rect> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (!is_empty(&r)).then_some(r)
}

/// `a` minus `b`, as at most four disjoint rectangles: the bands above and below `b`, then the
/// parts left and right of it.
fn subtract(a: &Rect, b: &Rect, out: &mut Vec<Rect>) {
    let Some(i) = intersect(a, b) else {
        out.push(*a);
        return;
    };
    if a[1] < i[1] {
        out.push([a[0], a[1], a[2], i[1]]);
    }
    if i[3] < a[3] {
        out.push([a[0], i[3], a[2], a[3]]);
    }
    if a[0] < i[0] {
        out.push([a[0], i[1], i[0], i[3]]);
    }
    if i[2] < a[2] {
        out.push([i[2], i[1], a[2], i[3]]);
    }
}

/// `from` minus every rectangle of `cut`, as disjoint rectangles.
pub fn subtract_all(from: &[Rect], cut: &[Rect]) -> Vec<Rect> {
    let mut left: Vec<Rect> = from.iter().copied().filter(|r| !is_empty(r)).collect();
    let mut next = Vec::new();
    for c in cut {
        next.clear();
        for r in &left {
            subtract(r, c, &mut next);
        }
        std::mem::swap(&mut left, &mut next);
    }
    left
}

/// Joins rectangles of one tag that share a whole edge, until none do. `n` is small (a level's
/// distinct writes), so the quadratic search is cheap.
fn coalesce<T: Copy + PartialEq>(rects: &mut Vec<(Rect, T)>) {
    loop {
        let mut joined = false;
        'outer: for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let ((a, ta), (b, tb)) = (rects[i], rects[j]);
                if ta != tb {
                    continue;
                }
                let side = a[1] == b[1] && a[3] == b[3] && (a[2] == b[0] || b[2] == a[0]);
                let stack = a[0] == b[0] && a[2] == b[2] && (a[3] == b[1] || b[3] == a[1]);
                if side || stack {
                    rects[i].0 = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
                    rects.swap_remove(j);
                    joined = true;
                    break 'outer;
                }
            }
        }
        if !joined {
            return;
        }
    }
}

/// Disjoint rectangles of one subresource the host GPU wrote, each with the epoch of its last
/// GPU write. Exact up to [`MAX_RECTS`]; past that, one bounding rectangle at the newest epoch
/// ([`Coverage::inexact`]): it claims more for the GPU than it wrote, which keeps GPU data, never
/// brings stale title bytes over it, and is counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    rects: Vec<(Rect, u64)>,
    inexact: bool,
}

impl Coverage {
    pub fn new() -> Self {
        Self::default()
    }

    /// The GPU wrote `r` (clamped to a `w` x `h` level) at `epoch`.
    pub fn write(&mut self, r: Rect, epoch: u64, (w, h): (u32, u32)) {
        let r = [r[0].min(w), r[1].min(h), r[2].min(w), r[3].min(h)];
        if is_empty(&r) {
            return;
        }
        let mut kept = Vec::with_capacity(self.rects.len() + 4);
        let mut pieces = Vec::with_capacity(4);
        for &(old, at) in &self.rects {
            pieces.clear();
            subtract(&old, &r, &mut pieces);
            kept.extend(pieces.iter().map(|&p| (p, at)));
        }
        kept.push((r, epoch));
        coalesce(&mut kept);
        if kept.len() > MAX_RECTS {
            let bound = kept.iter().fold([u32::MAX, u32::MAX, 0, 0], |b, (r, _)| {
                [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[2]), b[3].max(r[3])]
            });
            let newest = kept.iter().map(|&(_, at)| at).max().unwrap_or(epoch);
            kept = vec![(bound, newest)];
            self.inexact = true;
        }
        self.rects = kept;
    }

    /// The GPU's claim on `r` ends (its memory now holds other bytes: remapped).
    pub fn release(&mut self, r: Rect) {
        let mut kept = Vec::with_capacity(self.rects.len() + 4);
        let mut pieces = Vec::with_capacity(4);
        for &(old, at) in &self.rects {
            pieces.clear();
            subtract(&old, &r, &mut pieces);
            kept.extend(pieces.iter().map(|&p| (p, at)));
        }
        coalesce(&mut kept);
        self.rects = kept;
    }

    /// The GPU's rectangles written before `epoch` end (their memory was mapped again then);
    /// those written at or after it stay.
    pub fn release_older(&mut self, epoch: u64) {
        self.rects.retain(|&(_, at)| at >= epoch);
        if self.rects.is_empty() {
            self.inexact = false;
        }
    }

    pub fn clear(&mut self) {
        self.rects.clear();
        self.inexact = false;
    }

    pub fn rects(&self) -> &[(Rect, u64)] {
        &self.rects
    }

    pub fn len(&self) -> usize {
        self.rects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    /// Past [`MAX_RECTS`] the coverage became one bounding rectangle.
    pub fn inexact(&self) -> bool {
        self.inexact
    }

    /// Texels covered.
    pub fn texels(&self) -> u64 {
        self.rects.iter().map(|(r, _)| area(r)).sum()
    }

    /// Whether every texel of a `w` x `h` level is covered.
    pub fn whole(&self, (w, h): (u32, u32)) -> bool {
        self.texels() >= u64::from(w) * u64::from(h)
    }

    /// The oldest GPU write's epoch still covering something (0: none).
    pub fn oldest(&self) -> u64 {
        self.rects.iter().map(|&(_, at)| at).min().unwrap_or(0)
    }

    /// The newest GPU write's epoch (0: none).
    pub fn newest(&self) -> u64 {
        self.rects.iter().map(|&(_, at)| at).max().unwrap_or(0)
    }
}

/// Rectangles of one subresource without epochs, kept disjoint and joined: what one list's
/// copies write of it, before the list is submitted. The same block copied many times in one
/// list is one rectangle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RectSet {
    rects: Vec<(Rect, ())>,
}

impl RectSet {
    pub fn insert(&mut self, r: Rect) {
        if is_empty(&r) {
            return;
        }
        let mut kept = Vec::with_capacity(self.rects.len() + 4);
        let mut pieces = Vec::with_capacity(4);
        for &(old, ()) in &self.rects {
            pieces.clear();
            subtract(&old, &r, &mut pieces);
            kept.extend(pieces.iter().map(|&p| (p, ())));
        }
        kept.push((r, ()));
        coalesce(&mut kept);
        self.rects = kept;
    }

    pub fn rects(&self) -> impl Iterator<Item = Rect> + '_ {
        self.rects.iter().map(|&(r, ())| r)
    }

    pub fn len(&self) -> usize {
        self.rects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }
}

/// One subresource's writers: the GPU's coverage, and the epoch from which on the CPU's writes
/// outside it are not in the host copy yet (set at the GPU's first write, when the list that
/// writes it has just uploaded the title's bytes, and after each upload made around it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Writers {
    pub gpu: Coverage,
    pub since: u64,
}

impl Writers {
    /// A submitted list's GPU write of `r` at `epoch`.
    pub fn gpu_wrote(&mut self, r: Rect, epoch: u64, size: (u32, u32)) {
        if self.gpu.is_empty() {
            self.since = self.since.max(epoch);
        }
        self.gpu.write(r, epoch, size);
    }
}

/// A CPU write the write watch found: the texels of this subresource that lie in the written
/// page (or part), and the epoch that found it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touched {
    pub rect: Rect,
    pub epoch: u64,
}

/// What an upload from title memory brings of one subresource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Upload {
    /// All of it: no GPU write covers any of it.
    Whole,
    /// None of it: the GPU's, or nothing of the title's changed beside the GPU's.
    Nothing,
    /// These disjoint rectangles: the CPU's writes since [`Writers::since`] outside the GPU's
    /// coverage.
    Boxes(Vec<Rect>),
}

/// [`plan`]'s answer, with what it decided by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub upload: Upload,
    /// Texels of the GPU's coverage that a page written after that GPU write also holds: kept
    /// as the GPU's (see the module's notes).
    pub ambiguous: u64,
    /// Texels of the GPU's coverage, kept.
    pub gpu: u64,
}

/// What an upload of one `size` subresource brings, given its writers and the CPU writes the
/// write watch found in its memory (`touched`, any epoch). Pure: the caller records the upload
/// and then moves [`Writers::since`] to the epoch its title bytes were read at.
pub fn plan(writers: &Writers, size: (u32, u32), touched: &[Touched]) -> Plan {
    let gpu = &writers.gpu;
    if gpu.is_empty() {
        return Plan { upload: Upload::Whole, ambiguous: 0, gpu: 0 };
    }
    let mut ambiguous = 0;
    for t in touched {
        for &(r, at) in gpu.rects() {
            if t.epoch > at
                && let Some(i) = intersect(&t.rect, &r)
            {
                ambiguous += area(&i);
            }
        }
    }
    let newer: Vec<Rect> = touched
        .iter()
        .filter(|t| t.epoch > writers.since)
        .map(|t| [t.rect[0].min(size.0), t.rect[1].min(size.1), t.rect[2].min(size.0), t.rect[3].min(size.1)])
        .collect();
    // Disjoint first (touched pages' rectangles may overlap in tails), then the GPU's cut out.
    let mut set = RectSet::default();
    for r in newer {
        set.insert(r);
    }
    let cut: Vec<Rect> = gpu.rects().iter().map(|&(r, _)| r).collect();
    let boxes = subtract_all(&set.rects().collect::<Vec<_>>(), &cut);
    let upload = if boxes.is_empty() { Upload::Nothing } else { Upload::Boxes(boxes) };
    Plan { upload, ambiguous, gpu: gpu.texels() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVEL: (u32, u32) = (256, 256);

    fn texels_of(rects: &[Rect]) -> u64 {
        rects.iter().map(area).sum()
    }

    fn inside(rects: &[Rect], x: u32, y: u32) -> bool {
        rects.iter().any(|r| r[0] <= x && x < r[2] && r[1] <= y && y < r[3])
    }

    /// The review's order: the GPU writes a rectangle of mip A at 10, the CPU writes outside it
    /// (found at 20), the GPU writes mip B at 30, then A is refreshed. A's CPU change is brought,
    /// its GPU rectangle kept; B's later write does not move A's epochs.
    #[test]
    fn a_later_gpu_write_into_another_mip_keeps_the_first_mips_cpu_change() {
        let (mut a, mut b) = (Writers::default(), Writers::default());
        a.gpu_wrote([0, 0, 64, 64], 10, LEVEL);
        let cpu = Touched { rect: [128, 128, 192, 192], epoch: 20 };
        b.gpu_wrote([0, 0, 128, 128], 30, (128, 128));
        let p = plan(&a, LEVEL, &[cpu]);
        assert_eq!(p.upload, Upload::Boxes(vec![[128, 128, 192, 192]]));
        assert_eq!(p.ambiguous, 0);
        assert_eq!(p.gpu, 64 * 64);
        // B's own refresh: the CPU write is in A's memory, not B's: nothing touched.
        assert_eq!(plan(&b, (128, 128), &[]).upload, Upload::Nothing);
    }

    /// Two GPU writes into one mip around a CPU write: the CPU's texels the later GPU write
    /// covers are the GPU's (it is newer), the rest of the CPU's are brought.
    #[test]
    fn two_gpu_writes_in_one_mip_order_against_the_cpu() {
        let mut a = Writers::default();
        a.gpu_wrote([0, 0, 64, 64], 10, LEVEL);
        let cpu = Touched { rect: [64, 0, 192, 64], epoch: 20 };
        a.gpu_wrote([64, 0, 128, 64], 30, LEVEL);
        let p = plan(&a, LEVEL, &[cpu]);
        assert_eq!(p.upload, Upload::Boxes(vec![[128, 0, 192, 64]]));
        // Not ambiguous: the CPU's page is older than the GPU write over it.
        assert_eq!(p.ambiguous, 0);
        // Two rectangles: their writers differ.
        assert_eq!(a.gpu.rects(), &[([0, 0, 64, 64], 10), ([64, 0, 128, 64], 30)]);
    }

    /// A page written after the GPU's rectangle that also holds texels beside it: the GPU's
    /// texels are kept (ambiguous, counted), the others brought.
    #[test]
    fn a_page_over_the_gpus_edge_keeps_the_gpus_texels() {
        let mut a = Writers::default();
        a.gpu_wrote([0, 0, 64, 64], 10, LEVEL);
        let p = plan(&a, LEVEL, &[Touched { rect: [32, 0, 96, 64], epoch: 20 }]);
        assert_eq!(p.upload, Upload::Boxes(vec![[64, 0, 96, 64]]));
        assert_eq!(p.ambiguous, 32 * 64);
    }

    /// A page wholly under the GPU's rectangle and written after it: nothing is brought.
    #[test]
    fn a_page_inside_the_gpus_rectangle_brings_nothing() {
        let mut a = Writers::default();
        a.gpu_wrote([0, 0, 256, 256], 10, LEVEL);
        let p = plan(&a, LEVEL, &[Touched { rect: [0, 0, 64, 64], epoch: 20 }]);
        assert_eq!(p.upload, Upload::Nothing);
        assert_eq!(p.ambiguous, 64 * 64);
        assert!(a.gpu.whole(LEVEL));
    }

    /// CPU writes from before the GPU's first write are in the host copy already (the list that
    /// writes it uploads first): not brought again, and never over the GPU.
    #[test]
    fn cpu_writes_older_than_the_baseline_are_not_brought() {
        let mut a = Writers::default();
        a.gpu_wrote([0, 0, 64, 64], 10, LEVEL);
        let old = Touched { rect: [128, 0, 192, 64], epoch: 9 };
        assert_eq!(plan(&a, LEVEL, &[old]).upload, Upload::Nothing);
        // Uploaded at 20: what was found up to 20 is in.
        a.since = 20;
        let seen = Touched { rect: [128, 0, 192, 64], epoch: 20 };
        assert_eq!(plan(&a, LEVEL, &[seen]).upload, Upload::Nothing);
        let new = Touched { rect: [128, 0, 192, 64], epoch: 21 };
        assert_eq!(plan(&a, LEVEL, &[new]).upload, Upload::Boxes(vec![[128, 0, 192, 64]]));
    }

    /// A level no GPU write touched is the title's: the normal whole upload.
    #[test]
    fn a_level_the_gpu_never_wrote_is_the_titles() {
        assert_eq!(plan(&Writers::default(), LEVEL, &[]).upload, Upload::Whole);
    }

    /// The same rectangle on 4,096 submissions is one rectangle, at the last epoch.
    #[test]
    fn one_rectangle_written_4096_times_is_kept_once() {
        let mut a = Writers::default();
        for epoch in 1..=4096 {
            a.gpu_wrote([16, 16, 48, 80], epoch, LEVEL);
        }
        assert_eq!(a.gpu.rects(), &[([16, 16, 48, 80], 4096)]);
        let mut list = RectSet::default();
        for _ in 0..4096 {
            list.insert([16, 16, 48, 80]);
        }
        assert_eq!(list.len(), 1);
    }

    /// An atlas's blocks written in any order stay exact, and their neighbours untouched by the
    /// GPU are brought when the CPU writes them.
    #[test]
    fn atlas_blocks_stay_exact() {
        let mut a = Writers::default();
        let mut epoch = 0;
        for by in 0..4u32 {
            for bx in (0..8u32).rev() {
                if (bx + by) % 3 == 0 {
                    continue;
                }
                epoch += 1;
                a.gpu_wrote([bx * 32, by * 32, bx * 32 + 32, by * 32 + 32], epoch, LEVEL);
            }
        }
        assert!(!a.gpu.inexact());
        let rects: Vec<Rect> = a.gpu.rects().iter().map(|&(r, _)| r).collect();
        for y in (0..128).step_by(8) {
            for x in (0..256).step_by(8) {
                let gpu = (x / 32 + y / 32) % 3 != 0;
                assert_eq!(inside(&rects, x, y), gpu, "({x},{y})");
            }
        }
        // The CPU rewrites the top band (after every GPU write): its texels the GPU did not
        // write come up, the GPU's are kept.
        let p = plan(&a, LEVEL, &[Touched { rect: [0, 0, 256, 32], epoch: 100 }]);
        let Upload::Boxes(boxes) = p.upload else { panic!("{p:?}") };
        assert_eq!(texels_of(&boxes), 3 * 32 * 32);
        for &b in &boxes {
            assert!(rects.iter().all(|r| intersect(r, &b).is_none()), "{b:?} over the GPU's");
        }
    }

    /// Overlapping writes in any order: every texel's owner is the last write over it.
    #[test]
    fn overlapping_writes_keep_the_last_writers_epoch() {
        let mut a = Coverage::new();
        a.write([0, 0, 100, 100], 1, LEVEL);
        a.write([50, 50, 150, 150], 2, LEVEL);
        a.write([25, 25, 75, 75], 3, LEVEL);
        let at = |x: u32, y: u32| a.rects().iter().find(|(r, _)| r[0] <= x && x < r[2] && r[1] <= y && y < r[3]).map(|&(_, e)| e);
        assert_eq!(at(10, 10), Some(1));
        assert_eq!(at(60, 60), Some(3));
        assert_eq!(at(90, 90), Some(2));
        assert_eq!(at(140, 140), Some(2));
        assert_eq!(at(200, 200), None);
        assert_eq!(a.texels(), 100 * 100 + 100 * 100 - 50 * 50);
        // Disjoint.
        for (i, (r, _)) in a.rects().iter().enumerate() {
            for (s, _) in &a.rects()[i + 1..] {
                assert!(intersect(r, s).is_none());
            }
        }
    }

    /// Past the exact limit: one bounding rectangle, flagged, newest epoch; still never smaller
    /// than what the GPU wrote.
    #[test]
    fn too_many_rectangles_fall_back_to_their_bound() {
        let mut a = Coverage::new();
        let big = (4096, 4096);
        let n = MAX_RECTS as u32 + 8;
        // Scattered single texels: nothing joins.
        let at = |i: u32| [i * 2, (i * 7) % 4000, i * 2 + 1, (i * 7) % 4000 + 1];
        for i in 0..n {
            a.write(at(i), u64::from(i) + 1, big);
        }
        assert!(a.inexact());
        assert!(a.len() < MAX_RECTS);
        assert_eq!(a.newest(), u64::from(n));
        let rects: Vec<Rect> = a.rects().iter().map(|&(r, _)| r).collect();
        assert!((0..n).all(|i| inside(&rects, at(i)[0], at(i)[1])), "a texel the GPU wrote fell out");
    }

    /// Two host copies over one memory (aliases): the same CPU write is planned against each
    /// one's own GPU coverage.
    #[test]
    fn aliases_plan_one_cpu_write_against_their_own_coverage() {
        let (mut x, mut y) = (Writers::default(), Writers::default());
        x.gpu_wrote([0, 0, 128, 256], 10, LEVEL);
        y.gpu_wrote([128, 0, 256, 256], 10, LEVEL);
        let cpu = [Touched { rect: [0, 0, 256, 64], epoch: 20 }];
        assert_eq!(plan(&x, LEVEL, &cpu).upload, Upload::Boxes(vec![[128, 0, 256, 64]]));
        assert_eq!(plan(&y, LEVEL, &cpu).upload, Upload::Boxes(vec![[0, 0, 128, 64]]));
    }

    /// A remap: the memory under the GPU's rectangle now holds other bytes; the claim ends and
    /// the level is the title's again.
    #[test]
    fn a_remap_releases_the_gpus_claim() {
        let mut a = Writers::default();
        a.gpu_wrote([0, 0, 64, 64], 10, LEVEL);
        a.gpu.release([0, 0, 256, 256]);
        assert_eq!(plan(&a, LEVEL, &[]).upload, Upload::Whole);
        a.gpu.write([0, 0, 64, 64], 30, LEVEL);
        a.gpu.release([0, 0, 32, 64]);
        assert_eq!(a.gpu.rects(), &[([32, 0, 64, 64], 30)]);
    }

    /// Mips sharing one tail block: a write to the tail page touches several mips; each is
    /// planned against its own coverage.
    #[test]
    fn a_tail_page_touches_each_tail_mip_on_its_own() {
        let mut m6 = Writers::default();
        m6.gpu_wrote([0, 0, 4, 4], 10, (4, 4));
        let m5 = Writers::default();
        let page = |size: (u32, u32)| [Touched { rect: [0, 0, size.0, size.1], epoch: 20 }];
        assert_eq!(plan(&m6, (4, 4), &page((4, 4))).upload, Upload::Nothing);
        assert_eq!(plan(&m6, (4, 4), &page((4, 4))).ambiguous, 16);
        assert_eq!(plan(&m5, (8, 8), &page((8, 8))).upload, Upload::Whole);
    }

    /// A remap ends the rectangles written before it, not those written after.
    #[test]
    fn a_remap_ends_only_older_rectangles() {
        let mut a = Coverage::new();
        a.write([0, 0, 64, 64], 10, LEVEL);
        a.write([128, 0, 192, 64], 30, LEVEL);
        assert_eq!(a.oldest(), 10);
        a.release_older(20);
        assert_eq!(a.rects(), &[([128, 0, 192, 64], 30)]);
        a.release_older(31);
        assert!(a.is_empty());
    }

    #[test]
    fn subtracting_leaves_exactly_the_rest() {
        let from = [[0, 0, 10, 10]];
        let left = subtract_all(&from, &[[2, 2, 5, 5], [4, 4, 8, 8]]);
        assert_eq!(texels_of(&left), 100 - 9 - 16 + 1);
        for y in 0..10 {
            for x in 0..10 {
                let cut = (2..5).contains(&x) && (2..5).contains(&y) || (4..8).contains(&x) && (4..8).contains(&y);
                assert_eq!(inside(&left, x, y), !cut, "({x},{y})");
            }
        }
    }
}
