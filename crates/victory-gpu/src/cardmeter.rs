//! What the card's time goes to, by kind of list, in every run.
//!
//! The card's clock (`crate::host`) says how long the card had work of
//! ours, not which work. The timing run (`VICTORY_GPU_TIMING`) names every
//! title command but sends each list on its own, which changes the frame,
//! and it never timed the lists the layer adds for itself: the one that
//! brings copies in the card's memory up to date and hashes their pieces
//! again, and the one that compares pieces after a submission's lists.
//! Run 187's table left 64 ms a frame of card time unexplained beside
//! them (40 ms by the count outside timing runs); with draw windows off
//! the card is the frame's limit (run 225: 85 to 98 % busy), so that sum
//! decides what is worth changing.
//!
//! Here a list gets one timestamp where it begins and one where it ends,
//! both resolved into one read-back buffer by the list itself. The card
//! writes them when it gets there; a pair is read a second and a half
//! after it was recorded, when every flight of that time has long landed,
//! and its length goes to the totals by kind. So the frame-rate
//! line's card figures are of the frames of a moment ago: right for the
//! usual frame, not for placing one long frame.
//!
//! VIREON: a pair belongs to the submission that carried its list. When the
//! list is sent, the pair learns that submission's value on the host's
//! fence and the frame it went in ([`submitted`]); it is read once that
//! value has completed (asked without waiting), not after a fixed time. A
//! pair whose list was reset unsent, or never sent within [`STALE`], is
//! counted unsubmitted; one whose submission completed without both stamps
//! written is incomplete; one the ring had no room for is dropped; and the
//! ones still out when the run ends are unfinished ([`finish`]). Each is a
//! row of `VICTORY_GPU_CSV` with its status, so the summary can tell a frame
//! all of whose lists were timed from one that only looks so.
//!
//! On by default in every build, diagnostics or not (it is the card's time by kind of list that
//! `VICTORY_GPU_TIMING` cannot give without changing the frame); `VICTORY_CARD_METER=0` turns it off. Two
//! queries and a resolve a list. The frame-rate line is followed by the
//! per-kind totals ([`line`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// What a timed list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Ours: changed bytes go up to copies in the card's memory and their
    /// pieces are hashed again (`Host::card_before`).
    Sync,
    /// Ours: the compare of the pieces a submission's shaders may have
    /// written, and the fetch of the flagged ones inside the flight.
    Check,
    /// Every other host list: the title's own, our present copies.
    Lists,
    /// Inside one of those: from where a pipeline is bound to where the
    /// next one is, or the list ends ([`begin_named`]).
    Pipeline,
}

/// Since the last frame-rate line: microseconds and lists of ours that bring
/// the card's copies up to date (sync), of ours that compare (check), and of
/// every other host list.
static TOTALS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Pairs of timestamps in the ring.
const PAIRS: u32 = 32768;

/// A pair being recorded: its place in the ring, or none.
#[derive(Clone, Copy)]
pub(crate) struct Span(u32);

impl Span {
    pub(crate) const NONE: Span = Span(u32::MAX);
    /// For keeping in an atomic.
    pub(crate) fn raw(self) -> u32 {
        self.0
    }
    pub(crate) fn from_raw(raw: u32) -> Span {
        Span(raw)
    }
}

struct Meter {
    heap: ID3D12QueryHeap,
    back: ID3D12Resource,
    /// The read-back buffer's bytes, mapped for good.
    mapped: usize,
    /// Ticks a second of the queue's clock.
    frequency: u64,
    /// Where every pair stands ([`Ledger`]).
    ledger: Ledger,
    /// What the list of a pair mostly is ([`end_named`]), by place, until
    /// the pair is read.
    names: std::collections::HashMap<u32, String>,
    /// Since the last table: by name, the lists and their microseconds.
    by_name: std::collections::HashMap<String, (u64, u64)>,
    /// The same by pipeline ([`begin_named`]): the times it was bound and
    /// the microseconds until the next one was.
    by_pipeline: std::collections::HashMap<String, (u64, u64)>,
    /// Frames since the last table.
    frames: u64,
}

