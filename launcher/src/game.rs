//! Starting the title without a console window: `victory.exe` runs with its output piped to
//! the launcher, which shows a loading screen from what it prints and hands over to the game
//! at its first presented frame.
//!
//! Without a terminal, `victory play` does not ask its download questions; it runs without
//! DLSS rather than wait for an answer no one can give (`apps/victory/src/play.rs`,
//! `offer_dlss`). So before the game the launcher fetches what the chosen settings need with
//! the runtime's own commands (`victory get-dlss`, `victory get-fsr`), each shown on the
//! loading screen. Microsoft's D3D12 runtime, where Windows 10 needs it, the runtime fetches
//! by itself in that case.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui;

use crate::runs::Run;
use crate::settings::Settings;

/// What the loading screen shows.
#[derive(Clone, Debug)]
pub struct Loading {
    pub stage: String,
    /// 0..1 when a step says how far it is ("123 of 4567").
    pub progress: Option<f32>,
    /// The last lines printed, without colour codes.
    pub lines: VecDeque<String>,
    pub since: Instant,
    /// The first frame is on the screen: the game has taken over.
    pub shown: bool,
    /// The play log `victory play` named ("Log: ...").
    pub log: Option<PathBuf>,
}

impl Loading {
    fn new(stage: &str) -> Self {
        Loading { stage: stage.into(), progress: None, lines: VecDeque::new(), since: Instant::now(), shown: false, log: None }
    }
}

#[derive(Default)]
pub struct Status {
    /// The process running now (a download or the game) and when the start began.
    pub running: Option<(u32, u64)>,
    /// A start is under way (downloads, the game, until its output closes).
    pub busy: bool,
    pub loading: Option<Loading>,
    pub finished: Vec<Run>,
    pub error: Option<String>,
}

/// What a line of the runtime's output tells the loading screen.
#[derive(Debug, PartialEq)]
pub enum Said {
    Stage(&'static str),
    Progress(f32),
    Log(PathBuf),
    FirstFrame,
    Nothing,
}

/// The line without ANSI colour codes and trailing whitespace.
pub fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out.trim_end().to_owned()
}

/// "123 of 4567" anywhere in the line, as a fraction.
fn fraction(line: &str) -> Option<f32> {
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || c == ',' || c == ':').filter(|w| !w.is_empty()).collect();
    words.windows(3).find_map(|w| {
        let (a, b) = (w[0].parse::<f32>().ok()?, w[2].parse::<f32>().ok()?);
        (w[1] == "of" && b > 0.0 && a <= b).then_some(a / b)
    })
}

pub fn classify(line: &str) -> Said {
    let l = line.to_ascii_lowercase();
    if l.contains("first frame presented") {
        return Said::FirstFrame;
    }
    if let Some(path) = line.strip_prefix("Log: ") {
        return Said::Log(PathBuf::from(path.trim()));
    }
    if let Some(f) = fraction(line).filter(|_| l.contains("library") || l.contains(" s") || l.contains("shader")) {
        return Said::Progress(f);
    }
    let stage = if l.contains("preloading shaders") || l.contains("translates and builds every shader") || l.contains("every shader") {
        "Building shaders (first start of this version: once)"
    } else if l.contains("pipeline library") || l.contains("into the pipeline library") {
        "Building the pipeline library"
    } else if l.contains("d3d12") && (l.contains("download") || l.contains("nuget")) {
        "Fetching Microsoft's Direct3D 12 runtime (once)"
    } else if l.contains("starting the game") || l.contains("the title starts") || l.contains("mapping the title") {
        "Starting the game"
    } else if l.contains("shader cache") && l.contains("clear") {
        "Clearing the shader cache"
    } else {
        return Said::Nothing;
    };
    Said::Stage(stage)
}

fn feed(status: &Arc<Mutex<Status>>, line: &str, repaint: &Option<egui::Context>) {
    let line = plain(line);
    if line.is_empty() {
        return;
    }
    let mut st = status.lock().unwrap_or_else(|e| e.into_inner());
    let mut wake = false;
    if let Some(l) = st.loading.as_mut() {
        match classify(&line) {
            Said::Stage(s) => {
                l.stage = s.into();
                l.progress = None;
            }
            Said::Progress(f) => l.progress = Some(f),
            Said::Log(p) => l.log = Some(p),
            Said::FirstFrame => {
                l.shown = true;
                l.stage = "Running".into();
                wake = true;
            }
            Said::Nothing => {}
        }
        if l.lines.len() >= 400 {
            l.lines.pop_front();
        }
        l.lines.push_back(line);
    }
    drop(st);
    // Only the hand-over to the game wakes the window now: the loading screen
    // repaints on its own clock, and a minimised launcher once a second, so a
    // busy runtime's output costs no repaint per line.
    if wake && let Some(ctx) = repaint {
        ctx.request_repaint();
    }
}

fn set_stage(status: &Arc<Mutex<Status>>, stage: &str) {
    if let Some(l) = status.lock().unwrap_or_else(|e| e.into_inner()).loading.as_mut() {
        l.stage = stage.into();
        l.progress = None;
    }
}

