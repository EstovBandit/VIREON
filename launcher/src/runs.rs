//! Numbers of a run, read from its play log, and the history of runs.
//!
//! The runtime logs two lines the launcher reads, both at info level so a plain release
//! build has them (`crates/victory-gpu/src/host.rs`):
//!
//! - every second, `frame times: N frames, median X ms, p95 Y, p99 Z, longest W; A over 50
//!   ms, B over 100 ms` (`frame_times_line`): the intervals between presents;
//! - every few seconds, `F fps, M ms/frame (P preparing: ...; G on the GPU; ...)`: how much
//!   of a frame the submitting thread spent preparing and how much the card worked, which
//!   says what bounds the frame.
//!
//! Presented frames include generated ones when frame generation is on; the history says so
//! beside each run, and a fair comparison is between runs with the same frame generation.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    /// Seconds covered by the lines used.
    pub seconds: f64,
    pub frames: u64,
    pub avg_fps: f64,
    /// Median frame time, frame-weighted over the per-second medians (ms).
    pub median_ms: f64,
    /// Mean of the per-second 99th percentiles (ms).
    pub p99_ms: f64,
    /// The single longest frame (ms).
    pub longest_ms: f64,
    pub over_50: u64,
    pub over_100: u64,
    /// Averages of the frame-account line, when present (ms).
    pub preparing_ms: Option<f64>,
    pub gpu_ms: Option<f64>,
    pub frame_ms: Option<f64>,
    /// From the per-frame CSV: the 95th percentile (ms).
    pub p95_ms: f64,
    /// The route the numbers are of, seconds from the CSV's first present, and whether it
    /// was set by hand (else found: the gameplay stretch).
    pub route_start_s: f64,
    pub route_end_s: f64,
    pub route_explicit: bool,
    /// Frames inside the route with fewer than [`GAMEPLAY_DRAWS`] draws: kept, so a hitch
    /// that drew little still counts.
    pub low_draw_frames: u64,
    /// The route's first seconds (cold shader cache, streaming in), counted apart.
    pub entry_frames: u64,
    pub entry_over_50: u64,
    pub entry_over_100: u64,
    pub entry_longest_ms: f64,
    /// The CSV ended on a whole line (a run that crashed or was killed may not).
    pub complete: bool,
    /// From the per-frame CSV (VIREON): the share of the warm route's frames within
    /// 16.67 ms (60 fps), in percent.
    pub within_60_pct: f64,
    /// The frames' title-memory work on the critical path (`mem_crit_ms`, the seventh
    /// column: memory phases of the submitting thread while the card had nothing queued), at
    /// p50 and p95 over the warm route (ms); `None` where the CSV has no such column.
    pub mem_crit_p50_ms: Option<f64>,
    pub mem_crit_p95_ms: Option<f64>,
    /// (VIREON) Of the warm route's frames over 50 ms, and of all its frames: the share (%)
    /// with a pipeline made, a BLAS built and a tile mapping made, where the CSV says
    /// (columns eight to ten).
    pub spike_with: Option<[f64; 3]>,
    pub all_with: Option<[f64; 3]>,
    /// From the GPU timing CSV, over the route's frames: the median card time of a frame
    /// (ms), the frames that had any, and the timed lists the card never finished writing.
    pub gpu_p50_ms: Option<f64>,
    pub gpu_frames: u64,
    pub gpu_incomplete: u64,
    /// Route frames left out of the card's median because a timed list of theirs was
    /// incomplete, unfinished or dropped (a frame with one timed list and one missing is no
    /// complete GPU frame), and timed lists the title reset unsent.
    pub gpu_frames_incomplete: u64,
    pub gpu_unsubmitted: u64,
    /// The route as wall time (seconds since 1970), from the CSV's `unix_ms`: the log's
    /// lines (the CPU's numbers) are taken over it. `None`: an older CSV, and the CPU's
    /// numbers are of the whole log ([`Stats::cpu_in_route`] false).
    pub route_unix: Option<(f64, f64)>,
    pub cpu_in_route: bool,
}

impl Stats {
    pub fn hitches_per_min(&self) -> f64 {
        if self.seconds <= 0.0 { 0.0 } else { self.over_50 as f64 * 60.0 / self.seconds }
    }