// SAFETY: host objects (free-threaded) and a mapping only read, behind a lock.
unsafe impl Send for Meter {}

static METER: Mutex<Option<Option<Meter>>> = Mutex::new(None);

/// Whether lists are timed.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var_os("VICTORY_CARD_METER") {
        Some(v) => v != "0",
        // On in every build: two timestamps and a resolve a list.
        None => true,
    })
}

fn make() -> Option<Meter> {
    let host = crate::host::host()?;
    let device = &host.device;
    let mut heap: Option<ID3D12QueryHeap> = None;
    let mut back: Option<ID3D12Resource> = None;
    let readback = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: u64::from(PAIRS) * 16,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    // SAFETY: plain object creation; the buffer is mapped once and stays so.
    unsafe {
        device
            .CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: PAIRS * 2, NodeMask: 0 },
                &mut heap,
            )
            .ok()?;
        device
            .CreateCommittedResource(&readback, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)
            .ok()?;
        let (heap, back) = (heap?, back?);
        let mut mapped = std::ptr::null_mut();
        back.Map(0, None, Some(&mut mapped)).ok()?;
        let frequency = host.timestamp_frequency();
        if mapped.is_null() || frequency == 0 {
            return None;
        }
        tracing::info!(
            "the card's time is measured by kind of list, a timestamp where each list begins and ends (VICTORY_CARD_METER=0: not)"
        );
        Some(Meter {
            heap,
            back,
            mapped: mapped as usize,
            frequency,
            ledger: Ledger::new(PAIRS),
            names: Default::default(),
            by_name: Default::default(),
            by_pipeline: Default::default(),
            frames: 0,
        })
    }
}

/// For the frame-rate line, over `frames` frames: the card's time per frame
/// by kind of list, as read since the last line (of the frames a moment ago,
/// see the module's notes).
pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let [sync_us, syncs, check_us, checks, lists_us, lists] = [0, 1, 2, 3, 4, 5].map(|i| TOTALS[i].swap(0, Relaxed));
    let ms = |us: u64| us as f64 / 1e3 / frames;
    let o: [u64; 5] = std::array::from_fn(|i| OUTCOMES[i].load(Relaxed));
    tracing::info!(
        "the card's time per frame by kind of list (card meter, read once their submission completed; since the start \
         {} pairs complete, {} incomplete, {} unsubmitted, {} dropped for want of room, {} unfinished): {:.1} ms in the title's \
         {:.0} lists and our present copies, {:.1} ms in {:.0} of our lists that bring the card's copies up to date, \
         {:.1} ms in {:.0} of our compare lists",
        o[0],
        o[1],
        o[2],
        o[3],
        o[4],
        ms(lists_us),
        lists as f64 / frames,
        ms(sync_us),
        syncs as f64 / frames,
        ms(check_us),
        checks as f64 / frames
    );
}

/// A list of `kind` begins here: the first timestamp of a pair.
pub(crate) fn begin(list: &ID3D12GraphicsCommandList, kind: Kind) -> Span {
    if !on() {
        return Span::NONE;
    }
    let mut meter = METER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(m) = meter.get_or_insert_with(make) else {
        return Span::NONE;
    };
    // The ring must not come round to pairs that were not read yet: no room
    // is a dropped pair, counted.
    let frame = crate::queue::frame_count();
    let Some(pair) = m.ledger.alloc(kind, frame, std::time::Instant::now()) else {
        // A row all the same: the frame lost a timed list, and must not read
        // as one all of whose lists were timed.
        drop(meter);
        write_rows(&[Row { frame, kind, fence: None, us: None, status: Status::Dropped }]);
        return Span::NONE;
    };
    // Zeros where the card will put the pair: what is still zeros once its
    // submission completed was never written (no stale stamps of the ring's
    // last round read as a time).
    // SAFETY: the pair's sixteen bytes of the mapped read-back buffer, which
    // the card writes only when a list that was recorded after this runs.
    unsafe { std::ptr::write_bytes((m.mapped as *mut u64).add(pair as usize * 2), 0, 2) };
    // SAFETY: an open list and our query heap.
    unsafe { list.EndQuery(&m.heap, D3D12_QUERY_TYPE_TIMESTAMP, pair * 2) };
    if matches!(kind, Kind::Sync | Kind::Check) {
        OWN.with_borrow_mut(|own| own.push(pair));
    }
    Span(pair)
}

