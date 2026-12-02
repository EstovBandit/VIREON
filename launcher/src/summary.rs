//! `vireon --summary <folder> [--entry <seconds>]`: the numbers of a set of matched trials
//! (`scripts/vireon-trials.ps1`), written to `<folder>/summary.md`. The same route rule and
//! analysis as the launcher's RESULTS ([`crate::runs::analyse_csv`]), so the two agree.
//!
//! What a decision may rest on (VIREON):
//! - **The control is the one the set's manifest names** (`set.json`'s `control_variant`), not
//!   whichever variant sorts first. Without one, the report has no decision.
//! - **Every trial is reported**: one per `<tag>.json` the script writes, and any `<tag>.csv`
//!   without one. A trial that crashed, left no frame CSV of its own, found no route, or whose
//!   capture is incomplete is shown with why, and **left out of every median and pairing**.
//! - **The CPU's numbers are of the route only**, by the frame CSV's wall clock
//!   ([`crate::runs::Stats::route_unix`]); a trial without it says so.
//! - **A GPU frame counts only if every timed list of it completed**; the coverage (frames
//!   with a complete GPU time over the route's frames) is reported beside the median.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use crate::runs::{self, LogCounters, Stats};

/// One trial: its tag (`<variant>-<n>`), variant, and what its files say.
pub struct Trial {
    pub tag: String,
    pub variant: String,
    pub stats: Option<Stats>,
    pub counters: LogCounters,
    /// Why it is left out of the decision; `None`: it counts.
    pub excluded: Option<String>,
}

/// The set's manifest (`set.json`), as far as the summary needs it.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct Manifest {
    /// The variant every other is compared with.
    pub control_variant: Option<String>,
    /// The variants in the order trials ran them.
    pub order: Vec<String>,
    pub commit: Option<String>,
}

/// One trial's own record (`<tag>.json`).
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Record {
    variant: Option<String>,
    csv_from_this_run: Option<bool>,
}

/// The variant of a tag `<variant>-<n>`.
fn variant_of(tag: &str) -> String {
    match tag.rsplit_once('-') {
        Some((v, n)) if n.chars().all(|c| c.is_ascii_digit()) => v.to_owned(),
        _ => tag.to_owned(),
    }
}

/// Every trial of `folder`: each `<tag>.json` the script wrote and each `<tag>.csv` (with
/// `<tag>-gpu.csv` and `<tag>.log` beside it), the warm-up left out.
pub fn trials(folder: &Path, entry: f64) -> Vec<Trial> {
    let names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect();
    let mut tags: Vec<String> = names
        .iter()
        .filter_map(|n| n.strip_suffix(".csv").or_else(|| n.strip_suffix(".json")))
        .filter(|t| !t.ends_with("-gpu") && *t != "warmup" && *t != "summary" && *t != "set")
        .map(str::to_owned)
        .collect();
    tags.sort();
    tags.dedup();
    tags.into_iter()
        .map(|tag| {
            let read = |name: String| std::fs::read(folder.join(name)).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
            let record: Option<Record> = read(format!("{tag}.json")).and_then(|j| serde_json::from_str(&j).ok());
            let csv = read(format!("{tag}.csv"));
            let gpu = read(format!("{tag}-gpu.csv"));
            let log = read(format!("{tag}.log"));
            let stats = csv.as_deref().and_then(|csv| runs::analyse_csv(csv, entry, log.as_deref(), None, gpu.as_deref()));
            let window = stats.as_ref().and_then(|s| s.route_unix);
            let counters = log.as_deref().map(|l| runs::log_counters_in(l, window)).unwrap_or_default();
            let excluded = if let Some(crash) = &counters.crash {
                Some(format!("crashed: {crash}"))
            } else if csv.is_none() || record.as_ref().and_then(|r| r.csv_from_this_run) == Some(false) {
                Some("no frame CSV of its own".to_owned())
            } else if let Some(s) = &stats {
                (!s.complete).then(|| "frame CSV cut off".to_owned())
            } else {
                Some("no gameplay route in its frames".to_owned())
            };
            Trial {
                variant: record.and_then(|r| r.variant).unwrap_or_else(|| variant_of(&tag)),
                stats,
                counters,
                excluded,
                tag,
            }
        })
        .collect()
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[(v.len() - 1) / 2])
}