    /// What bounds the frame, from the frame-account line: "CPU" is the submitting thread
    /// preparing (memory bridge and command translation), "GPU" the card's own work.
    pub fn bound(&self) -> &'static str {
        match (self.preparing_ms, self.gpu_ms, self.frame_ms) {
            (Some(p), Some(g), Some(f)) if f > 0.0 => {
                if p / f >= 0.7 && p >= g {
                    "CPU"
                } else if g / f >= 0.8 {
                    "GPU"
                } else {
                    "mixed"
                }
            }
            _ => "unknown",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    /// Seconds since 1970 when it started.
    pub started: u64,
    pub label: String,
    pub preset: String,
    pub summary: String,
    pub switches: Vec<String>,
    pub framegen: bool,
    pub log: String,
    pub stats: Option<Stats>,
    pub note: String,
    /// The per-frame CSV the runtime wrote (`VICTORY_BENCH_CSV`), if any.
    #[serde(default)]
    pub csv: String,
    /// The log says the GPU device was lost (a GPU crash), with what Windows called it.
    #[serde(default)]
    pub crash: String,
    /// The route set by hand, seconds from the CSV's first present (`None`: found).
    #[serde(default)]
    pub route: Option<(f64, f64)>,
    /// The GPU timing CSV the runtime wrote (`VICTORY_GPU_CSV`), if any.
    #[serde(default)]
    pub gpu_csv: String,
}

/// What a play log says of a lost GPU device: `None` if it says nothing of one.
pub fn crash_of(log: &str) -> Option<String> {
    let line = log.lines().find(|l| l.contains("device was lost") || l.contains("device removed:") || l.contains("host GPU device removed"))?;
    let code = ["0x887A0005", "0x887A0006", "0x887A0007", "0x887A0020"].into_iter().find(|c| line.to_ascii_uppercase().contains(&c.to_ascii_uppercase()[2..]));
    Some(match code {
        Some("0x887A0006") => "GPU hang (device hung, 0x887A0006)".into(),
        Some("0x887A0005") => "GPU crash (device removed, 0x887A0005)".into(),
        Some("0x887A0007") => "GPU reset (0x887A0007)".into(),
        Some("0x887A0020") => "GPU driver error (0x887A0020)".into(),
        _ => "GPU device lost".into(),
    })
}

/// Seconds since 1970 of a leading `YYYY-MM-DDTHH:MM:SS(.fff)Z` stamp.
fn stamp_seconds(line: &str) -> Option<f64> {
    let b = line.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| line.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, s) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    let mut frac = 0.0;
    if b.get(19) == Some(&b'.') {
        let end = b[20..].iter().position(|c| !c.is_ascii_digit()).map_or(b.len(), |p| 20 + p);
        frac = format!("0.{}", &line[20..end]).parse().unwrap_or(0.0);
    }
    // Days from civil (Howard Hinnant).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + h * 3600 + mi * 60 + s) as f64 + frac)
}