thread_local! {
    /// Pairs of our own lists (sync, check) begun on this thread and not
    /// sent yet: they go with the next submission this thread sends
    /// ([`submitted_own`]).
    static OWN: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The lists of `pairs` (raw [`Span`]s; `u32::MAX` ones are none) were sent
/// in the submission behind which the host's fence gets `fence`.
pub(crate) fn submitted(pairs: impl IntoIterator<Item = u32>, fence: u64) {
    if !on() {
        return;
    }
    let frame = crate::queue::frame_count();
    let mut meter = METER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(Some(m)) = meter.as_mut() else {
        return;
    };
    for pair in pairs.into_iter().filter(|&p| p != u32::MAX) {
        m.ledger.submitted(pair, fence, frame);
    }
}

/// This thread's own lists begun since its last submission went in the one
/// behind which the host's fence gets `fence`.
pub(crate) fn submitted_own(fence: u64) {
    let pairs = OWN.with_borrow_mut(std::mem::take);
    if !pairs.is_empty() {
        submitted(pairs, fence);
    }
}

/// The lists of `pairs` were reset without being sent: their pairs will
/// never be written.
pub(crate) fn unsubmitted(pairs: impl IntoIterator<Item = u32>) {
    if !on() {
        return;
    }
    let rows: Vec<Row> = {
        let mut meter = METER.lock().unwrap_or_else(|e| e.into_inner());
        let Some(Some(m)) = meter.as_mut() else {
            return;
        };
        pairs.into_iter().filter(|&p| p != u32::MAX).filter_map(|p| m.ledger.unsubmitted(p)).collect()
    };
    write_rows(&rows);
}

/// The list ends here: the pair's second timestamp, and both go to the
/// read-back buffer when the card has run the list.
pub(crate) fn end(list: &ID3D12GraphicsCommandList, span: Span) {
    if span.0 == u32::MAX {
        return;
    }
    let meter = METER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(Some(m)) = meter.as_ref() else {
        return;
    };
    // SAFETY: an open list, our heap and our read-back buffer, the pair's
    // own sixteen bytes of it.
    unsafe {
        list.EndQuery(&m.heap, D3D12_QUERY_TYPE_TIMESTAMP, span.0 * 2 + 1);
        list.ResolveQueryData(&m.heap, D3D12_QUERY_TYPE_TIMESTAMP, span.0 * 2, 2, &m.back, u64::from(span.0) * 16);
    }
}

/// Whether the card's time is also measured pipeline by pipeline inside the
/// title's lists (`VICTORY_CARD_METER_PIPELINES=1`; off by default: two
/// more queries and a resolve at every change of pipeline).
pub(crate) fn pipelines() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var_os("VICTORY_CARD_METER_PIPELINES").is_some_and(|v| v == "1"))
}

/// The pipeline `name` is bound on `list` here: the first timestamp of a
/// pair that [`end`] closes where the next pipeline is bound or the list
/// ends. What the card does between the two (the draws or dispatches of
/// that pipeline, and what the layer records around them) is that
/// pipeline's time in the table.
pub(crate) fn begin_named(list: &ID3D12GraphicsCommandList, name: &str) -> Span {
    let span = begin(list, Kind::Pipeline);
    if span.0 != u32::MAX {
        let mut meter = METER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(Some(m)) = meter.as_mut() {
            m.names.insert(span.0, name.to_owned());
        }
    }
    span
}

/// [`end`] for one of the title's lists, with what it mostly is: the
/// pipelines it binds (`names`, in order, as the list keeps them). Every
/// 256 frames the card's time is logged by that name: which of the title's
/// passes the card's time goes to, in a run like any other (the timing run
/// that names every command sends each list alone and needs the
/// device-removed notes).
pub(crate) fn end_named(list: &ID3D12GraphicsCommandList, span: Span, names: &std::collections::BTreeSet<String>) {
    if span.0 == u32::MAX {
        return;
    }
    end(list, span);
    let name = name_of(names);
    let mut meter = METER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(Some(m)) = meter.as_mut() {
        m.names.insert(span.0, name);
    }
}