fn opt(v: Option<f64>, digits: usize) -> String {
    v.map_or("—".to_owned(), |x| format!("{x:.digits$}"))
}

/// The summary's Markdown.
pub fn render(trials: &[Trial], entry: f64, header: &str, manifest: &Manifest) -> String {
    let mut md = String::new();
    let _ = writeln!(md, "# Trials summary\n\n{header}\n");
    let _ = writeln!(
        md,
        "Frame times are real presents over each trial's route (the gameplay stretch; every frame inside it \
         counted, whatever it drew), the route's first {entry:.0} s counted apart as entry (cold caches). \
         Frame generation must be off for these to be real frames. CPU numbers are of the route only where \
         the frame CSV has its wall clock (CPU in route: yes). A GPU frame counts only if every timed list \
         of it completed (GPU coverage).\n"
    );
    let _ = writeln!(
        md,
        "| Trial | Frames | Median ms | p95 | p99 | Within 16.67 ms | >50 ms/min | >50 ms | >100 ms | Entry >100 ms | \
         Memory on critical path p50 / p95 ms | Preparing ms | Clean checks ms | Updates ms | Textures ms | Waited ms | \
         CPU in route | Card ms (median) | GPU coverage | GPU frames incomplete | VRAM peak MB | Dropped/frame | Counts | \
         Why not |"
    );
    let _ = writeln!(md, "|{}", "---|".repeat(24));
    for t in trials {
        let r = t.counters.refresh;
        let counts = if t.excluded.is_some() { "no" } else { "yes" };
        let why = t.excluded.clone().unwrap_or_default();
        match &t.stats {
            Some(s) => {
                let coverage = (s.frames > 0).then(|| s.gpu_frames as f64 * 100.0 / s.frames as f64);
                let _ = writeln!(
                    md,
                    "| {} | {} | {:.1} | {:.1} | {:.1} | {:.0} % | {:.1} | {} | {} | {} | {} / {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {counts} | {why} |",
                    t.tag,
                    s.frames,
                    s.median_ms,
                    s.p95_ms,
                    s.p99_ms,
                    s.within_60_pct,
                    s.hitches_per_min(),
                    s.over_50,
                    s.over_100,
                    s.entry_over_100,
                    opt(s.mem_crit_p50_ms, 2),
                    opt(s.mem_crit_p95_ms, 2),
                    opt(s.preparing_ms, 1),
                    opt(r.map(|r| r[0]), 2),
                    opt(r.map(|r| r[3]), 2),
                    opt(r.map(|r| r[5]), 2),
                    opt(r.map(|r| r[7]), 2),
                    if s.cpu_in_route { "yes" } else { "no" },
                    opt(s.gpu_p50_ms, 1),
                    coverage.map_or("—".to_owned(), |c| format!("{c:.0} %")),
                    s.gpu_frames_incomplete,
                    opt(t.counters.vram_peak_mb, 0),
                    opt(t.counters.dropped_per_frame, 1),
                );
            }
            None => {
                let _ = writeln!(
                    md,
                    "| {} | — | — | — | — | — | — | — | — | — | — | — | — | — | — | — | — | — | — | — | {} | {} | {counts} | {why} |",
                    t.tag,
                    opt(t.counters.vram_peak_mb, 0),
                    opt(t.counters.dropped_per_frame, 1),
                );
            }
        }
    }
    // What the spikes coincide with (VIREON).
    let spiky: Vec<&Trial> = trials.iter().filter(|t| t.stats.as_ref().is_some_and(|s| s.spike_with.is_some())).collect();
    if !spiky.is_empty() {
        let _ = writeln!(md, "\n## Frames over 50 ms, and what they had\n");
        let _ = writeln!(md, "| Trial | Over 50 ms | With a pipeline made | With a BLAS build | With tile mappings |");
        let _ = writeln!(md, "|---|---|---|---|---|");
        for t in spiky {
            let s = t.stats.as_ref().expect("stats");
            let (w, a) = (s.spike_with.unwrap_or_default(), s.all_with.unwrap_or_default());
            let _ = writeln!(
                md,
                "| {} | {} | {:.0} % (all frames {:.0} %) | {:.0} % ({:.0} %) | {:.0} % ({:.0} %) |",
                t.tag, s.over_50, w[0], a[0], w[1], a[1], w[2], a[2]
            );
        }
    }
    // The setups the runtime said, each once, and the trials of each (VIREON).
    let mut setups: Vec<(&str, Vec<&str>)> = Vec::new();
    for t in trials {
        let s = t.counters.setup.as_deref().unwrap_or("not said (an older runtime, or no gameplay)");
        match setups.iter_mut().find(|(k, _)| *k == s) {
            Some((_, tags)) => tags.push(&t.tag),
            None => setups.push((s, vec![&t.tag])),
        }
    }
    let _ = writeln!(md, "\n## Setups\n");
    if setups.len() > 1 {
        let _ = writeln!(md, "**The trials ran with {} setups**: pairs of different setups are not compared.\n", setups.len());
    }
    for (k, (s, tags)) in setups.iter().enumerate() {
        let _ = writeln!(md, "{}. {s} — {}", k + 1, tags.join(", "));
    }
    // Per variant: medians over its counted trials.
    let mut by: BTreeMap<String, Vec<&Trial>> = BTreeMap::new();
    let mut order: Vec<String> = manifest.order.clone();
    for t in trials {
        if !order.contains(&t.variant) {
            order.push(t.variant.clone());
        }
        by.entry(t.variant.clone()).or_default().push(t);
    }
    order.retain(|v| by.contains_key(v));
    let _ = writeln!(md, "\n## By variant (median of the trials that count)\n");
    let _ = writeln!(md, "| Variant | Trials | Counted | Crashed | Median ms | p95 | p99 | Within 16.67 ms | >50 ms/min | Memory critical p95 ms | Preparing ms | Card ms |");
    let _ = writeln!(md, "|---|---|---|---|---|---|---|---|---|---|---|---|");
    fn counted<'a>(v: &[&'a Trial]) -> Vec<&'a Stats> {
        v.iter().filter(|t| t.excluded.is_none()).filter_map(|t| t.stats.as_ref()).collect()
    }
    let of = |v: &[&Stats], f: &dyn Fn(&Stats) -> Option<f64>| median(v.iter().filter_map(|s| f(s)).collect());
    for name in &order {
        let v = &by[name];
        let c = counted(v);
        let _ = writeln!(
            md,
            "| {name}{} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            if manifest.control_variant.as_deref() == Some(name.as_str()) { " (control)" } else { "" },
            v.len(),
            c.len(),
            v.iter().filter(|t| t.counters.crash.is_some()).count(),
            opt(of(&c, &|s| Some(s.median_ms)), 1),
            opt(of(&c, &|s| Some(s.p95_ms)), 1),
            opt(of(&c, &|s| Some(s.p99_ms)), 1),
            opt(of(&c, &|s| Some(s.within_60_pct)), 0),
            opt(of(&c, &|s| Some(s.hitches_per_min())), 1),
            opt(of(&c, &|s| s.mem_crit_p95_ms), 2),
            opt(of(&c, &|s| s.preparing_ms.filter(|_| s.cpu_in_route)), 1),
            opt(of(&c, &|s| s.gpu_p50_ms), 1),
        );
    }
    // The decision: against the control the manifest names, pair by pair, counted trials only.
    let Some(control) = manifest.control_variant.clone().filter(|c| by.contains_key(c)) else {
        let _ = writeln!(
            md,
            "\n## No decision\n\nThe set's manifest (`set.json`) names no control variant that ran (`control_variant`): \
             nothing is compared."
        );
        return md;
    };
    let _ = writeln!(md, "\n## Against `{control}`, pairing trials by number (counted trials only)\n");
    let number = |t: &Trial| t.tag.rsplit_once('-').and_then(|(_, n)| n.parse::<u32>().ok());
    for name in order.iter().filter(|v| **v != control) {
        let mut saved = Vec::new();
        let mut median_change = Vec::new();
        let mut p99_change = Vec::new();
        let mut skipped = Vec::new();
        for c in &by[&control] {
            let Some(v) = by[name].iter().find(|t| number(t) == number(c)) else { continue };
            // (VIREON) A pair is of one setup: runs the runtime says were set up otherwise
            // (another picture size, upscaler, ray tracing or stand-in) are not compared.
            if let (Some(a), Some(b)) = (&c.counters.setup, &v.counters.setup)
                && a != b
            {
                skipped.push(format!("{}/{} (setups differ)", c.tag, v.tag));
                continue;
            }
            match (&c.stats, &v.stats, &c.excluded, &v.excluded) {
                (Some(a), Some(b), None, None) => {
                    if let (Some(pa), Some(pb)) = (a.preparing_ms.filter(|_| a.cpu_in_route), b.preparing_ms.filter(|_| b.cpu_in_route)) {
                        saved.push(pa - pb);
                    }
                    median_change.push(a.median_ms - b.median_ms);
                    p99_change.push(a.p99_ms - b.p99_ms);
                }
                _ => skipped.push(format!("{}/{}", c.tag, v.tag)),
            }
        }
        let fmt = |v: &[f64]| v.iter().map(|x| format!("{x:+.1}")).collect::<Vec<_>>().join(", ");
        let holds = saved.len() >= 3 && saved.iter().all(|&x| x >= 5.0);
        let crashes = by[name].iter().filter(|t| t.counters.crash.is_some()).count();
        let _ = writeln!(
            md,
            "- `{name}`: preparing saved per pair {} ms (route only); median frame saved per pair {} ms; p99 saved per pair {} ms.{}{} {}",
            if saved.is_empty() { "—".into() } else { fmt(&saved) },
            if median_change.is_empty() { "—".into() } else { fmt(&median_change) },
            if p99_change.is_empty() { "—".into() } else { fmt(&p99_change) },
            if skipped.is_empty() { String::new() } else { format!(" Pairs not counted: {}.", skipped.join(", ")) },
            if crashes > 0 { format!(" **{crashes} crashed trial(s): rejected.**") } else { String::new() },
            if crashes > 0 {
                ""
            } else if holds {
                "A repeatable 5 ms CPU submission saving in every pair."
            } else if saved.len() < 3 {
                "Fewer than three counted pairs: not enough to decide."
            } else {
                "Not a repeatable 5 ms saving: keep only if pacing improves in every pair."
            }
        );
    }
    md
}