/// The number right after `key` in `s` (digits and one dot).
fn number_after(s: &str, key: &str) -> Option<f64> {
    let at = s.find(key)? + key.len();
    let rest = s[at..].trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The number right before `key` in `s`.
fn number_before(s: &str, key: &str) -> Option<f64> {
    let at = s.find(key)?;
    let head = s[..at].trim_end();
    let start = head.rfind(|c: char| !(c.is_ascii_digit() || c == '.')).map_or(0, |p| p + 1);
    head[start..].parse().ok()
}

struct Second {
    at: Option<f64>,
    frames: u64,
    median: f64,
    p99: f64,
    longest: f64,
    over_50: u64,
    over_100: u64,
}

fn frame_times(line: &str) -> Option<Second> {
    let at = line.find("frame times: ")?;
    let body = &line[at + "frame times: ".len()..];
    // The diagnostics build's other "frame times:" line lists every frame; it has no "p99".
    if !body.contains(" p99 ") {
        return None;
    }
    Some(Second {
        at: stamp_seconds(line),
        frames: number_before(body, " frames")? as u64,
        median: number_after(body, "median ")?,
        p99: number_after(body, "p99 ")?,
        longest: number_after(body, "longest ")?,
        over_50: number_before(body, " over 50 ms").unwrap_or(0.0) as u64,
        over_100: number_before(body, " over 100 ms").unwrap_or(0.0) as u64,
    })
}

/// `(at, ms/frame, preparing, gpu)` of a frame-account line.
type Account = (Option<f64>, f64, f64, f64);

fn account(line: &str) -> Option<Account> {
    if !line.contains(" ms/frame (") {
        return None;
    }
    let ms = number_before(line, " ms/frame")?;
    let preparing = number_before(line, " preparing:")?;
    let gpu = number_before(line, " on the GPU")?;
    Some((stamp_seconds(line), ms, preparing, gpu))
}

/// Whether a log line stamped `at` (seconds since 1970) lies in `window`: a per-second line
/// covers the second before its stamp, and counts if that second's middle is inside. Without
/// a window, every line; without a stamp, none of a window.
fn in_window(at: Option<f64>, window: Option<(f64, f64)>) -> bool {
    match (window, at) {
        (None, _) => true,
        (Some((a, b)), Some(t)) => (a..=b).contains(&(t - 0.5)),
        (Some(_), None) => false,
    }
}

/// Means of the log's frame-account lines stamped inside `window` (the route as wall time;
/// `None`: every line): ms a frame, preparing, on the GPU.
fn account_means_in(log: &str, window: Option<(f64, f64)>) -> (Option<f64>, Option<f64>, Option<f64>) {
    let all: Vec<Account> = log.lines().filter_map(account).filter(|a| in_window(a.0, window)).collect();
    if all.is_empty() {
        return (None, None, None);
    }
    let n = all.len() as f64;
    let mean = |f: fn(&Account) -> f64| Some(all.iter().map(f).sum::<f64>() / n);
    (mean(|a| a.1), mean(|a| a.2), mean(|a| a.3))
}

/// The numbers of a play log, leaving out its first `skip` seconds of frame lines.
pub fn analyse(log: &str, skip: f64) -> Option<Stats> {
    let mut seconds: Vec<Second> = Vec::new();
    let mut accounts = Vec::new();
    for line in log.lines() {
        if let Some(s) = frame_times(line) {
            seconds.push(s);
        } else if let Some(a) = account(line) {
            accounts.push(a);
        }
    }
    let first = seconds.first()?;
    let start = first.at;
    // Without stamps each line is a second.
    let kept: Vec<&Second> = seconds
        .iter()
        .enumerate()
        .filter(|(i, s)| match (start, s.at) {
            (Some(t0), Some(t)) => t - t0 >= skip,
            _ => *i as f64 >= skip,
        })
        .map(|(_, s)| s)
        .collect();
    if kept.is_empty() {
        return None;
    }
    let frames: u64 = kept.iter().map(|s| s.frames).sum();
    // Each line covers the time since the one before; the first kept one about a second.
    let span = match (kept.first().and_then(|s| s.at), kept.last().and_then(|s| s.at)) {
        (Some(a), Some(b)) if b > a => b - a + 1.0,
        _ => kept.len() as f64,
    };
    let mut medians: Vec<(f64, u64)> = kept.iter().map(|s| (s.median, s.frames)).collect();
    medians.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = frames / 2;
    let mut acc = 0;
    let mut median_ms = medians.last().map_or(0.0, |m| m.0);
    for (m, n) in &medians {
        acc += n;
        if acc > half {
            median_ms = *m;
            break;
        }
    }
    let t_from = kept.first().and_then(|s| s.at);
    let used: Vec<_> = accounts.iter().filter(|(at, ..)| matches!((t_from, at), (Some(a), Some(b)) if b >= &a) || t_from.is_none()).collect();
    let mean = |f: &dyn Fn(&Account) -> f64| {
        if used.is_empty() { None } else { Some(used.iter().map(|a| f(a)).sum::<f64>() / used.len() as f64) }
    };
    Some(Stats {
        seconds: span,
        frames,
        avg_fps: frames as f64 / span,
        median_ms,
        p99_ms: kept.iter().map(|s| s.p99).sum::<f64>() / kept.len() as f64,
        longest_ms: kept.iter().map(|s| s.longest).fold(0.0, f64::max),
        over_50: kept.iter().map(|s| s.over_50).sum(),
        over_100: kept.iter().map(|s| s.over_100).sum(),
        frame_ms: mean(&|a| a.1),
        preparing_ms: mean(&|a| a.2),
        gpu_ms: mean(&|a| a.3),
        // From the log's per-second lines: no route, no per-frame CSV.
        complete: true,
        ..Stats::default()
    })
}

/// Frames with fewer draws than this are menus and loading screens, not gameplay (the
/// 2026-12-01 menu ran over 500 fps with four draws a frame).
pub const GAMEPLAY_DRAWS: u64 = 500;

/// One row of the per-frame CSV: present number, ms since the first, frame time, draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Present {
    pub frame: u64,
    pub elapsed_ms: f64,
    pub frame_ms: f64,
    pub draws: u64,
    /// The title's presents so far when this one was shown (the fifth column; the host's
    /// own count where an older runtime wrote four).
    pub title_frame: u64,
    /// The wall clock at this present, ms since 1970 (the sixth column), if written.
    pub unix_ms: Option<f64>,
    /// The frame's title-memory work on the critical path (ms; the seventh column), if
    /// written.
    pub mem_crit_ms: Option<f64>,
    /// Pipelines made, BLAS builds and tile mappings in the frame (columns eight to ten),
    /// if written.
    pub events: Option<[u64; 3]>,
}

/// The rows of a per-frame CSV (`frame,elapsed_ms,frame_ms,draws[,title_frame[,unix_ms[,mem_crit_ms]]]`),
/// and whether it ended on a whole line.
pub fn presents(csv: &str) -> (Vec<Present>, bool) {
    let mut rows = Vec::new();
    for line in csv.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        if !(4..=10).contains(&f.len()) {
            continue;
        }
        if let (Ok(frame), Ok(elapsed_ms), Ok(frame_ms), Ok(draws)) =
            (f[0].parse(), f[1].parse(), f[2].parse(), f[3].trim().parse())
        {
            let title_frame = f.get(4).and_then(|t| t.trim().parse().ok()).unwrap_or(frame);
            let unix_ms = f.get(5).and_then(|t| t.trim().parse().ok());
            let mem_crit_ms = f.get(6).and_then(|t| t.trim().parse().ok());
            let event = |i: usize| f.get(i).and_then(|t| t.trim().parse::<u64>().ok());
            let events = match (event(7), event(8), event(9)) {
                (Some(a), Some(b), Some(c)) => Some([a, b, c]),
                _ => None,
            };
            rows.push(Present { frame, elapsed_ms, frame_ms, draws, title_frame, unix_ms, mem_crit_ms, events });
        }
    }
    (rows, csv.ends_with('\n'))
}