/// A list's name in the table: how many pipelines it binds and the first
/// two of them (the set is in the order of the names, so a pass has the
/// same name every frame).
fn name_of(names: &std::collections::BTreeSet<String>) -> String {
    let short = |n: &String| n.chars().take(60).collect::<String>();
    let mut first = names.iter();
    match (first.next(), first.next()) {
        (None, _) => "no pipeline (copies, clears, barriers)".to_string(),
        (Some(a), None) => format!("1 pipeline: {}", short(a)),
        (Some(a), Some(b)) => format!("{} pipelines: {} / {}", names.len(), short(a), short(b)),
    }
}

/// Microseconds between two timestamps of a clock of `frequency` ticks a
/// second; 0 if the second is not after the first (a pair the card has not
/// written, or a list that never ran).
fn micros(begin: u64, end: u64, frequency: u64) -> u64 {
    if end <= begin || frequency == 0 {
        return 0;
    }
    ((end - begin) as u128 * 1_000_000 / frequency as u128).min(10_000_000) as u64
}

/// `VICTORY_GPU_CSV=<path>` (VIREON; unset: none): every timed list as
/// `frame,kind,queue,fence,gpu_us,complete,status`: the frame its list was
/// sent in (`crate::queue::frame_count`, or the one it was recorded in for a
/// list never sent), its kind, the queue (the host's direct queue, which the
/// meter's lists go to), its submission's value on the host's fence (empty
/// if never sent), its time, `complete` 1 for a timed list, and its status:
/// `complete`, `incomplete` (sent and completed without both stamps),
/// `unsubmitted` (reset or left unsent), `unfinished` (still out when the run
/// ended), `dropped` (no room in the ring: not timed). Rows are written outside the meter's lock, flushed at most once a
/// second and at [`finish`]. The file is made new (never overwritten): one
/// per run.
static CSV: Mutex<Option<Option<Csv>>> = Mutex::new(None);

struct Csv {
    out: std::io::BufWriter<std::fs::File>,
    flushed: std::time::Instant,
}

fn write_rows(rows: &[Row]) {
    use std::io::Write;
    if rows.is_empty() {
        return;
    }
    let mut file = CSV.lock().unwrap_or_else(|e| e.into_inner());
    let out = file.get_or_insert_with(|| {
        let path = std::env::var_os("VICTORY_GPU_CSV")?;
        let made = std::fs::File::create_new(&path).and_then(|f| {
            let mut w = std::io::BufWriter::new(f);
            writeln!(w, "{CSV_HEADER}")?;
            Ok(w)
        });
        made.inspect_err(|e| tracing::warn!(path = %std::path::Path::new(&path).display(), error = %e, "no GPU timing CSV"))
            .ok()
            .map(|out| Csv { out, flushed: std::time::Instant::now() })
    });
    let Some(csv) = out else { return };
    let mut ok = rows.iter().all(|r| writeln!(csv.out, "{}", r.csv()).is_ok());
    if ok && csv.flushed.elapsed() >= std::time::Duration::from_secs(1) {
        ok = csv.out.flush().is_ok();
        csv.flushed = std::time::Instant::now();
    }
    if !ok {
        *file = Some(None);
    }
}

/// The run ends (a clean exit, or the device lost): the pairs still out are
/// written as unfinished and the CSV is flushed. Safe to call more than once.
pub fn finish() {
    use std::io::Write;
    let rows = {
        let mut meter = METER.lock().unwrap_or_else(|e| e.into_inner());
        match meter.as_mut() {
            Some(Some(m)) => m.ledger.finish(),
            _ => Vec::new(),
        }
    };
    write_rows(&rows);
    if let Some(Some(csv)) = CSV.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        let _ = csv.out.flush();
    }
}