/// Runs `cmd` with no window and its output fed to the loading screen; its exit code once
/// every holder of its output has closed it (a process it started and handed its output to
/// counts as part of it).
fn run_piped(mut cmd: Command, priority: u32, status: &Arc<Mutex<Status>>, repaint: &Option<egui::Context>, started: u64) -> Result<Option<i32>, String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(priority | CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = priority;
    let mut child = cmd.spawn().map_err(|e| format!("starting {:?}: {e}", cmd.get_program()))?;
    status.lock().unwrap_or_else(|e| e.into_inner()).running = Some((child.id(), started));
    let pump = |stream: Option<Box<dyn Read + Send>>| {
        let (status, repaint) = (status.clone(), repaint.clone());
        std::thread::spawn(move || {
            let Some(stream) = stream else { return };
            for line in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
                feed(&status, &String::from_utf8_lossy(&line), &repaint);
            }
        })
    };
    let out = pump(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = pump(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let code = child.wait().ok().and_then(|c| c.code());
    let _ = out.join();
    let _ = err.join();
    Ok(code)
}

/// NVIDIA's Streamline files where `victory get-dlss` puts them.
fn has_dlss_files(home: &Path) -> bool {
    home.join("nvidia-sdk").join("Streamline").join("bin").join("x64").join("sl.interposer.dll").is_file()
}

/// AMD's FSR 3 files where `victory get-fsr` puts them.
fn has_fsr_files(home: &Path) -> bool {
    let dir = home.join("amd-fidelityfx");
    ["amd_fidelityfx_loader_dx12.dll", "amd_fidelityfx_framegeneration_dx12.dll"].iter().all(|f| dir.join(f).is_file())
}

/// Starts the title with the loading screen: writes the menu keys, fetches what the settings
/// need, starts `victory.exe play`, and when its output closes reads the log into a [`Run`].
pub fn start(
    s: &Settings,
    hw: &crate::hardware::Hardware,
    status: Arc<Mutex<Status>>,
    repaint: Option<egui::Context>,
) -> Result<(), String> {
    let runtime = crate::find_runtime(s).ok_or("victory.exe not found")?;
    if let Some(p) = s.problems(Some(&runtime)).first() {
        return Err(p.clone());
    }
    if status.lock().unwrap_or_else(|e| e.into_inner()).busy {
        return Err("The game is already starting or running.".into());
    }
    let home = crate::victory_home(s);
    if s.override_menu
        && let Some(home) = &home
    {
        let file = home.join("victory-settings.txt");
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let _ = std::fs::create_dir_all(home);
        std::fs::write(&file, crate::settings::merge_menu(&text, &s.menu_keys()))
            .map_err(|e| format!("writing {}: {e}", file.display()))?;
    }
    let env = |cmd: &mut Command| {
        if !s.home.trim().is_empty() {
            cmd.env("VICTORY_HOME", s.home.trim());
        }
        if !s.cache_dir.trim().is_empty() {
            cmd.env("VICTORY_CACHE_DIR", s.cache_dir.trim());
        }
    };
    // Downloads the settings need, which a start without a console would skip.
    let mut fetch: Vec<(&'static str, Command)> = Vec::new();
    let wants_dlss = s.dlss != "off" && hw.dlss();
    if let Some(home) = &home {
        if wants_dlss && !has_dlss_files(home) {
            let mut c = Command::new(&runtime);
            c.arg("get-dlss");
            env(&mut c);
            fetch.push(("Downloading NVIDIA's DLSS files from NVIDIA's GitHub (about 70 MB, once)", c));
        }
        if wants_dlss && (2..=6).contains(&s.framegen) && !hw.dlss_framegen() && !has_fsr_files(home) {
            let mut c = Command::new(&runtime);
            c.arg("get-fsr");
            env(&mut c);
            fetch.push(("Downloading AMD's FSR 3 files from AMD's GitHub (about 30 MB, once)", c));
        }
    }
    let mut game = Command::new(&runtime);
    game.args(s.args()).current_dir(s.game_dir.trim());
    env(&mut game);
    // Every present of the run, for exact percentiles (`VICTORY_BENCH_CSV`; the runtime
    // never overwrites a file, so each start has its own).
    // Through `--set`: `victory play` clears every other VICTORY_ variable of
    // the environment it is started with, so these never reached it before.
    // Absolute paths of their own (the runtime never overwrites a file).
    static STARTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let stem = format!("run-{}-{}-{}", crate::now(), std::process::id(), STARTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let frames_dir = crate::own_dir().join("frames");
    let _ = std::fs::create_dir_all(&frames_dir);
    let frames_dir = std::fs::canonicalize(&frames_dir).unwrap_or(frames_dir);
    let csv = frames_dir.join(format!("{stem}.csv"));
    let gpu_csv = frames_dir.join(format!("{stem}-gpu.csv"));
    game.arg("--set").arg(format!("VICTORY_BENCH_CSV={}", csv.display()));
    game.arg("--set").arg(format!("VICTORY_GPU_CSV={}", gpu_csv.display()));
    let priority = s.priority.creation_flag();
    let started = crate::now();
    let mut run = Run {
        started,
        label: s.run_label.trim().to_owned(),
        preset: s.preset.label().to_owned(),
        summary: s.summary(),
        switches: s.switches().into_iter().map(|(k, v)| format!("{k}={v}")).collect(),
        framegen: (2..=6).contains(&s.framegen),
        log: String::new(),
        stats: None,
        note: String::new(),
        csv: csv.to_string_lossy().into_owned(),
        crash: String::new(),
        route: None,
        gpu_csv: gpu_csv.to_string_lossy().into_owned(),
    };
    let skip = s.skip_seconds;
    {
        let mut st = status.lock().unwrap_or_else(|e| e.into_inner());
        st.busy = true;
        st.loading = Some(Loading::new("Starting VIctory"));
    }
    std::thread::Builder::new()
        .name("vireon-game".into())
        .spawn(move || {
            for (stage, cmd) in fetch {
                set_stage(&status, stage);
                if let Ok(Some(c)) = run_piped(cmd, 0x20, &status, &repaint, started)
                    && c != 0
                {
                    feed(&status, &format!("(that download ended with code {c}; the game starts without it)"), &repaint);
                }
            }
            set_stage(&status, "Starting VIctory");
            let code = run_piped(game, priority, &status, &repaint, started);
            let named = status.lock().unwrap_or_else(|e| e.into_inner()).loading.as_ref().and_then(|l| l.log.clone());
            if let Some(log) = named.filter(|p| p.is_file()).or_else(|| home.as_deref().and_then(|h| crate::newest_log(h, started))) {
                run.stats = crate::read_stats(&log, skip);
                run.log = log.to_string_lossy().into_owned();
            }
            // The CSV is this run's only if it was made after the start (its name is
            // new, and the runtime makes it new): else it is not used.
            let ours = std::fs::metadata(&run.csv)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|t| t.as_secs() + 5 >= started);
            match ours.then(|| crate::read_csv_stats(&run, skip)).flatten() {
                Some(st) => run.stats = Some(st),
                None => {
                    run.csv.clear();
                    run.note = "no per-frame CSV from this run: numbers from the log's per-second lines".into();
                }
            }
            if let Ok(bytes) = std::fs::read(&run.log) {
                run.crash = crate::runs::crash_of(&String::from_utf8_lossy(&bytes)).unwrap_or_default();
            }
            run.note = match (&code, &run.stats) {
                _ if !run.crash.is_empty() => run.crash.clone(),
                (Ok(Some(0)), Some(_)) => String::new(),
                (Ok(Some(0)), None) => "no frame lines (too short, or all inside the skipped start)".into(),
                (Ok(Some(c)), _) => format!("exit code {c:#x}"),
                (Ok(None), _) => "ended without an exit code".into(),
                (Err(e), _) => e.clone(),
            };
            let mut st = status.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = &code {
                st.error = Some(e.clone());
            } else {
                st.finished.push(run);
            }
            st.running = None;
            st.busy = false;
            st.loading = None;
            drop(st);
            if let Some(ctx) = repaint {
                ctx.request_repaint();
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Stops the start: the process running now and what it started.
pub fn stop(status: &Arc<Mutex<Status>>) {
    let pid = status.lock().unwrap_or_else(|e| e.into_inner()).running.map(|r| r.0);
    if let Some(pid) = pid {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).creation_flags(0x0800_0000).status();
        }
        #[cfg(not(windows))]
        let _ = Command::new("kill").arg(pid.to_string()).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_codes_go() {
        assert_eq!(plain("\u{1b}[32m INFO\u{1b}[0m victory: first frame presented  \r"), " INFO victory: first frame presented");
    }

    #[test]
    fn lines_say_what_they_should() {
        assert_eq!(classify("2026-12-01T10:00:00Z  INFO victory_gpu::host: first frame presented ms=12000"), Said::FirstFrame);
        assert_eq!(classify("Log: C:\\Users\\x\\AppData\\Local\\victory\\logs\\victory-nvidia-play-1.log"), Said::Log(PathBuf::from("C:\\Users\\x\\AppData\\Local\\victory\\logs\\victory-nvidia-play-1.log")));
        assert_eq!(classify("1234 of 5678, 81 s"), Said::Progress(1234.0 / 5678.0));
        assert_eq!(classify("300 of 600 in the library, 12 s"), Said::Progress(0.5));
        assert!(matches!(classify("Preloading shaders: every shader of the title is translated"), Said::Stage(_)));
        assert!(matches!(classify("Shaders preloaded in 3.2 min. Starting the game."), Said::Stage("Starting the game")));
        assert_eq!(classify("something else entirely"), Said::Nothing);
        // A count that is not progress.
        assert_eq!(classify("2 of the 3 options"), Said::Nothing);
    }
}