/// The gameplay stretch of a run (ms from the first present): from the first present that
/// begins two seconds of which nine in ten frames have [`GAMEPLAY_DRAWS`] draws or more, to
/// the last present with that many. Menus and loading screens before and after are out;
/// everything between is in, whatever it drew.
pub fn auto_route(rows: &[Present]) -> Option<(f64, f64)> {
    let end = rows.iter().rev().find(|r| r.draws >= GAMEPLAY_DRAWS)?.elapsed_ms;
    let mut j = 0;
    let mut heavy = 0usize;
    for i in 0..rows.len() {
        while j < rows.len() && rows[j].elapsed_ms < rows[i].elapsed_ms + 2000.0 {
            heavy += usize::from(rows[j].draws >= GAMEPLAY_DRAWS);
            j += 1;
        }
        let n = j - i;
        if n >= 10 && heavy * 10 >= n * 9 && rows[i].draws >= GAMEPLAY_DRAWS {
            return (rows[i].elapsed_ms < end).then_some((rows[i].elapsed_ms, end));
        }
        heavy -= usize::from(rows[i].draws >= GAMEPLAY_DRAWS);
    }
    None
}

/// The GPU timing CSV (`VICTORY_GPU_CSV`) by frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuFrames {
    /// Card time (ms) of each frame all of whose timed lists completed, by the title frame
    /// they are presented as.
    pub complete: std::collections::BTreeMap<u64, f64>,
    /// Frames with a timed list incomplete, unfinished or dropped: no complete GPU frame,
    /// whatever their other lists say.
    pub incomplete_frames: std::collections::BTreeSet<u64>,
    /// Rows by what became of them: incomplete (and unfinished, and dropped), unsubmitted.
    pub incomplete_rows: u64,
    pub unsubmitted_rows: u64,
}

/// Reads a GPU timing CSV by its header: `frame,kind,queue,fence,gpu_us,complete,status`
/// (VIREON's) or the older `frame,kind,queue,gpu_us,complete`. Pipeline rows are inside a
/// list's and not counted again. A list the title reset unsent ran nothing: counted, its
/// frame not made incomplete by it.
pub fn gpu_per_frame(csv: &str) -> GpuFrames {
    let mut out = GpuFrames::default();
    let mut lines = csv.lines();
    let Some(header) = lines.next() else { return out };
    let cols: Vec<&str> = header.split(',').map(str::trim).collect();
    let col = |name: &str| cols.iter().position(|c| *c == name);
    let (Some(frame_at), Some(kind_at), Some(us_at), Some(complete_at)) = (col("frame"), col("kind"), col("gpu_us"), col("complete")) else {
        return out;
    };
    let status_at = col("status");
    let mut sums: std::collections::BTreeMap<u64, f64> = std::collections::BTreeMap::new();
    for line in lines {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() != cols.len() || f[kind_at] == "pipeline" {
            continue;
        }
        let Ok(frame) = f[frame_at].parse::<u64>() else { continue };
        // (The CSV's frame is the one prepared; it is presented as the next title frame.)
        let shown = frame + 1;
        let status = status_at.map_or(if f[complete_at] == "1" { "complete" } else { "incomplete" }, |i| f[i]);
        match (status, f[complete_at], f[us_at].parse::<f64>()) {
            ("complete", "1", Ok(us)) => *sums.entry(shown).or_insert(0.0) += us / 1000.0,
            ("unsubmitted", ..) => out.unsubmitted_rows += 1,
            _ => {
                out.incomplete_rows += 1;
                out.incomplete_frames.insert(shown);
            }
        }
    }
    out.complete = sums.into_iter().filter(|(frame, _)| !out.incomplete_frames.contains(frame)).collect();
    out
}