const CSV_HEADER: &str = "frame,kind,queue,fence,gpu_us,complete,status";

/// What became of a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Complete,
    Incomplete,
    Unsubmitted,
    Unfinished,
    /// No room in the ring: the list was not timed.
    Dropped,
}

/// A row of the CSV.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    frame: u64,
    kind: Kind,
    fence: Option<u64>,
    us: Option<u64>,
    status: Status,
}

impl Row {
    fn csv(&self) -> String {
        let kind = match self.kind {
            Kind::Sync => "sync",
            Kind::Check => "check",
            Kind::Lists => "lists",
            Kind::Pipeline => "pipeline",
        };
        let status = match self.status {
            Status::Complete => "complete",
            Status::Incomplete => "incomplete",
            Status::Unsubmitted => "unsubmitted",
            Status::Unfinished => "unfinished",
            Status::Dropped => "dropped",
        };
        format!(
            "{},{kind},direct,{},{},{},{status}",
            self.frame,
            self.fence.map_or(String::new(), |f| f.to_string()),
            self.us.map_or(String::new(), |u| u.to_string()),
            u8::from(self.status == Status::Complete)
        )
    }
}

/// A pair's bookkeeping.
#[derive(Clone, Copy, Debug)]
struct Entry {
    kind: Kind,
    /// The frame it was recorded in, then the one it was sent in.
    frame: u64,
    recorded: std::time::Instant,
    /// Its submission's value on the host's fence, once sent.
    fence: Option<u64>,
}

/// A pair not sent this long after it was recorded is counted unsubmitted
/// (a list the title recorded and dropped): its place is needed again.
const STALE: std::time::Duration = std::time::Duration::from_secs(10);

/// Since the start: pairs complete, incomplete, unsubmitted, dropped (no
/// room in the ring) and unfinished.
static OUTCOMES: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// Where every pair of the ring stands, apart from the card (tested without
/// one): taken ([`Ledger::alloc`]), sent with a fence value
/// ([`Ledger::submitted`]), and given back with its outcome.
struct Ledger {
    slots: Vec<Option<Entry>>,
    /// The places taken, in no order.
    live: Vec<u32>,
    /// The places free (VIREON: any of them, not only the ring's next; with
    /// the next only, one pair held long, a list left open or one sent much
    /// later, stopped every new pair once the ring came round to it: 1.3
    /// million dropped in a gameplay run, and its frames read as untimed).
    free: Vec<u32>,
}

impl Ledger {
    fn new(pairs: u32) -> Ledger {
        Ledger { slots: vec![None; pairs as usize], live: Vec::new(), free: (0..pairs).rev().collect() }
    }

    /// A place for a pair of `kind`, recorded in `frame`; none if every
    /// place is taken (counted dropped).
    fn alloc(&mut self, kind: Kind, frame: u64, now: std::time::Instant) -> Option<u32> {
        let Some(pair) = self.free.pop() else {
            OUTCOMES[3].fetch_add(1, Relaxed);
            return None;
        };
        self.slots[pair as usize] = Some(Entry { kind, frame, recorded: now, fence: None });
        self.live.push(pair);
        Some(pair)
    }

    fn submitted(&mut self, pair: u32, fence: u64, frame: u64) {
        if let Some(Some(e)) = self.slots.get_mut(pair as usize) {
            // (A list sent again keeps its first submission: the stamps are
            // those of whichever run wrote last, read after both.)
            e.fence = Some(e.fence.map_or(fence, |f| f.max(fence)));
            e.frame = frame;
        }
    }

    fn give_back(&mut self, pair: u32) -> Option<Entry> {
        let e = self.slots.get_mut(pair as usize)?.take()?;
        if let Some(i) = self.live.iter().position(|&p| p == pair) {
            self.live.swap_remove(i);
        }
        self.free.push(pair);
        Some(e)
    }

    fn unsubmitted(&mut self, pair: u32) -> Option<Row> {
        let e = self.slots.get(pair as usize).copied().flatten()?;
        if e.fence.is_some() {
            // Sent: its outcome is the card's.
            return None;
        }
        self.give_back(pair);
        OUTCOMES[2].fetch_add(1, Relaxed);
        Some(Row { frame: e.frame, kind: e.kind, fence: None, us: None, status: Status::Unsubmitted })
    }