/// The command: writes `<folder>/summary.md`; its path, or why not.
pub fn run(folder: &Path, entry: f64) -> Result<std::path::PathBuf, String> {
    let json = std::fs::read_to_string(folder.join("set.json")).ok();
    let header = json.as_deref().map(|j| format!("```json\n{}\n```", j.trim())).unwrap_or_default();
    let manifest: Manifest = json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    let trials = trials(folder, entry);
    if trials.is_empty() {
        return Err(format!("no trials in {}", folder.display()));
    }
    let out = folder.join("summary.md");
    std::fs::write(&out, render(&trials, entry, &header, &manifest)).map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: f64 = 1_796_119_200_000.0;

    fn csv(ms: f64, n: usize) -> String {
        let mut s = String::from("frame,elapsed_ms,frame_ms,draws,title_frame,unix_ms\n");
        let mut t = 0.0;
        for i in 0..n {
            t += ms;
            s.push_str(&format!("{},{t:.3},{ms:.3},4000,{},{:.0}\n", i + 1, i + 1, T0 + t));
        }
        s
    }

    /// One frame-account line a second over the first `seconds` of the run.
    fn log(preparing: f64, seconds: u32) -> String {
        (1..=seconds)
            .map(|s| {
                let (m, sec) = (s / 60, s % 60);
                format!(
                    "2026-12-01T10:{m:02}:{sec:02}.000000Z  INFO victory_gpu::host: 30.0 fps, 33.0 ms/frame ({preparing:.1} preparing: copies 1.0 ms 1.0 MB, textures 1.0 ms 1.0 MB; 20.0 on the GPU; 1.0 copying back 1.0 MB), 4000 draws/frame, dropped 0 draws or dispatches (0 being made)\n"
                )
            })
            .collect()
    }

    fn set(dir: &Path, control: Option<&str>) {
        let control = control.map_or("null".to_owned(), |c| format!("\"{c}\""));
        std::fs::write(dir.join("set.json"), format!("{{\"control_variant\": {control}, \"order\": [\"zeta\", \"exact\"]}}")).unwrap();
    }

    fn dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vireon-summary-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The control is the manifest's (`zeta`, which sorts after `exact`), the pairs are of
    /// counted trials, and CPU numbers are of the route.
    #[test]
    fn a_set_of_trials_is_summarised_and_paired_against_the_manifests_control() {
        let dir = dir("paired");
        set(&dir, Some("zeta"));
        for t in 1..=3 {
            std::fs::write(dir.join(format!("zeta-{t}.csv")), csv(33.0, 3000)).unwrap();
            std::fs::write(dir.join(format!("zeta-{t}.log")), log(28.0, 99)).unwrap();
            std::fs::write(dir.join(format!("exact-{t}.csv")), csv(28.0, 3000)).unwrap();
            std::fs::write(dir.join(format!("exact-{t}.log")), log(21.5, 84)).unwrap();
        }
        std::fs::write(dir.join("warmup.csv"), csv(50.0, 100)).unwrap();
        let out = run(&dir, 10.0).unwrap();
        let md = std::fs::read_to_string(out).unwrap();
        assert!(md.contains("| zeta-1 |") && md.contains("| exact-3 |") && !md.contains("warmup"));
        assert!(md.contains("| zeta (control) |"), "{md}");
        assert!(md.contains("## Against `zeta`"), "{md}");
        assert!(md.contains("A repeatable 5 ms CPU submission saving in every pair."), "{md}");
        assert!(md.contains("preparing saved per pair +6.5, +6.5, +6.5 ms"), "{md}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A crashed trial and one that left no frame CSV are in the report, with why, and in no
    /// pairing or median; a crashed variant is rejected whatever its other trials say.
    #[test]
    fn crashed_and_missing_trials_are_reported_but_never_counted() {
        let dir = dir("crashed");
        set(&dir, Some("zeta"));
        for t in 1..=3 {
            std::fs::write(dir.join(format!("zeta-{t}.csv")), csv(33.0, 3000)).unwrap();
            std::fs::write(dir.join(format!("zeta-{t}.log")), log(28.0, 99)).unwrap();
        }
        // exact-1: fast, then the device was lost. exact-2: no CSV at all. exact-3: fine.
        std::fs::write(dir.join("exact-1.csv"), csv(20.0, 3000)).unwrap();
        let mut crashed = log(10.0, 60);
        crashed.push_str("2026-12-01T10:01:01.000000Z ERROR victory_gpu::host: relay: the device was lost before fence value 9 was reached; device removed: (0x887A0006)\n");
        std::fs::write(dir.join("exact-1.log"), crashed).unwrap();
        std::fs::write(dir.join("exact-2.json"), r#"{"tag":"exact-2","variant":"exact","csv_from_this_run":false}"#).unwrap();
        std::fs::write(dir.join("exact-2.log"), log(21.5, 30)).unwrap();
        std::fs::write(dir.join("exact-3.csv"), csv(28.0, 3000)).unwrap();
        std::fs::write(dir.join("exact-3.log"), log(21.5, 84)).unwrap();
        let ts = trials(&dir, 10.0);
        let get = |tag: &str| ts.iter().find(|t| t.tag == tag).unwrap();
        assert!(get("exact-1").excluded.as_deref().unwrap().starts_with("crashed"));
        assert_eq!(get("exact-2").excluded.as_deref(), Some("no frame CSV of its own"));
        assert!(get("exact-3").excluded.is_none());
        let md = render(&ts, 10.0, "", &Manifest { control_variant: Some("zeta".into()), ..Default::default() });
        assert!(md.contains("| exact-2 |") && md.contains("no frame CSV of its own"), "{md}");
        // Only exact-3 counts: one pair, and the crash rejects the variant.
        assert!(md.contains("preparing saved per pair +6.5 ms"), "{md}");
        assert!(md.contains("Pairs not counted: zeta-1/exact-1, zeta-2/exact-2."), "{md}");
        assert!(md.contains("1 crashed trial(s): rejected."), "{md}");
        assert!(md.contains("| exact | 3 | 1 | 1 |"), "{md}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (VIREON) A pair whose runs the runtime says were set up otherwise is not compared, and
    /// the setups are listed; the memory on the critical path and the share of frames within
    /// 16.67 ms come from the frame CSV's seventh column and its frame times.
    #[test]
    fn pairs_of_different_setups_are_not_compared_and_memory_is_reported() {
        let dir = dir("setups");
        set(&dir, Some("zeta"));
        let setup = |s: &str| format!("2026-12-01T10:00:00.500000Z  INFO victory_gpu::host: effective rendering setup: {s}\n");
        let with_mem = |ms: f64, n: usize, mem: f64| {
            let mut c = String::from("frame,elapsed_ms,frame_ms,draws,title_frame,unix_ms,mem_crit_ms\n");
            let mut t = 0.0;
            for i in 0..n {
                t += ms;
                c.push_str(&format!("{},{t:.3},{ms:.3},4000,{},{:.0},{mem:.3}\n", i + 1, i + 1, T0 + t));
            }
            c
        };
        for t in 1..=3 {
            std::fs::write(dir.join(format!("zeta-{t}.csv")), with_mem(16.0, 3000, 2.5)).unwrap();
            std::fs::write(dir.join(format!("zeta-{t}.log")), setup("console series-s (Series S picture 540)") + &log(28.0, 99)).unwrap();
            std::fs::write(dir.join(format!("exact-{t}.csv")), with_mem(15.0, 3000, 0.5)).unwrap();
            let other = if t == 2 { "console series-s (Series S picture 720)" } else { "console series-s (Series S picture 540)" };
            std::fs::write(dir.join(format!("exact-{t}.log")), setup(other) + &log(21.5, 84)).unwrap();
        }
        let md = std::fs::read_to_string(run(&dir, 10.0).unwrap()).unwrap();
        assert!(md.contains("**The trials ran with 2 setups**"), "{md}");
        assert!(md.contains("Pairs not counted: zeta-2/exact-2 (setups differ)."), "{md}");
        assert!(md.contains("| 100 % |"), "within 16.67 ms: {md}");
        assert!(md.contains("| 2.50 / 2.50 |") && md.contains("| 0.50 / 0.50 |"), "memory on the critical path: {md}");
        assert!(!md.contains("## Frames over 50 ms"), "no spikes, no section: {md}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (VIREON) The frames over 50 ms are matched with what the CSV says happened in them.
    #[test]
    fn spikes_are_matched_with_pipelines_blas_builds_and_tile_mappings() {
        let dir = dir("spikes");
        set(&dir, Some("zeta"));
        let mut c = String::from("frame,elapsed_ms,frame_ms,draws,title_frame,unix_ms,mem_crit_ms,pipelines_made,blas_built,tile_maps\n");
        let mut t = 0.0;
        for i in 0..3000u32 {
            // Every hundredth frame is a 60 ms spike with a pipeline made; every tenth has a BLAS build.
            let spike = i % 100 == 50;
            let ms = if spike { 60.0 } else { 16.0 };
            t += ms;
            c.push_str(&format!("{},{t:.3},{ms:.3},4000,{},{:.0},0.100,{},{},0\n", i + 1, i + 1, T0 + t, u32::from(spike), u32::from(i % 10 == 3)));
        }
        std::fs::write(dir.join("zeta-1.csv"), c).unwrap();
        let md = std::fs::read_to_string(run(&dir, 10.0).unwrap()).unwrap();
        assert!(md.contains("## Frames over 50 ms, and what they had"), "{md}");
        assert!(md.contains("| 100 % (all frames 1 %) | 0 % (10 %) | 0 % (0 %) |"), "{md}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No control named: everything is reported, nothing decided.
    #[test]
    fn without_a_named_control_there_is_no_decision() {
        let dir = dir("nocontrol");
        set(&dir, None);
        std::fs::write(dir.join("a-1.csv"), csv(33.0, 3000)).unwrap();
        std::fs::write(dir.join("b-1.csv"), csv(20.0, 3000)).unwrap();
        let md = std::fs::read_to_string(run(&dir, 10.0).unwrap()).unwrap();
        assert!(md.contains("## No decision") && !md.contains("## Against"), "{md}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