/// The numbers of a per-frame CSV over its route (`route`, or [`auto_route`]): exact
/// percentiles of real presents, every frame of the route counted whatever it drew; the
/// route's first `entry` seconds (cold caches) counted apart. The frame-account line's
/// preparing and card times come from `log`, the card time per frame from `gpu`.
pub fn analyse_csv(csv: &str, entry: f64, log: Option<&str>, route: Option<(f64, f64)>, gpu: Option<&str>) -> Option<Stats> {
    let (rows, complete) = presents(csv);
    let explicit = route.is_some();
    let (start, end) = match route {
        Some((a, b)) => (a * 1000.0, b * 1000.0),
        None => auto_route(&rows)?,
    };
    let in_route: Vec<&Present> = rows.iter().filter(|r| r.elapsed_ms >= start && r.elapsed_ms <= end).collect();
    let warm_from = start + entry * 1000.0;
    let (entry_rows, warm): (Vec<&Present>, Vec<&Present>) = in_route.iter().partition(|r| r.elapsed_ms < warm_from);
    if warm.len() < 2 {
        return None;
    }
    let mut ms: Vec<f64> = warm.iter().map(|r| r.frame_ms).collect();
    let seconds: f64 = ms.iter().sum::<f64>() / 1000.0;
    if seconds <= 0.0 {
        return None;
    }
    let frames = ms.len() as u64;
    let over = |v: &[f64], t: f64| v.iter().filter(|&&x| x > t).count() as u64;
    let (over_50, over_100) = (over(&ms, 50.0), over(&ms, 100.0));
    let longest = ms.iter().copied().fold(0.0, f64::max);
    let within_60_pct = 100.0 * ms.iter().filter(|&&x| x <= 1000.0 / 60.0).count() as f64 / ms.len() as f64;
    let mut mem: Vec<f64> = warm.iter().filter_map(|r| r.mem_crit_ms).collect();
    mem.sort_by(f64::total_cmp);
    let mem_at = |q: f64| (mem.len() == warm.len() && !mem.is_empty()).then(|| mem[((mem.len() - 1) as f64 * q).round() as usize]);
    let share_with = |rows: &[&&Present]| -> Option<[f64; 3]> {
        let ev: Vec<[u64; 3]> = rows.iter().filter_map(|r| r.events).collect();
        (!ev.is_empty() && ev.len() == rows.len())
            .then(|| std::array::from_fn(|i| 100.0 * ev.iter().filter(|e| e[i] != 0).count() as f64 / ev.len() as f64))
    };
    let spikes: Vec<&&Present> = warm.iter().filter(|r| r.frame_ms > 50.0).collect();
    let all: Vec<&&Present> = warm.iter().collect();
    let (spike_with, all_with) = (if spikes.is_empty() { None } else { share_with(&spikes) }, share_with(&all));
    ms.sort_by(f64::total_cmp);
    let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    let entry_ms: Vec<f64> = entry_rows.iter().map(|r| r.frame_ms).collect();
    // The CPU's numbers over the warm route only, as wall time.
    let route_unix = match (warm.first().and_then(|r| r.unix_ms), warm.last().and_then(|r| r.unix_ms)) {
        (Some(a), Some(b)) if b > a => Some((a / 1000.0, b / 1000.0)),
        _ => None,
    };
    let account = log.map(|log| account_means_in(log, route_unix));
    let (gpu_p50_ms, gpu_frames, gpu_incomplete, gpu_frames_incomplete, gpu_unsubmitted) = match gpu.map(gpu_per_frame) {
        Some(g) => {
            let mut times: Vec<f64> = warm.iter().filter_map(|r| g.complete.get(&r.title_frame).copied()).collect();
            times.sort_by(f64::total_cmp);
            let p50 = (!times.is_empty()).then(|| times[(times.len() - 1) / 2]);
            let left_out = warm.iter().filter(|r| g.incomplete_frames.contains(&r.title_frame)).count() as u64;
            (p50, times.len() as u64, g.incomplete_rows, left_out, g.unsubmitted_rows)
        }
        None => (None, 0, 0, 0, 0),
    };
    Some(Stats {
        seconds,
        frames,
        avg_fps: frames as f64 / seconds,
        median_ms: at(0.5),
        p95_ms: at(0.95),
        p99_ms: at(0.99),
        longest_ms: longest,
        over_50,
        over_100,
        preparing_ms: account.and_then(|a| a.1),
        gpu_ms: account.and_then(|a| a.2),
        frame_ms: account.and_then(|a| a.0),
        route_start_s: start / 1000.0,
        route_end_s: end / 1000.0,
        route_explicit: explicit,
        low_draw_frames: warm.iter().filter(|r| r.draws < GAMEPLAY_DRAWS).count() as u64,
        entry_frames: entry_ms.len() as u64,
        entry_over_50: over(&entry_ms, 50.0),
        entry_over_100: over(&entry_ms, 100.0),
        entry_longest_ms: entry_ms.iter().copied().fold(0.0, f64::max),
        complete,
        gpu_p50_ms,
        gpu_frames,
        gpu_incomplete,
        gpu_frames_incomplete,
        gpu_unsubmitted,
        cpu_in_route: route_unix.is_some(),
        route_unix,
        within_60_pct,
        mem_crit_p50_ms: mem_at(0.5),
        mem_crit_p95_ms: mem_at(0.95),
        spike_with,
        all_with,
    })
}

/// What a play log says beside the frame times, for a trial's summary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogCounters {
    /// Means of the "refreshes per frame, taken apart" lines (ms or counts per frame):
    /// clean checks ms, ranges checked, clean ranges, updates ms (threads' sum), updates,
    /// texture refreshes ms (threads' sum), texture refreshes, wait for the parallel passes ms.
    pub refresh: Option<[f64; 8]>,
    /// The highest "the card's own N MB in use" of the "memory now" lines.
    pub vram_peak_mb: Option<f64>,
    /// Mean draws or dispatches dropped per frame (no host pipeline yet, or left out).
    pub dropped_per_frame: Option<f64>,
    pub crash: Option<String>,
    /// The last "effective rendering setup" the runtime said (VIREON): console, picture
    /// sizes, upscaler, cap, frame generation, ray tracing and stand-ins. Of the whole log.
    pub setup: Option<String>,
}

/// The numbers of `text` in order (digits, one dot).
fn numbers(text: &str) -> Vec<f64> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .filter(|w| !w.is_empty() && *w != ".")
        .filter_map(|w| w.parse().ok())
        .collect()
}