    /// The pairs whose submission completed (`completed`, the host fence's
    /// value, asked without waiting) read by `read` (begin and end stamps;
    /// zeros where the card wrote nothing), and the stale unsent ones: their
    /// rows, each with the pair's place (for its name).
    fn ready(
        &mut self,
        completed: u64,
        now: std::time::Instant,
        frequency: u64,
        read: impl Fn(u32) -> (u64, u64),
    ) -> Vec<(u32, Row)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.live.len() {
            let pair = self.live[i];
            let Some(e) = self.slots[pair as usize] else {
                self.live.swap_remove(i);
                continue;
            };
            let row = match e.fence {
                Some(fence) if completed != u64::MAX && fence <= completed => {
                    let (begin, end) = read(pair);
                    if begin != 0 && end >= begin {
                        OUTCOMES[0].fetch_add(1, Relaxed);
                        Some(Row { frame: e.frame, kind: e.kind, fence: Some(fence), us: Some(micros(begin, end, frequency)), status: Status::Complete })
                    } else {
                        OUTCOMES[1].fetch_add(1, Relaxed);
                        Some(Row { frame: e.frame, kind: e.kind, fence: Some(fence), us: None, status: Status::Incomplete })
                    }
                }
                None if now.duration_since(e.recorded) >= STALE => {
                    OUTCOMES[2].fetch_add(1, Relaxed);
                    Some(Row { frame: e.frame, kind: e.kind, fence: None, us: None, status: Status::Unsubmitted })
                }
                _ => None,
            };
            match row {
                Some(row) => {
                    self.slots[pair as usize] = None;
                    self.live.swap_remove(i);
                    self.free.push(pair);
                    out.push((pair, row));
                }
                None => i += 1,
            }
        }
        out
    }

    /// Every pair still out, as unfinished; the ring emptied.
    fn finish(&mut self) -> Vec<Row> {
        let live = std::mem::take(&mut self.live);
        self.free.extend(live.iter().copied());
        live.into_iter()
            .filter_map(|pair| self.slots[pair as usize].take())
            .map(|e| {
                OUTCOMES[4].fetch_add(1, Relaxed);
                Row { frame: e.frame, kind: e.kind, fence: e.fence, us: None, status: Status::Unfinished }
            })
            .collect()
    }
}

