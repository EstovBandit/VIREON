//! `vireon --summary <folder> [--entry <seconds>]`: the numbers of a set of matched trials
//! (`scripts/vireon-trials.ps1`), written to `<folder>/summary.md`. The same route rule and
//! analysis as the launcher's RESULTS ([`crate::runs::analyse_csv`]), so the two agree.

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
}

/// The variant of a tag `<variant>-<n>`.
fn variant_of(tag: &str) -> String {
    match tag.rsplit_once('-') {
        Some((v, n)) if n.chars().all(|c| c.is_ascii_digit()) => v.to_owned(),
        _ => tag.to_owned(),
    }
}

/// Every trial of `folder`: `<tag>.csv` with `<tag>-gpu.csv` and `<tag>.log` beside it
/// (the warm-up left out).
pub fn trials(folder: &Path, entry: f64) -> Vec<Trial> {
    let mut tags: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter_map(|n| n.strip_suffix(".csv").map(str::to_owned))
        .filter(|t| !t.ends_with("-gpu") && t != "warmup" && t != "summary")
        .collect();
    tags.sort();
    tags.into_iter()
        .map(|tag| {
            let read = |name: String| std::fs::read(folder.join(name)).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
            let csv = read(format!("{tag}.csv")).unwrap_or_default();
            let gpu = read(format!("{tag}-gpu.csv"));
            let log = read(format!("{tag}.log"));
            Trial {
                variant: variant_of(&tag),
                stats: runs::analyse_csv(&csv, entry, log.as_deref(), None, gpu.as_deref()),
                counters: log.as_deref().map(runs::log_counters).unwrap_or_default(),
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
pub fn render(trials: &[Trial], entry: f64, header: &str) -> String {
    let mut md = String::new();
    let _ = writeln!(md, "# Trials summary\n\n{header}\n");
    let _ = writeln!(
        md,
        "Frame times are real presents over each trial's route (the gameplay stretch; every frame inside it \
         counted, whatever it drew), the route's first {entry:.0} s counted apart as entry (cold caches). \
         Frame generation must be off for these to be real frames.\n"
    );
    let _ = writeln!(
        md,
        "| Trial | Frames | Median ms | p95 | p99 | >50 ms/min | >100 ms | Entry >100 ms | Preparing ms | \
         Clean checks ms | Updates ms | Textures ms | Waited ms | Card ms (median) | VRAM peak MB | Dropped/frame | Capture |"
    );
    let _ = writeln!(md, "|{}", "---|".repeat(17));
    for t in trials {
        let r = t.counters.refresh;
        let capture = match (&t.counters.crash, &t.stats) {
            (Some(c), _) => c.clone(),
            (None, Some(s)) if !s.complete || s.gpu_incomplete > 0 => format!("incomplete ({} GPU lists unfinished)", s.gpu_incomplete),
            (None, Some(_)) => "complete".into(),
            (None, None) => "no route found".into(),
        };
        match &t.stats {
            Some(s) => {
                let _ = writeln!(
                    md,
                    "| {} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                    t.tag,
                    s.frames,
                    s.median_ms,
                    s.p95_ms,
                    s.p99_ms,
                    s.hitches_per_min(),
                    s.over_100,
                    s.entry_over_100,
                    opt(s.preparing_ms, 1),
                    opt(r.map(|r| r[0]), 2),
                    opt(r.map(|r| r[3]), 2),
                    opt(r.map(|r| r[5]), 2),
                    opt(r.map(|r| r[7]), 2),
                    opt(s.gpu_p50_ms, 1),
                    opt(t.counters.vram_peak_mb, 0),
                    opt(t.counters.dropped_per_frame, 1),
                    capture
                );
            }
            None => {
                let _ = writeln!(md, "| {} | — | — | — | — | — | — | — | — | — | — | — | — | — | — | — | {} |", t.tag, capture);
            }
        }
    }
    // Per variant: medians over its trials; the first variant is the control.
    let mut by: BTreeMap<String, Vec<&Trial>> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for t in trials {
        if !order.contains(&t.variant) {
            order.push(t.variant.clone());
        }
        by.entry(t.variant.clone()).or_default().push(t);
    }
    let _ = writeln!(md, "\n## By variant (median of trials)\n");
    let _ = writeln!(md, "| Variant | Trials | Crashed | Median ms | p95 | p99 | >50 ms/min | Preparing ms | Card ms |");
    let _ = writeln!(md, "|---|---|---|---|---|---|---|---|---|");
    let of = |v: &[&Trial], f: &dyn Fn(&Stats) -> Option<f64>| median(v.iter().filter_map(|t| t.stats.as_ref().and_then(f)).collect());
    for name in &order {
        let v = &by[name];
        let _ = writeln!(
            md,
            "| {name} | {} | {} | {} | {} | {} | {} | {} | {} |",
            v.len(),
            v.iter().filter(|t| t.counters.crash.is_some()).count(),
            opt(of(v, &|s| Some(s.median_ms)), 1),
            opt(of(v, &|s| Some(s.p95_ms)), 1),
            opt(of(v, &|s| Some(s.p99_ms)), 1),
            opt(of(v, &|s| Some(s.hitches_per_min())), 1),
            opt(of(v, &|s| s.preparing_ms), 1),
            opt(of(v, &|s| s.gpu_p50_ms), 1),
        );
    }
    // The decision: the preparing saving against the control, trial by trial.
    if let Some(control) = order.first() {
        let _ = writeln!(md, "\n## Against `{control}`, pairing trials by number\n");
        let number = |t: &Trial| t.tag.rsplit_once('-').and_then(|(_, n)| n.parse::<u32>().ok());
        for name in order.iter().skip(1) {
            let mut saved = Vec::new();
            let mut median_change = Vec::new();
            for c in &by[control] {
                let Some(v) = by[name].iter().find(|t| number(t) == number(c)) else { continue };
                if let (Some(a), Some(b)) = (&c.stats, &v.stats) {
                    if let (Some(pa), Some(pb)) = (a.preparing_ms, b.preparing_ms) {
                        saved.push(pa - pb);
                    }
                    median_change.push(a.median_ms - b.median_ms);
                }
            }
            let fmt = |v: &[f64]| v.iter().map(|x| format!("{x:+.1}")).collect::<Vec<_>>().join(", ");
            let holds = !saved.is_empty() && saved.len() >= 3 && saved.iter().all(|&x| x >= 5.0);
            let _ = writeln!(
                md,
                "- `{name}`: preparing saved per pair {} ms; median frame saved per pair {} ms. {}",
                if saved.is_empty() { "—".into() } else { fmt(&saved) },
                if median_change.is_empty() { "—".into() } else { fmt(&median_change) },
                if holds {
                    "A repeatable 5 ms CPU submission saving in every pair."
                } else if saved.len() < 3 {
                    "Fewer than three pairs: not enough to decide."
                } else {
                    "Not a repeatable 5 ms saving: keep only if pacing improves in every pair."
                }
            );
        }
    }
    md
}

/// The command: writes `<folder>/summary.md`; its path, or why not.
pub fn run(folder: &Path, entry: f64) -> Result<std::path::PathBuf, String> {
    let header = std::fs::read_to_string(folder.join("set.json")).map(|j| format!("```json\n{}\n```", j.trim())).unwrap_or_default();
    let trials = trials(folder, entry);
    if trials.is_empty() {
        return Err(format!("no trial CSVs in {}", folder.display()));
    }
    let out = folder.join("summary.md");
    std::fs::write(&out, render(&trials, entry, &header)).map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv(ms: f64, n: usize) -> String {
        let mut s = String::from("frame,elapsed_ms,frame_ms,draws,title_frame\n");
        let mut t = 0.0;
        for i in 0..n {
            t += ms;
            s.push_str(&format!("{},{t:.3},{ms:.3},4000,{}\n", i + 1, i + 1));
        }
        s
    }

    fn log(preparing: f64) -> String {
        format!(
            "x INFO victory_gpu::host: 30.0 fps, 33.0 ms/frame ({preparing:.1} preparing: copies 1.0 ms 1.0 MB, textures 1.0 ms 1.0 MB; 20.0 on the GPU; 1.0 copying back 1.0 MB), 4000 draws/frame, dropped 0 draws or dispatches (0 being made)\n"
        )
    }

    #[test]
    fn a_set_of_trials_is_summarised_and_paired() {
        let dir = std::env::temp_dir().join(format!("vireon-summary-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for t in 1..=3 {
            std::fs::write(dir.join(format!("control-{t}.csv")), csv(33.0, 3000)).unwrap();
            std::fs::write(dir.join(format!("control-{t}.log")), log(28.0)).unwrap();
            std::fs::write(dir.join(format!("exact-{t}.csv")), csv(28.0, 3000)).unwrap();
            std::fs::write(dir.join(format!("exact-{t}.log")), log(21.5)).unwrap();
        }
        std::fs::write(dir.join("warmup.csv"), csv(50.0, 100)).unwrap();
        let out = run(&dir, 10.0).unwrap();
        let md = std::fs::read_to_string(out).unwrap();
        assert!(md.contains("| control-1 |") && md.contains("| exact-3 |") && !md.contains("warmup"));
        assert!(md.contains("A repeatable 5 ms CPU submission saving in every pair."), "{md}");
        assert!(md.contains("preparing saved per pair +6.5, +6.5, +6.5 ms"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
