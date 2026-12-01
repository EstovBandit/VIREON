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
    })
}

/// Frames with fewer draws than this are menus and loading screens, not gameplay (the
/// 2026-12-01 menu ran over 500 fps with four draws a frame).
pub const GAMEPLAY_DRAWS: u64 = 500;

/// The numbers of a per-frame CSV (`frame,elapsed_ms,frame_ms,draws`, `VICTORY_BENCH_CSV`):
/// exact percentiles of real presents, gameplay frames only, the first `skip` seconds left
/// out. The frame-account line's preparing and card times come from `log`, if given.
pub fn analyse_csv(csv: &str, skip: f64, log: Option<&str>) -> Option<Stats> {
    let mut ms: Vec<f64> = Vec::new();
    let mut seconds = 0.0;
    for line in csv.lines().skip(1) {
        let mut f = line.split(',');
        let (_, elapsed, frame, draws) = (f.next()?, f.next()?, f.next()?, f.next()?);
        let (Ok(elapsed), Ok(frame), Ok(draws)) = (elapsed.parse::<f64>(), frame.parse::<f64>(), draws.trim().parse::<u64>()) else {
            continue;
        };
        if elapsed < skip * 1000.0 || draws < GAMEPLAY_DRAWS {
            continue;
        }
        ms.push(frame);
        seconds += frame / 1000.0;
    }
    if ms.len() < 2 || seconds <= 0.0 {
        return None;
    }
    let frames = ms.len() as u64;
    let over = |t: f64| ms.iter().filter(|&&x| x > t).count() as u64;
    let (over_50, over_100) = (over(50.0), over(100.0));
    let longest = ms.iter().copied().fold(0.0, f64::max);
    ms.sort_by(f64::total_cmp);
    let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    let account = log.and_then(|l| analyse(l, skip));
    Some(Stats {
        seconds,
        frames,
        avg_fps: frames as f64 / seconds,
        median_ms: at(0.5),
        p99_ms: at(0.99),
        longest_ms: longest,
        over_50,
        over_100,
        preparing_ms: account.as_ref().and_then(|a| a.preparing_ms),
        gpu_ms: account.as_ref().and_then(|a| a.gpu_ms),
        frame_ms: account.as_ref().and_then(|a| a.frame_ms),
    })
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

    #[test]
    fn the_frame_csv_gives_exact_gameplay_percentiles() {
        let mut csv = String::from("frame,elapsed_ms,frame_ms,draws\n");
        // A menu at 2 ms a frame with 4 draws, then gameplay at 33 ms with one 120 ms hitch.
        let mut t = 0.0;
        for i in 0..1000 {
            t += 2.0;
            csv.push_str(&format!("{i},{t:.3},2.000,4\n"));
        }
        for i in 0..300 {
            let ms = if i == 150 { 120.0 } else { 33.0 };
            t += ms;
            csv.push_str(&format!("{},{t:.3},{ms:.3},4000\n", 1000 + i));
        }
        let st = analyse_csv(&csv, 0.0, None).unwrap();
        assert_eq!(st.frames, 300);
        assert_eq!((st.median_ms, st.over_50, st.over_100, st.longest_ms), (33.0, 1, 1, 120.0));
        assert!((st.avg_fps - 300.0 / (299.0 * 0.033 + 0.12)).abs() < 1e-6);
        // Leaving out the first 5 s keeps only later gameplay frames.
        assert!(analyse_csv(&csv, 5.0, None).unwrap().frames < 300);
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