/// The pairs recorded long enough ago are read and added to the totals the
/// frame-rate line prints ([`line`]). Called once a frame.
pub(crate) fn collect() {
    if !on() {
        return;
    }
    // Asked without waiting: what the card has completed.
    let completed = crate::host::host().map_or(0, crate::host::Host::fence_completed);
    let mut rows = Vec::new();
    let mut meter = METER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(Some(m)) = meter.as_mut() else {
        return;
    };
    let mapped = m.mapped;
    let ready = m.ledger.ready(completed, std::time::Instant::now(), m.frequency, |pair| {
        // SAFETY: the pair's sixteen bytes of the mapped read-back buffer;
        // its submission completed, or it was never sent.
        unsafe {
            let p = (mapped as *const u64).add(pair as usize * 2);
            (p.read_volatile(), p.add(1).read_volatile())
        }
    });
    for (pair, row) in ready {
        let name = m.names.remove(&pair);
        rows.push(row);
        let Some(us) = row.us else { continue };
        match row.kind {
            Kind::Sync => {
                TOTALS[0].fetch_add(us, Relaxed);
                TOTALS[1].fetch_add(1, Relaxed);
            }
            Kind::Check => {
                TOTALS[2].fetch_add(us, Relaxed);
                TOTALS[3].fetch_add(1, Relaxed);
            }
            Kind::Lists => {
                TOTALS[4].fetch_add(us, Relaxed);
                TOTALS[5].fetch_add(1, Relaxed);
                if let Some(name) = name {
                    let e = m.by_name.entry(name).or_insert((0, 0));
                    e.0 += 1;
                    e.1 += us;
                }
            }
            Kind::Pipeline => {
                if let Some(name) = name {
                    let e = m.by_pipeline.entry(name).or_insert((0, 0));
                    e.0 += 1;
                    e.1 += us;
                }
            }
        }
    }
    m.frames += 1;
    if m.frames >= 256 {
        let frames = m.frames as f64;
        let mut table: Vec<(String, (u64, u64))> = m.by_name.drain().collect();
        table.sort_by_key(|&(_, (_, us))| std::cmp::Reverse(us));
        let all: u64 = table.iter().map(|&(_, (_, us))| us).sum();
        tracing::info!(
            "card time of the title's lists by what they bind, per frame over {} frames: {:.1} ms in {:.0} lists of {} kinds; the largest follow",
            m.frames,
            all as f64 / 1e3 / frames,
            table.iter().map(|&(_, (n, _))| n).sum::<u64>() as f64 / frames,
            table.len()
        );
        for (name, (n, us)) in table.into_iter().take(24) {
            tracing::info!("  card {:6.2} ms a frame in {:5.1} lists: {name}", us as f64 / 1e3 / frames, n as f64 / frames);
        }
        if !m.by_pipeline.is_empty() {
            let mut table: Vec<(String, (u64, u64))> = m.by_pipeline.drain().collect();
            table.sort_by_key(|&(_, (_, us))| std::cmp::Reverse(us));
            let all: u64 = table.iter().map(|&(_, (_, us))| us).sum();
            tracing::info!(
                "card time by pipeline (from where it is bound to where the next is), per frame over {} frames: {:.1} ms in {:.0} bindings of {} pipelines; the largest follow",
                m.frames,
                all as f64 / 1e3 / frames,
                table.iter().map(|&(_, (n, _))| n).sum::<u64>() as f64 / frames,
                table.len()
            );
            for (name, (n, us)) in table.into_iter().take(48) {
                tracing::info!(
                    "  pipeline {:6.2} ms a frame in {:6.1} bindings ({:7.1} us each): {name}",
                    us as f64 / 1e3 / frames,
                    n as f64 / frames,
                    us as f64 / n.max(1) as f64
                );
            }
        }
        m.frames = 0;
    }
    // (The CSV is written with the meter's lock let go.)
    drop(meter);
    write_rows(&rows);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_named_by_the_pipelines_it_binds() {
        let mut names = std::collections::BTreeSet::new();
        assert_eq!(name_of(&names), "no pipeline (copies, clears, barriers)");
        names.insert("compute CS_Blur".to_string());
        assert_eq!(name_of(&names), "1 pipeline: compute CS_Blur");
        names.insert("mesh VS_A, pixel PS_B".to_string());
        names.insert("a".repeat(100));
        assert_eq!(name_of(&names), format!("3 pipelines: {} / compute CS_Blur", "a".repeat(60)));
    }

    fn at(ms: u64) -> std::time::Instant {
        static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        *T0.get_or_init(std::time::Instant::now) + std::time::Duration::from_millis(ms)
    }

    /// A pair is read when its own submission completed, whenever that is,
    /// not after a fixed time; it goes to the frame it was sent in, with its
    /// fence. A late card (a 3 s world-entry frame) leaves it pending, not
    /// "incomplete".
    #[test]
    fn a_pair_is_read_when_its_submission_completed() {
        let mut l = Ledger::new(8);
        let a = l.alloc(Kind::Lists, 10, at(0)).unwrap();
        let b = l.alloc(Kind::Sync, 10, at(0)).unwrap();
        l.submitted(a, 5, 11);
        l.submitted(b, 6, 11);
        let stamps = |p: u32| if p == a { (1_000, 3_000) } else { (4_000, 5_000) };
        // Fence 4 completed: neither is read, however long ago they were recorded.
        assert!(l.ready(4, at(3_000), 1_000_000, stamps).is_empty());
        let rows = l.ready(5, at(3_000), 1_000_000, stamps);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, Row { frame: 11, kind: Kind::Lists, fence: Some(5), us: Some(2_000), status: Status::Complete });
        let rows = l.ready(6, at(3_000), 1_000_000, stamps);
        assert_eq!(rows[0].1.status, Status::Complete);
        assert!(l.live.is_empty());
    }

    /// Sent and completed without both stamps: incomplete, never a time. A
    /// list reset unsent, or left unsent past `STALE`: unsubmitted. What is
    /// out at the end: unfinished. The CSV says which.
    #[test]
    fn incomplete_unsubmitted_and_unfinished_are_told_apart() {
        let mut l = Ledger::new(8);
        let sent = l.alloc(Kind::Lists, 1, at(0)).unwrap();
        let reset = l.alloc(Kind::Lists, 1, at(0)).unwrap();
        let forgotten = l.alloc(Kind::Check, 1, at(0)).unwrap();
        let late = l.alloc(Kind::Lists, 2, at(0)).unwrap();
        l.submitted(sent, 3, 1);
        l.submitted(late, 9, 2);
        let row = l.unsubmitted(reset).unwrap();
        assert_eq!(row.status, Status::Unsubmitted);
        assert_eq!(row.csv(), "1,lists,direct,,,0,unsubmitted");
        // A sent pair is not made unsubmitted by a reset.
        assert!(l.unsubmitted(sent).is_none());
        let rows = l.ready(3, at(STALE.as_millis() as u64 + 1), 1_000, |_| (0, 0));
        let mut statuses: Vec<(u32, Status)> = rows.iter().map(|(p, r)| (*p, r.status)).collect();
        statuses.sort_by_key(|s| s.0);
        assert_eq!(statuses, vec![(sent, Status::Incomplete), (forgotten, Status::Unsubmitted)]);
        let left = l.finish();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].status, Status::Unfinished);
        assert_eq!(left[0].csv(), "2,lists,direct,9,,0,unfinished");
    }

    /// The ring never comes round to a pair not read yet: no room is a
    /// dropped pair, and a place given back is taken again.
    #[test]
    fn a_full_ring_drops_instead_of_overwriting() {
        let mut l = Ledger::new(2);
        let a = l.alloc(Kind::Lists, 0, at(0)).unwrap();
        let _b = l.alloc(Kind::Lists, 0, at(0)).unwrap();
        assert!(l.alloc(Kind::Lists, 0, at(0)).is_none());
        l.submitted(a, 1, 0);
        assert_eq!(l.ready(1, at(0), 1_000, |_| (1, 2)).len(), 1);
        assert_eq!(l.alloc(Kind::Lists, 0, at(0)), Some(a));
        // A device lost reads every fence as u64::MAX: nothing is read as done.
        l.submitted(a, 2, 0);
        assert!(l.ready(u64::MAX, at(0), 1_000, |_| (1, 2)).is_empty());
    }

    /// One pair held long (a list left open, or sent much later) does not stop the others:
    /// any free place is taken, wherever the ring is.
    #[test]
    fn one_pair_held_long_does_not_stop_the_others() {
        let mut l = Ledger::new(4);
        let held = l.alloc(Kind::Lists, 0, at(0)).unwrap();
        for round in 0..100u64 {
            let p = l.alloc(Kind::Lists, round, at(0)).expect("a free place");
            assert_ne!(p, held);
            l.submitted(p, round + 1, round);
            assert_eq!(l.ready(round + 1, at(0), 1_000, |_| (1, 2)).len(), 1, "round {round}");
        }
        assert!(l.slots[held as usize].is_some(), "the held pair is still out");
    }

    #[test]
    fn a_pairs_length_is_in_microseconds_of_the_queues_clock() {
        assert_eq!(micros(1_000, 11_000, 10_000_000), 1_000);
        assert_eq!(micros(0, 25_000_000, 25_000_000), 1_000_000);
        // Not written, or the wrong way round: nothing.
        assert_eq!(micros(5, 5, 1_000), 0);
        assert_eq!(micros(9, 5, 1_000), 0);
        assert_eq!(micros(1, 2, 0), 0);
        // A stale second stamp from the ring's last round cannot add hours.
        assert_eq!(micros(1, u64::MAX, 1), 10_000_000);
    }
}