/// What the log says beside the frame times, of the lines stamped inside `window` (the route as wall time, see
/// [`Stats::route_unix`]); the crash and the VRAM peak are of the whole log.
pub fn log_counters_in(log: &str, window: Option<(f64, f64)>) -> LogCounters {
    let mut sums = [0.0; 8];
    let mut lines = 0.0;
    let mut vram: Option<f64> = None;
    let (mut dropped, mut frames_lines) = (0.0, 0.0);
    let mut setup = None;
    for line in log.lines() {
        if let Some(at) = line.find("effective rendering setup: ") {
            // (The upscale's sizes are of the last two seconds: a menu's or a loading
            // screen's line may come before gameplay's; the last one is kept.)
            setup = Some(line[at + "effective rendering setup: ".len()..].trim().to_owned());
        }
        let inside = in_window(stamp_seconds(line), window);
        if !inside && !line.contains("memory now:") {
            continue;
        }
        if let Some(at) = line.find("refreshes per frame, taken apart") {
            // After the switch's value: the eight numbers in the order printed.
            let tail = &line[at..];
            let tail = tail.find("):").map_or(tail, |i| &tail[i + 2..]);
            let n = numbers(tail);
            if n.len() >= 8 {
                for (s, v) in sums.iter_mut().zip(n) {
                    *s += v;
                }
                lines += 1.0;
            }
        } else if line.contains("memory now:") {
            if let Some(mb) = number_before(line, " MB in use of a budget") {
                vram = Some(vram.map_or(mb, |v: f64| v.max(mb)));
            }
        } else if line.contains(" ms/frame (")
            && let Some(d) = number_after(line, "dropped ")
        {
            dropped += d;
            frames_lines += 1.0;
        }
    }
    LogCounters {
        refresh: (lines > 0.0).then(|| sums.map(|s| s / lines)),
        vram_peak_mb: vram,
        dropped_per_frame: (frames_lines > 0.0).then(|| dropped / frames_lines),
        crash: crash_of(log),
        setup,
    }
}

/// `(b - a) / a` as a signed percentage, with whether the change is for the better.
pub fn change(a: f64, b: f64, higher_is_better: bool) -> Option<(f64, bool)> {
    if a.abs() < 1e-9 {
        return None;
    }
    let pct = (b - a) / a * 100.0;
    Some((pct, if higher_is_better { pct >= 0.0 } else { pct <= 0.0 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\
2026-11-30T10:00:00.100000Z  INFO victory_gpu::frame_times: frame times: 20 frames, median 50.0 ms, p95 60.0, p99 90.0, longest 400.0; 3 over 50 ms, 1 over 100 ms
2026-11-30T10:00:01.100000Z  INFO victory_gpu::frame_times: frame times: 30 frames, median 33.3 ms, p95 36.0, p99 40.0, longest 41.0; 0 over 50 ms, 0 over 100 ms
2026-11-30T10:00:02.100000Z  INFO victory_gpu::host: 31.0 fps, 32.0 ms/frame (24.0 preparing: copies 3.1 ms 40.0 MB, textures 1.0 ms 2.0 MB; 20.0 on the GPU; 2.0 copying back 30.0 MB), 4000 draws/frame
2026-11-30T10:00:02.100000Z  INFO victory_gpu::frame_times: frame times: 32 frames, median 31.0 ms, p95 34.0, p99 38.0, longest 52.0; 1 over 50 ms, 0 over 100 ms
2026-11-30T10:00:03.100000Z  INFO victory_gpu::framelog: frame times: 32 frames in 1.0 s (0 not kept): shortest 20.0 ms, median 31.0, longest 52.0; each (0.1 ms): 310 320
";

    #[test]
    fn reads_the_runtime_lines_and_skips_the_start() {
        let all = analyse(LOG, 0.0).unwrap();
        assert_eq!(all.frames, 82);
        assert_eq!(all.over_50, 4);
        assert_eq!(all.longest_ms, 400.0);
        let warm = analyse(LOG, 1.0).unwrap();
        assert_eq!(warm.frames, 62);
        assert!((warm.seconds - 2.0).abs() < 1e-6);
        assert!((warm.avg_fps - 31.0).abs() < 1e-6);
        assert_eq!(warm.median_ms, 31.0);
        assert_eq!(warm.longest_ms, 52.0);
        assert_eq!(warm.preparing_ms, Some(24.0));
        assert_eq!(warm.gpu_ms, Some(20.0));
        assert_eq!(warm.bound(), "CPU");
    }

    fn csv_of(rows: &[(f64, u64)]) -> String {
        let mut csv = String::from("frame,elapsed_ms,frame_ms,draws,title_frame\n");
        let mut t = 0.0;
        for (i, &(ms, draws)) in rows.iter().enumerate() {
            t += ms;
            // The title's count runs 100 ahead of the host's, as when the log opened late.
            csv.push_str(&format!("{},{t:.3},{ms:.3},{draws},{}\n", i + 1, i + 101));
        }
        csv
    }

    /// A menu, then gameplay with a hitch that drew little: the route starts at gameplay,
    /// and the hitch counts though it drew only 4 times.
    #[test]
    fn the_route_keeps_a_low_draw_hitch() {
        let mut rows: Vec<(f64, u64)> = vec![(2.0, 4); 1000];
        rows.extend(std::iter::repeat_n((33.0, 4000), 150));
        rows.push((180.0, 4)); // a hitch on a loading frame inside the route
        rows.extend(std::iter::repeat_n((33.0, 4000), 150));
        let csv = csv_of(&rows);
        let st = analyse_csv(&csv, 0.0, None, None, None).unwrap();
        assert_eq!(st.frames, 301);
        assert_eq!((st.over_100, st.longest_ms, st.low_draw_frames), (1, 180.0, 1));
        assert!((st.route_start_s - 2.033).abs() < 1e-3, "{}", st.route_start_s);
        assert!(st.complete && !st.route_explicit);
        // The first 6 s of the route counted apart: the hitch ends 5.13 s in, so it is entry.
        let warm = analyse_csv(&csv, 6.0, None, None, None).unwrap();
        assert!(warm.frames < 301 && warm.entry_frames + warm.frames == 301);
        assert_eq!((warm.entry_over_100, warm.over_100), (1, 0));
        // With 5 s it is warm gameplay.
        assert_eq!(analyse_csv(&csv, 5.0, None, None, None).unwrap().over_100, 1);
        // A route by hand.
        let hand = analyse_csv(&csv, 0.0, None, Some((3.0, 6.0)), None).unwrap();
        assert!(hand.route_explicit && hand.frames < 120);
        // Cut off mid-line (a crash): counted, and said to be incomplete.
        let cut = &csv[..csv.len() - 3];
        assert!(!analyse_csv(cut, 0.0, None, None, None).unwrap().complete);
    }

    #[test]
    fn gpu_time_goes_to_the_frame_that_presented_it() {
        let csv = csv_of(&vec![(33.0, 4000); 60]);
        // Lists recorded while frame k was prepared: presented as frame k + 1.
        let mut gpu = String::from("frame,kind,queue,gpu_us,complete\n");
        for k in 100..160 {
            gpu.push_str(&format!("{k},lists,direct,20000,1\n{k},sync,direct,2000,1\n{k},pipeline,direct,9999,1\n"));
        }
        gpu.push_str("107,lists,direct,,0\n");
        let st = analyse_csv(&csv, 0.0, None, Some((0.0, 10.0)), Some(&gpu)).unwrap();
        assert_eq!(st.gpu_p50_ms, Some(22.0));
        assert_eq!(st.gpu_incomplete, 1);
        // The frame with the unfinished list is no complete GPU frame (VIREON).
        assert_eq!((st.gpu_frames, st.gpu_frames_incomplete), (59, 1));
    }

    /// VIREON's GPU CSV: a frame with one timed list complete and one incomplete, unfinished
    /// or dropped is no complete GPU frame, and is counted apart; a list reset unsent is
    /// counted, its frame still complete.
    #[test]
    fn a_frame_with_a_missing_list_is_no_complete_gpu_frame() {
        let csv = csv_of(&vec![(33.0, 4000); 60]);
        let mut gpu = String::from("frame,kind,queue,fence,gpu_us,complete,status\n");
        for k in 100..160 {
            gpu.push_str(&format!("{k},lists,direct,{k},20000,1,complete\n{k},pipeline,direct,{k},9999,1,complete\n"));
            match k {
                107 => gpu.push_str("107,sync,direct,107,,0,incomplete\n"),
                108 => gpu.push_str("108,check,direct,,,0,dropped\n"),
                109 => gpu.push_str("109,lists,direct,109,,0,unfinished\n"),
                110 => gpu.push_str("110,lists,direct,,,0,unsubmitted\n"),
                _ => gpu.push_str(&format!("{k},sync,direct,{k},2000,1,complete\n")),
            }
        }
        let g = gpu_per_frame(&gpu);
        assert_eq!(g.incomplete_frames.iter().copied().collect::<Vec<_>>(), vec![108, 109, 110]);
        assert_eq!((g.incomplete_rows, g.unsubmitted_rows), (3, 1));
        assert!(!g.complete.contains_key(&108) && g.complete.get(&111) == Some(&20.0));
        let st = analyse_csv(&csv, 0.0, None, Some((0.0, 10.0)), Some(&gpu)).unwrap();
        assert_eq!(st.gpu_frames, 57);
        assert_eq!((st.gpu_frames_incomplete, st.gpu_incomplete, st.gpu_unsubmitted), (3, 3, 1));
        assert_eq!(st.gpu_p50_ms, Some(22.0));
    }

    /// The CPU's numbers (frame-account and refresh lines) are of the route only, by the
    /// per-present CSV's wall clock: the loading screen's busy seconds before it and the menu
    /// after it do not move them. An older CSV without the clock says so.
    #[test]
    fn cpu_numbers_are_of_the_route_only() {
        // Presents at 10:00:00 + 1 s, one every 50 ms; menu (4 draws) for 10 s, then 20 s of
        // gameplay, then menu again.
        let t0 = 1_796_119_200_000.0; // 2026-12-01T10:00:00Z in ms since 1970
        let mut csv = String::from("frame,elapsed_ms,frame_ms,draws,title_frame,unix_ms\n");
        for i in 0..800 {
            let elapsed = 50.0 * (i + 1) as f64;
            let draws = if (200..600).contains(&i) { 4000 } else { 4 };
            csv.push_str(&format!("{},{elapsed:.3},50.000,{draws},{},{:.0}\n", i + 1, i + 1, t0 + 1000.0 + elapsed));
        }
        let line = |sec: u32, preparing: f64| {
            format!(
                "2026-12-01T10:00:{sec:02}.000000Z  INFO victory_gpu::host: 20.0 fps, 50.0 ms/frame ({preparing:.1} preparing: copies 1.0 ms 1.0 MB, textures 1.0 ms 1.0 MB; 9.0 on the GPU; 1.0 copying back 0.1 MB), 4000 draws/frame, dropped 0 draws or dispatches (0 being made)\n\
                 2026-12-01T10:00:{sec:02}.000000Z  INFO victory_gpu::host: refreshes per frame, taken apart (VIREON; VICTORY_EXACT_RUNS=0): clean checks 1.00 ms for 10 ranges, 5 of them clean; updates {preparing:.2} ms (threads' sum) for 4 ranges; texture refreshes beside them 1.00 ms (threads' sum) for 2; the submitting thread waited 1.00 ms for the parallel passes\n"
            )
        };
        let mut log = String::new();
        for sec in 1..=40 {
            // Loading (before 11 s) and the menu after (past 31 s): 90 ms preparing; the route: 30.
            let gameplay = (12..=31).contains(&sec);
            log.push_str(&line(sec, if gameplay { 30.0 } else { 90.0 }));
        }
        let st = analyse_csv(&csv, 0.0, Some(&log), None, None).unwrap();
        assert!(st.cpu_in_route);
        assert_eq!(st.preparing_ms, Some(30.0));
        let c = log_counters_in(&log, st.route_unix);
        assert_eq!(c.refresh.map(|r| r[3]), Some(30.0));
        // The same frames without the clock: the whole log, and said so.
        let old: String = csv.lines().map(|l| l.rsplit_once(',').unwrap().0.to_owned() + "\n").collect();
        let st = analyse_csv(&old, 0.0, Some(&log), None, None).unwrap();
        assert!(!st.cpu_in_route);
        assert!(st.preparing_ms.unwrap() > 30.0);
    }

    #[test]
    fn log_counters_read_the_split_memory_and_drops() {
        let log = "\
t INFO victory_gpu::host: refreshes per frame, taken apart (VIREON; VICTORY_EXACT_RUNS=1): clean checks 1.50 ms for 5281 ranges, 4289 of them clean; updates 6.00 ms (threads' sum) for 992 ranges; texture refreshes beside them 3.00 ms (threads' sum) for 30; the submitting thread waited 2.00 ms for the parallel passes
t INFO victory_gpu::host: refreshes per frame, taken apart (VIREON; VICTORY_EXACT_RUNS=1): clean checks 0.50 ms for 4000 ranges, 3000 of them clean; updates 4.00 ms (threads' sum) for 800 ranges; texture refreshes beside them 1.00 ms (threads' sum) for 10; the submitting thread waited 1.00 ms for the parallel passes
t INFO victory_gpu::host: memory now: committed 22132 MB, the card's own 7973 MB in use of a budget of 8848 MB, the PC's shared with the card 5753 MB in use
t INFO victory_gpu::host: memory now: committed 22870 MB, the card's own 8104 MB in use of a budget of 8915 MB, the PC's shared with the card 5955 MB in use
t INFO victory_gpu::host: 26.9 fps, 37.2 ms/frame (27.1 preparing: copies 12.9 ms 41.8 MB, textures 1.3 ms 34.9 MB; 6.2 on the GPU; 0.8 copying back 0.1 MB), 1609 draws/frame, dropped 3 draws or dispatches (2 being made)
";
        let c = log_counters_in(log, None);
        assert_eq!(c.refresh, Some([1.0, 4640.5, 3644.5, 5.0, 896.0, 2.0, 20.0, 1.5]));
        assert_eq!(c.vram_peak_mb, Some(8104.0));
        assert_eq!(c.dropped_per_frame, Some(3.0));
        assert_eq!(c.crash, None);
    }

    #[test]
    fn a_lost_device_is_named() {
        let log = "x\n2026-12-01T05:26:51Z ERROR victory_gpu::host: relay: the device was lost before fence value 8865 was reached; device removed: The GPU will not respond (0x887A0006); y\n";
        assert_eq!(crash_of(log).as_deref(), Some("GPU hang (device hung, 0x887A0006)"));
        assert_eq!(crash_of("all fine\n"), None);
    }

    #[test]
    fn nothing_to_read_is_none() {
        assert!(analyse("no frames here\n", 0.0).is_none());
        assert!(analyse(LOG, 3600.0).is_none());
    }

    #[test]
    fn stamps_are_seconds_since_1970() {
        assert_eq!(stamp_seconds("1970-01-01T00:00:01Z x"), Some(1.0));
        assert_eq!(stamp_seconds("2000-03-01T00:00:00.5Z"), Some(951_868_800.5));
        assert_eq!(stamp_seconds("frame times"), None);
    }

    #[test]
    fn changes_know_which_way_is_better() {
        assert_eq!(change(30.0, 33.0, true).map(|(_, good)| good), Some(true));
        assert_eq!(change(40.0, 50.0, false).map(|(_, good)| good), Some(false));
    }

}
