//! VIREON: a desktop launcher for the VIctory runtime (`victory.exe play`).
//!
//! It chooses the same things the F1 menu and the command line do, turns the runtime's
//! existing memory and pacing experiments on in named sets, and keeps the numbers of every
//! run (read from the runtime's own play log) so that two settings can be compared on the
//! same machine, scene and driver. It contains no game files and changes no game files: the
//! only file outside its own folder it writes is the F1 menu's `victory-settings.txt`, the
//! keys the menu itself would write, and only with "Launcher overrides F1 menu" on.
//!
//! `vireon --start` opens the window and starts the title with the saved settings at once
//! (the desktop shortcut "VIREON Play"); `vireon --play` starts it without a window at all.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod game;
mod hardware;
mod runs;
mod settings;
mod summary;
mod theme;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, RichText};

use game::Status;
use runs::{Run, Stats};
use settings::{Console, EXPERIMENTS, Preset, Priority, Res, Settings};
use theme::C;

const PLAY_LOG_PREFIX: &str = "victory-nvidia-play-";

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Where the launcher keeps its own files.
fn own_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("vireon")
}

fn load<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    std::fs::read_to_string(own_dir().join(name)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save<T: serde::Serialize>(name: &str, value: &T) {
    let dir = own_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(value) {
        let tmp = dir.join(format!("{name}.tmp"));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, dir.join(name));
        }
    }
}

/// The runtime's home (`VICTORY_HOME`, else `%LOCALAPPDATA%\victory`), as `victory play` finds it.
fn victory_home(s: &Settings) -> Option<PathBuf> {
    if !s.home.trim().is_empty() {
        return Some(PathBuf::from(s.home.trim()));
    }
    if let Some(h) = std::env::var_os("VICTORY_HOME") {
        return Some(PathBuf::from(h));
    }
    std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join("victory"))
}

/// `victory.exe`: the one chosen, else beside the launcher, else in the game folder.
fn find_runtime(s: &Settings) -> Option<PathBuf> {
    let chosen = s.runtime.trim();
    if !chosen.is_empty() {
        return Path::new(chosen).is_file().then(|| PathBuf::from(chosen));
    }
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("victory.exe")));
    let in_game = (!s.game_dir.trim().is_empty()).then(|| Path::new(s.game_dir.trim()).join("victory.exe"));
    [beside, in_game].into_iter().flatten().find(|p| p.is_file())
}

/// The newest play log written since `since` (seconds since 1970).
fn newest_log(home: &Path, since: u64) -> Option<PathBuf> {
    let logs = home.join("logs");
    std::fs::read_dir(logs)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(PLAY_LOG_PREFIX))
        .filter_map(|e| {
            let at = e.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
            (at + 5 >= since).then(|| (at, e.path()))
        })
        .max_by_key(|(at, _)| *at)
        .map(|(_, p)| p)
}

/// A run's numbers from its per-frame CSV over its route, with the log's frame-account lines
/// and the GPU timing CSV beside them. `entry`: the route's first seconds, counted apart.
fn read_csv_stats(run: &Run, entry: u32) -> Option<Stats> {
    let text = std::fs::read_to_string(&run.csv).ok()?;
    let log = std::fs::read(&run.log).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    let gpu = std::fs::read_to_string(&run.gpu_csv).ok();
    runs::analyse_csv(&text, f64::from(entry), log.as_deref(), run.route, gpu.as_deref())
}

fn read_stats(log: &Path, skip: u32) -> Option<Stats> {
    let bytes = std::fs::read(log).ok()?;
    runs::analyse(&String::from_utf8_lossy(&bytes), f64::from(skip))
}

/// `YYYY-MM-DD HH:MM` UTC.
fn when(secs: u64) -> String {
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}", rest / 3600, rest % 3600 / 60)
}

#[cfg(windows)]
fn make_shortcuts() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().unwrap_or(Path::new("."));
    let q = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$d=[Environment]::GetFolderPath('Desktop'); $w=New-Object -ComObject WScript.Shell; \
         foreach($n in @(@('VIREON',''),@('VIREON Play','--start'))){{ $s=$w.CreateShortcut((Join-Path $d ($n[0]+'.lnk'))); \
         $s.TargetPath='{exe}'; $s.Arguments=$n[1]; $s.WorkingDirectory='{dir}'; $s.Save() }}",
        exe = q(&exe),
        dir = q(dir)
    );
    let ok = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .status()
        .map_err(|e| e.to_string())?
        .success();
    if ok { Ok(()) } else { Err("PowerShell could not write the shortcuts".into()) }
}

#[cfg(not(windows))]
fn make_shortcuts() -> Result<(), String> {
    Err("desktop shortcuts are made on Windows".into())
}

fn open_folder(p: &Path) {
    let _ = std::fs::create_dir_all(p);
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer.exe").arg(p).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

#[cfg(windows)]
fn pick_folder() -> Option<String> {
    rfd::FileDialog::new().pick_folder().map(|p| p.to_string_lossy().into_owned())
}
#[cfg(not(windows))]
fn pick_folder() -> Option<String> {
    None
}
#[cfg(windows)]
fn pick_file(name: &str, ext: &[&str]) -> Option<String> {
    rfd::FileDialog::new().add_filter(name, ext).pick_file().map(|p| p.to_string_lossy().into_owned())
}
#[cfg(not(windows))]
fn pick_file(_: &str, _: &[&str]) -> Option<String> {
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Play,
    Results,
    Advanced,
}

struct App {
    hw: hardware::Hardware,
    s: Settings,
    saved: Settings,
    runs: Vec<Run>,
    tab: Tab,
    status: Arc<Mutex<Status>>,
    message: Option<(String, bool)>,
    compare: (Option<usize>, Option<usize>),
    log_path: String,
    /// The launcher minimised itself while the game runs.
    minimised: bool,
    start_now: bool,
    /// The last crashed run's log, and whether it ran the Series S profile (read once).
    crash_console: Option<(String, bool)>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let hw = hardware::detect();
        let first_run = !own_dir().join("launcher.json").is_file();
        let mut s: Settings = load("launcher.json");
        if first_run {
            // The first start begins from what suits this PC.
            s.apply(&hw);
        }
        let runs: Vec<Run> = load("runs.json");
        // `--tab=results|advanced` opens on that tab (for screenshots and shortcuts).
        let tab = match std::env::args().find_map(|a| a.strip_prefix("--tab=").map(str::to_owned)).as_deref() {
            Some("results") => Tab::Results,
            Some("advanced") => Tab::Advanced,
            _ => Tab::Play,
        };
        App {
            hw,
            saved: s.clone(),
            s,
            runs,
            tab,
            status: Arc::default(),
            message: None,
            compare: (None, None),
            log_path: String::new(),
            minimised: false,
            start_now: std::env::args().any(|a| a == "--start"),
            crash_console: None,
        }
    }

    fn say(&mut self, text: impl Into<String>, good: bool) {
        self.message = Some((text.into(), good));
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            theme::logo(ui, 58.0);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(6.0);
                theme::wordmark(ui, 30.0);
                theme::tagline(ui, 10.5);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let running = self.status.lock().unwrap_or_else(|e| e.into_inner()).running;
                match running {
                    Some((pid, since)) => theme::chip(ui, &format!("RUNNING  pid {pid}  {}s", now().saturating_sub(since)), C::GOOD),
                    None => {
                        let runtime = find_runtime(&self.s);
                        if self.s.problems(runtime.as_deref()).is_empty() {
                            theme::chip(ui, "READY", C::CYAN)
                        } else {
                            theme::chip(ui, "SET UP", C::WARN)
                        }
                    }
                }
            });
        });
        ui.add_space(2.0);
        ui.label(
            RichText::new("Runs your own copy of the title through VIctory. No game files are included or changed.")
                .size(11.5)
                .color(C::DIM),
        );
        ui.add_space(6.0);
        theme::accent_rule(ui);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (tab, name) in [(Tab::Play, "PLAY"), (Tab::Results, "RESULTS"), (Tab::Advanced, "ADVANCED")] {
                if theme::tab(ui, name, self.tab == tab).clicked() {
                    self.tab = tab;
                }
            }
        });
    }

    /// The loading screen: the runtime's stage and progress, read from its output.
    fn loading_view(&mut self, ui: &mut egui::Ui, l: &game::Loading) {
        const TIPS: [&str; 6] = [
            "The first start of a new version builds every shader once. Later starts are quick.",
            "Memory boost copies back only the 4 KiB that changed, not the 64 KiB around it.",
            "Press F1 in game for the settings menu.",
            "After you quit, RESULTS shows this run's real frame rate and stutters.",
            "Judge speed with frame generation off: it adds shown frames, not real ones.",
            "Max FPS uses the Series S profile: the lightest picture the game knows.",
        ];
        let t = ui.input(|i| i.time);
        let elapsed = l.since.elapsed().as_secs();
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.16).max(24.0));
            theme::loading_mark(ui, 110.0, t);
            ui.add_space(14.0);
            theme::wordmark(ui, 40.0);
            ui.add_space(2.0);
            theme::tagline(ui, 12.0);
            ui.add_space(28.0);
            ui.label(RichText::new(&l.stage).size(18.0).color(C::CYAN));
            ui.add_space(10.0);
            theme::progress_bar(ui, 440.0, l.progress, t);
            ui.add_space(6.0);
            let pct = l.progress.map_or(String::new(), |p| format!("{:.0}%  ·  ", p * 100.0));
            ui.label(RichText::new(format!("{pct}{}:{:02}", elapsed / 60, elapsed % 60)).size(12.0).color(C::DIM));
            ui.add_space(26.0);
            let tip = TIPS[(elapsed / 8) as usize % TIPS.len()];
            ui.label(RichText::new(tip).size(13.0).color(C::TEXT_SOFT));
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                let w = 2.0 * 110.0 + 8.0;
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                if theme::wide_button(ui, "Stop").clicked() {
                    game::stop(&self.status);
                }
                if theme::wide_button(ui, "Logs").clicked()
                    && let Some(h) = victory_home(&self.s)
                {
                    open_folder(&h.join("logs"));
                }
            });
        });
        ui.add_space(12.0);
        egui::CollapsingHeader::new(RichText::new("Details").size(12.0).color(C::DIM)).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(180.0).stick_to_bottom(true).show(ui, |ui| {
                for line in l.lines.iter().rev().take(60).rev() {
                    ui.label(RichText::new(line).monospace().size(11.0).color(C::DIM));
                }
            });
        });
    }

    /// After a run that ended in a GPU crash: what it had on, and the next set to try.
    fn crash_card(&mut self, ui: &mut egui::Ui) {
        let Some(last) = self.runs.last() else { return };
        if last.crash.is_empty() || last.crash.ends_with("(bisect step taken)") {
            return;
        }
        let on = settings::experiments_in(&last.switches);
        let next = settings::bisect_next(&on);
        let (crash, count) = (last.crash.clone(), on.len());
        // A Series S run: the console first (every Series S run on the RTX 3080 hung, with or
        // without the high-risk switches; the Series X run did not). Cached per log.
        let series_s = {
            if self.crash_console.as_ref().is_none_or(|(log, _)| *log != last.log) {
                self.crash_console = Some((last.log.clone(), runs::series_s_log(&last.log)));
            }
            self.crash_console.as_ref().is_some_and(|(_, s)| *s)
        };
        let mut retry = false;
        let mut plain = false;
        let mut to_x = false;
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::chip(ui, "LAST RUN CRASHED", C::BAD);
                ui.label(RichText::new(&crash).strong().color(C::TEXT));
            });
            if series_s {
                ui.label(
                    RichText::new(
                        "It ran the Series S profile. Every Series S run on an RTX 3080 so far hung the card \
                         within 18 s of the world, with or without the high-risk switches; the Series X run did \
                         not. Next: Series X with a 1080p scene and DLSS performance, without the high-risk ones.",
                    )
                    .size(12.0)
                    .color(C::TEXT_SOFT),
                );
                ui.label(
                    RichText::new(format!(
                        "To test Series S itself: ADVANCED, the diagnostic \"Series S: leave out its three extra passes\" ({}).",
                        settings::SERIES_S_PASSES.join(", ")
                    ))
                    .size(11.0)
                    .color(C::DIM),
                );
                to_x = ui.add(theme::accent_button("Switch to Series X")).clicked();
            }
            let names: Vec<&str> = on.iter().map(|e| e.title).collect();
            ui.label(
                RichText::new(format!("It had {count} experiment{} on: {}.", if count == 1 { "" } else { "s" }, names.join(", ")))
                    .size(12.0)
                    .color(C::TEXT_SOFT),
            );
            let high: Vec<&str> = on.iter().filter(|e| e.risk == settings::Risk::High).map(|e| e.title).collect();
            ui.label(
                RichText::new(if high.is_empty() {
                    format!("Next: the {} least risky of them, to find which one it was.", next.len())
                } else {
                    format!("Next: everything but the high-risk ones ({}), the likeliest cause.", high.join(", "))
                })
                .size(12.0)
                .color(C::TEXT_SOFT),
            );
            ui.horizontal(|ui| {
                retry = ui.add(theme::accent_button("Try the next set")).clicked();
                plain = theme::small_button(ui, "No experiments").clicked();
            });
        });
        if to_x {
            self.s.console = Console::SeriesX;
            self.s.res = Res::Up1080To1440;
            if self.s.dlss == "dlaa" || self.s.dlss == "quality" || self.s.dlss == "balanced" {
                self.s.dlss = "performance".into();
            }
            self.s.preset = Preset::Custom;
            self.s.custom = on.iter().filter(|e| e.risk != settings::Risk::High).map(|e| e.id.to_owned()).collect();
        }
        if retry || plain || to_x {
            if !to_x {
                self.s.preset = Preset::Custom;
                self.s.custom = if plain { Vec::new() } else { next.iter().map(|id| (*id).to_owned()).collect() };
            }
            if let Some(r) = self.runs.last_mut() {
                // Asked once: the card goes until the next crash.
                r.crash = format!("{} (bisect step taken)", r.crash);
            }
            save("runs.json", &self.runs);
            self.say("Set for the next run: press PLAY.", true);
        }
        ui.add_space(8.0);
    }

    /// The one screen most players need: the game, this PC, a goal, two switches, PLAY.
    fn simple_tab(&mut self, ui: &mut egui::Ui) {
        self.crash_card(ui);
        theme::section(ui, "GAME");
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 100.0).max(160.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.s.game_dir)
                        .hint_text("the folder with game_scarlett_master.exe (your own dump)")
                        .desired_width(w),
                );
                if theme::small_button(ui, "Change…").clicked()
                    && let Some(p) = pick_folder()
                {
                    self.s.game_dir = p;
                }
            });
            let game_ok = self.s.game_exe().is_file();
            let runtime = find_runtime(&self.s);
            ui.horizontal_wrapped(|ui| {
                theme::chip(ui, if game_ok { "GAME FOUND" } else { "NO GAME YET" }, if game_ok { C::GOOD } else { C::WARN });
                match &runtime {
                    Some(p) => {
                        theme::chip(ui, "VICTORY.EXE FOUND", C::GOOD).on_hover_text(p.to_string_lossy());
                    }
                    None => {
                        theme::chip(ui, "VICTORY.EXE MISSING", C::WARN)
                            .on_hover_text("Put victory.exe beside VIREON or in the game folder, or choose it in ADVANCED.");
                    }
                }
            });
        });
        ui.add_space(8.0);
        theme::section(ui, "THIS PC");
        let hw = self.hw.clone();
        let applied = self.s.is_applied(&hw);
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(hw.summary()).color(C::TEXT));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .add(theme::accent_button("Recommended settings"))
                    .on_hover_text("Picks the scene size, DLSS, frame generation and memory fixes for this PC and goal")
                    .clicked()
                {
                    self.s.boost = true;
                    self.s.apply(&hw);
                    self.say("Recommended settings for this PC applied.", true);
                }
                if applied {
                    theme::chip(ui, "IN USE", C::GOOD);
                } else {
                    theme::chip(ui, "CHANGED IN ADVANCED", C::WARN);
                }
            });
            egui::CollapsingHeader::new(RichText::new("Why these settings").size(12.0).color(C::DIM)).show(ui, |ui| {
                for r in Settings::reasons(&hw) {
                    ui.label(RichText::new(format!("•  {r}")).size(12.0).color(C::TEXT_SOFT));
                }
            });
        });
        ui.add_space(8.0);
        theme::section(ui, "GOAL");
        ui.horizontal_wrapped(|ui| {
            for g in settings::Goal::ALL {
                if theme::preset_card(ui, g.label(), g.blurb(), self.s.goal == g).clicked() {
                    self.s.goal = g;
                    self.s.apply(&hw);
                }
            }
        });
        ui.add_space(8.0);
        theme::card(ui, |ui| {
            let boost = ui.checkbox(
                &mut self.s.boost,
                RichText::new("Memory boost (NEXUS)").strong().color(C::TEXT),
            );
            ui.label(
                RichText::new(
                    "Fixes for the CPU-GPU memory bottleneck: copy back only the changed 4 KiB, wait only for the \
                     GPU work that matters, shorter shader waits, refused shaders remembered. New in VIREON and \
                     not yet run in the game; if the picture breaks, turn it off.",
                )
                .size(12.0)
                .color(C::TEXT_SOFT),
            );
            ui.add_space(6.0);
            let fg_ok = hw.dlss();
            let fg = ui.add_enabled(
                fg_ok,
                egui::Checkbox::new(&mut self.s.framegen_on, RichText::new("Frame generation (2x)").strong().color(C::TEXT)),
            );
            ui.label(
                RichText::new(if !fg_ok {
                    "Needs an NVIDIA RTX card (DLSS)."
                } else if hw.dlss_framegen() {
                    "DLSS frame generation. Doubles shown frames, not real ones; adds latency."
                } else {
                    "FSR 3 frame generation on this card. Doubles shown frames, not real ones; adds latency."
                })
                .size(12.0)
                .color(C::TEXT_SOFT),
            );
            if boost.changed() || fg.changed() {
                self.s.apply(&hw);
            }
        });
        ui.add_space(6.0);
        let fixes = self.s.experiments_on().len();
        ui.label(
            RichText::new(format!(
                "Starts as: {}  ·  {} memory fix{}",
                self.s.summary(),
                fixes,
                if fixes == 1 { "" } else { "es" }
            ))
            .size(12.0)
            .color(C::DIM),
        );
    }

    fn path_row(ui: &mut egui::Ui, w: f32, label: &str, value: &mut String, hint: &str, file: Option<(&str, &[&str])>) {
        ui.label(RichText::new(label).color(C::DIM));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(w));
            if theme::small_button(ui, "Change…").clicked() {
                let picked = match file {
                    Some((name, ext)) => pick_file(name, ext),
                    None => pick_folder(),
                };
                if let Some(p) = picked {
                    *value = p;
                }
            }
        });
        ui.end_row();
    }

    fn play_tab(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        theme::section(ui, "FILES");
        let w = (ui.available_width() - 130.0 - 18.0 - 100.0).max(160.0);
        egui::Grid::new("files").num_columns(2).spacing([18.0, 10.0]).min_col_width(130.0).show(ui, |ui| {
            Self::path_row(ui, w, "Game folder", &mut s.game_dir, "folder with game_scarlett_master.exe (your own dump)", None);
            Self::path_row(ui, w, "Runtime", &mut s.runtime, "auto: victory.exe beside VIREON or in the game folder", Some(("victory.exe", &["exe"])));
            Self::path_row(ui, w, "Data folder", &mut s.home, "default: %LOCALAPPDATA%\\victory (VICTORY_HOME)", None);
            Self::path_row(ui, w, "Cache folder", &mut s.cache_dir, "default: inside the data folder (VICTORY_CACHE_DIR)", None);
        });
        ui.add_space(8.0);
        theme::section(ui, "PICTURE");
        egui::Grid::new("picture").num_columns(2).spacing([18.0, 10.0]).min_col_width(130.0).show(ui, |ui| {
            let w = ui.available_width();
            ui.label(RichText::new("Console profile").color(C::DIM));
            theme::combo(ui, "console", w, match s.console { Console::SeriesX => "Series X (1440p and up)", Console::SeriesS => "Series S (lighter; hung an RTX 3080)" }, |ui| {
                ui.selectable_value(&mut s.console, Console::SeriesX, "Series X (1440p and up)");
                ui.selectable_value(&mut s.console, Console::SeriesS, "Series S (lighter; hung an RTX 3080)");
            });
            ui.end_row();
            match s.console {
                Console::SeriesX => {
                    ui.label(RichText::new("Resolution").color(C::DIM));
                    theme::combo(ui, "res", w, s.res.label(), |ui| {
                        for r in Res::ALL {
                            ui.selectable_value(&mut s.res, r, r.label());
                        }
                    });
                }
                Console::SeriesS => {
                    ui.label(RichText::new("Scene height").color(C::DIM));
                    let cur = settings::S_HEIGHTS.iter().find(|(h, _)| *h == s.s_height).map_or("720p", |(_, l)| l);
                    theme::combo(ui, "sres", w, cur, |ui| {
                        for (h, l) in settings::S_HEIGHTS {
                            ui.selectable_value(&mut s.s_height, h.to_owned(), l);
                        }
                    });
                }
            }
            ui.end_row();
            ui.label(RichText::new("DLSS").color(C::DIM));
            let cur = settings::DLSS.iter().find(|(k, _)| *k == s.dlss).map_or("?", |(_, l)| l);
            theme::combo(ui, "dlss", w, cur, |ui| {
                for (k, l) in settings::DLSS {
                    ui.selectable_value(&mut s.dlss, k.to_owned(), l);
                }
            });
            ui.end_row();
            ui.label(RichText::new("Frame generation").color(C::DIM));
            let fg = if s.framegen < 2 { "Off".to_owned() } else { format!("{}x", s.framegen) };
            theme::combo(ui, "fg", w, &fg, |ui| {
                ui.selectable_value(&mut s.framegen, 0, "Off");
                for n in 2..=6 {
                    ui.selectable_value(&mut s.framegen, n, format!("{n}x{}", if n > 2 { "  (RTX 50 only)" } else { "" }));
                }
            });
            ui.end_row();
            ui.label(RichText::new("Frame gen type").color(C::DIM));
            let cur = settings::FG_TYPES.iter().find(|(k, _)| *k == s.fg_type).map_or("?", |(_, l)| l);
            theme::combo(ui, "fgt", w, cur, |ui| {
                for (k, l) in settings::FG_TYPES {
                    ui.selectable_value(&mut s.fg_type, k.to_owned(), l);
                }
            });
            ui.end_row();
            ui.label(RichText::new("Frame rate").color(C::DIM));
            let cur = settings::FPS.iter().find(|(f, _)| *f == s.fps).map_or("custom".to_owned(), |(_, l)| (*l).to_owned());
            theme::combo(ui, "fps", w, &cur, |ui| {
                for (f, l) in settings::FPS {
                    ui.selectable_value(&mut s.fps, f, l);
                }
            });
            ui.end_row();
        });
        if s.framegen >= 2 && s.dlss == "off" {
            theme::note(ui, "Frame generation needs DLSS upscaling on; with DLSS off it will be switched off at the start.", C::WARN);
        }
        if s.framegen >= 2 {
            theme::note(ui, "Frame generation adds shown frames, not rendered ones. Compare runs with the same setting, and judge real speed with it off.", C::DIM);
        }
        ui.add_space(8.0);
        theme::section(ui, "PROCESS");
        egui::Grid::new("process").num_columns(2).spacing([18.0, 10.0]).min_col_width(130.0).show(ui, |ui| {
            let w = ui.available_width();
            ui.label(RichText::new("Process priority").color(C::DIM));
            theme::combo(ui, "prio", w, s.priority.label(), |ui| {
                for p in Priority::ALL {
                    ui.selectable_value(&mut s.priority, p, p.label());
                }
            });
            ui.end_row();
            ui.label(RichText::new("Shaders").color(C::DIM));
            ui.checkbox(&mut s.preload, "Preload every shader before the title starts (long, once per version)");
            ui.end_row();
            ui.label(RichText::new("F1 menu").color(C::DIM));
            ui.checkbox(&mut s.override_menu, "Launcher choices override what the F1 menu saved");
            ui.end_row();
            ui.label(RichText::new("Run label").color(C::DIM));
            ui.add(egui::TextEdit::singleline(&mut s.run_label).hint_text("e.g. downtown drive, rain, after driver 6xx").desired_width(w));
            ui.end_row();
        });
    }

    fn memory_tab(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "PRESET");
        ui.label(
            RichText::new(
                "Every switch below is off in the runtime's shipped settings; those marked VIREON are new in this fork and \
                 not yet run in the game. Play the same route with each preset and compare them on the RUNS tab.",
            )
            .color(C::DIM)
            .size(12.0),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for p in Preset::ALL {
                if theme::preset_card(ui, p.label(), p.blurb(), self.s.preset == p).clicked() {
                    if p == Preset::Custom && self.s.preset != Preset::Custom {
                        self.s.custom = self.s.preset.experiments().iter().map(|e| (*e).to_owned()).collect();
                    }
                    self.s.preset = p;
                }
            }
        });
        ui.add_space(10.0);
        theme::section(ui, "EXPERIMENTS");
        let on: Vec<&str> = self.s.experiments_on().iter().map(|e| e.id).collect();
        let custom = self.s.preset == Preset::Custom;
        for e in EXPERIMENTS {
            theme::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut checked = on.contains(&e.id);
                    let resp = ui.add_enabled(custom, egui::Checkbox::new(&mut checked, RichText::new(e.title).strong().color(C::TEXT)));
                    if resp.changed() {
                        self.s.custom.retain(|c| c != e.id);
                        if checked {
                            self.s.custom.push(e.id.to_owned());
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let colour = match e.risk {
                            settings::Risk::Low => C::GOOD,
                            settings::Risk::Medium => C::WARN,
                            settings::Risk::High => C::BAD,
                            settings::Risk::Diagnostic => C::VIOLET,
                        };
                        theme::chip(ui, e.risk.label(), colour);
                    });
                });
                ui.label(RichText::new(e.what).size(12.0).color(C::TEXT_SOFT));
                let sw: Vec<String> = e.switches.iter().map(|(k, v)| format!("{k}={v}")).collect();
                ui.label(RichText::new(format!("{}   ·   {}", sw.join(" "), e.source)).size(10.5).monospace().color(C::DIM));
            });
            ui.add_space(4.0);
        }
        if !custom {
            theme::note(ui, "Choose Custom to pick experiments one by one.", C::DIM);
        }
        ui.add_space(8.0);
        theme::section(ui, "FURTHER SWITCHES");
        ui.label(RichText::new("One VICTORY_NAME=value per line; these win over the preset. # starts a comment.").size(12.0).color(C::DIM));
        ui.add(egui::TextEdit::multiline(&mut self.s.extra).code_editor().desired_rows(4).desired_width(f32::INFINITY));
        for bad in self.s.bad_extra_lines() {
            theme::note(ui, &format!("Ignored (not VICTORY_NAME=value): {bad}"), C::WARN);
        }
        ui.add_space(8.0);
        theme::section(ui, "COMMAND");
        let runtime = find_runtime(&self.s).map_or("victory.exe".to_owned(), |p| p.to_string_lossy().into_owned());
        let mut line = format!("\"{runtime}\" {}", self.s.args().iter().map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a.clone() }).collect::<Vec<_>>().join(" "));
        ui.add(egui::TextEdit::multiline(&mut line).code_editor().desired_rows(3).desired_width(f32::INFINITY).interactive(true));
    }

    fn runs_tab(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "MEASURE");
        ui.horizontal(|ui| {
            ui.label(RichText::new("Count the first").color(C::DIM));
            ui.add(egui::DragValue::new(&mut self.s.skip_seconds).range(0..=600).suffix(" s"));
            ui.label(RichText::new("of each route apart (cold caches, streaming in).").color(C::DIM));
            if theme::small_button(ui, "Re-read all").clicked() {
                for r in &mut self.runs {
                    if !r.log.is_empty() {
                        r.stats = read_stats(Path::new(&r.log), self.s.skip_seconds);
                    }
                    if let Some(st) = read_csv_stats(r, self.s.skip_seconds) {
                        r.stats = Some(st);
                    }
                }
                save("runs.json", &self.runs);
            }
        });
        ui.horizontal(|ui| {
            let w = ui.available_width() - 210.0;
            ui.add(egui::TextEdit::singleline(&mut self.log_path).hint_text("a play log to add (victory-nvidia-play-….log)").desired_width(w.max(120.0)));
            if theme::small_button(ui, "Browse…").clicked()
                && let Some(p) = pick_file("play log", &["log", "txt"])
            {
                self.log_path = p;
            }
            if theme::small_button(ui, "Add log").clicked() {
                let path = PathBuf::from(self.log_path.trim());
                match read_stats(&path, self.s.skip_seconds) {
                    Some(stats) => {
                        let started = path.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(now(), |d| d.as_secs());
                        self.runs.push(Run {
                            started,
                            label: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                            preset: "imported".into(),
                            summary: String::new(),
                            switches: Vec::new(),
                            framegen: false,
                            log: path.to_string_lossy().into_owned(),
                            stats: Some(stats),
                            note: String::new(),
                            csv: String::new(),
                            crash: String::new(),
                            route: None,
                            gpu_csv: String::new(),
                        });
                        save("runs.json", &self.runs);
                        self.say("Log added.", true);
                    }
                    None => self.say("No frame lines found in that file (after the skipped start).", false),
                }
            }
        });
        ui.add_space(8.0);
        theme::section(ui, "HISTORY");
        if self.runs.is_empty() {
            theme::note(ui, "No runs yet. Press PLAY, play a route for a few minutes, quit the game: its numbers appear here.", C::DIM);
            return;
        }
        let mut delete = None;
        egui::Grid::new("runs").striped(true).num_columns(10).spacing([10.0, 6.0]).show(ui, |ui| {
            for h in ["A", "B", "When (UTC)", "Run", "Avg fps", "Median", "p99", "Hitch/min", "Bound", ""] {
                ui.label(RichText::new(h).size(11.0).strong().color(C::DIM));
            }
            ui.end_row();
            for i in (0..self.runs.len()).rev() {
                let r = &self.runs[i];
                ui.radio_value(&mut self.compare.0, Some(i), "");
                ui.radio_value(&mut self.compare.1, Some(i), "");
                ui.label(RichText::new(when(r.started)).size(11.5).color(C::TEXT_SOFT));
                let title = if r.label.is_empty() { r.preset.clone() } else { format!("{} · {}", r.label, r.preset) };
                ui.label(RichText::new(title).strong().color(C::TEXT)).on_hover_text(format!(
                    "{}\n{}\n{}{}",
                    r.summary,
                    r.switches.join("\n"),
                    r.log,
                    if r.note.is_empty() { String::new() } else { format!("\n{}", r.note) }
                ));
                match &r.stats {
                    Some(st) => {
                        let fg = if r.framegen { " FG" } else { "" };
                        ui.label(RichText::new(format!("{:.1}{fg}", st.avg_fps)).strong().color(C::CYAN));
                        ui.label(format!("{:.1} ms", st.median_ms));
                        ui.label(format!("{:.1} ms", st.p99_ms));
                        ui.label(format!("{:.1}", st.hitches_per_min()));
                        ui.label(RichText::new(st.bound()).size(11.5).color(C::TEXT_SOFT));
                    }
                    None => {
                        ui.label(RichText::new("—").color(C::DIM));
                        ui.label("");
                        ui.label("");
                        ui.label("");
                        ui.label(RichText::new(if r.note.is_empty() { "no numbers" } else { r.note.as_str() }).size(11.0).color(C::WARN));
                    }
                }
                if ui.small_button("Remove").on_hover_text("Remove from history").clicked() {
                    delete = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = delete {
            self.runs.remove(i);
            self.compare = (None, None);
            save("runs.json", &self.runs);
        }
        ui.add_space(10.0);
        theme::section(ui, "COMPARE  A  vs  B");
        let pair = match self.compare {
            (Some(a), Some(b)) if a != b && a < self.runs.len() && b < self.runs.len() => Some((a, b)),
            _ => None,
        };
        let Some((a, b)) = pair else {
            theme::note(ui, "Pick a run in column A (the baseline) and another in column B.", C::DIM);
            return;
        };
        let (ra, rb) = (&self.runs[a], &self.runs[b]);
        let (Some(sa), Some(sb)) = (&ra.stats, &rb.stats) else {
            theme::note(ui, "Both runs need numbers.", C::WARN);
            return;
        };
        if ra.framegen != rb.framegen {
            theme::note(ui, "One run has frame generation and the other not: the fps are not comparable.", C::WARN);
        }
        if (sa.seconds.min(sb.seconds)) < 60.0 {
            theme::note(ui, "A run shorter than a minute: run-to-run noise can be bigger than the difference.", C::WARN);
        }
        for (name, r, st) in [("A", ra, sa), ("B", rb, sb)] {
            if !st.complete || !r.crash.is_empty() || st.gpu_incomplete > 0 {
                theme::note(
                    ui,
                    &format!(
                        "{name} is an incomplete capture{}{}{}: its numbers stop where it stopped.",
                        if r.crash.is_empty() { String::new() } else { format!(" ({})", r.crash) },
                        if st.complete { "" } else { "; its frame CSV was cut off" },
                        if st.gpu_incomplete > 0 { format!("; {} timed GPU lists never finished", st.gpu_incomplete) } else { String::new() }
                    ),
                    C::WARN,
                );
            }
        }
        // The route each is measured over, by hand where the found one is wrong.
        let mut reread = None;
        for (name, i) in [("A", a), ("B", b)] {
            let Some(st) = self.runs[i].stats.clone() else { continue };
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{name} route")).color(C::DIM));
                let (mut from, mut to) = self.runs[i].route.unwrap_or((st.route_start_s, st.route_end_s));
                let moved = ui.add(egui::DragValue::new(&mut from).range(0.0..=36000.0).speed(0.5).suffix(" s")).changed()
                    | ui.add(egui::DragValue::new(&mut to).range(0.0..=36000.0).speed(0.5).suffix(" s")).changed();
                if moved && to > from {
                    self.runs[i].route = Some((from, to));
                    reread = Some(i);
                }
                let found = self.runs[i].route.is_none();
                ui.label(RichText::new(if found { "found: the gameplay stretch" } else { "set by hand" }).size(11.0).color(C::DIM));
                if !found && theme::small_button(ui, "Find").clicked() {
                    self.runs[i].route = None;
                    reread = Some(i);
                }
                ui.label(
                    RichText::new(format!(
                        "· {} frames, {} under 500 draws kept; first {} s apart: {} frames, {} over 100 ms",
                        st.frames, st.low_draw_frames, self.s.skip_seconds, st.entry_frames, st.entry_over_100
                    ))
                    .size(11.0)
                    .color(C::DIM),
                );
            });
        }
        if let Some(i) = reread {
            if let Some(st) = read_csv_stats(&self.runs[i], self.s.skip_seconds) {
                self.runs[i].stats = Some(st);
            }
            save("runs.json", &self.runs);
        }
        let (ra, rb) = (&self.runs[a], &self.runs[b]);
        let (Some(sa), Some(sb)) = (&ra.stats, &rb.stats) else { return };
        theme::card(ui, |ui| {
            egui::Grid::new("cmp").num_columns(4).spacing([24.0, 6.0]).show(ui, |ui| {
                for h in ["", "A", "B", "Change"] {
                    ui.label(RichText::new(h).strong().color(C::DIM));
                }
                ui.end_row();
                let rows: [(&str, f64, f64, bool, &str); 10] = [
                    ("Average fps", sa.avg_fps, sb.avg_fps, true, ""),
                    ("Median frame", sa.median_ms, sb.median_ms, false, " ms"),
                    ("p95 frame", sa.p95_ms, sb.p95_ms, false, " ms"),
                    ("p99 frame", sa.p99_ms, sb.p99_ms, false, " ms"),
                    ("Longest frame", sa.longest_ms, sb.longest_ms, false, " ms"),
                    ("Frames > 50 ms / min", sa.hitches_per_min(), sb.hitches_per_min(), false, ""),
                    ("Frames > 100 ms", sa.over_100 as f64, sb.over_100 as f64, false, ""),
                    ("Preparing (CPU)", sa.preparing_ms.unwrap_or(0.0), sb.preparing_ms.unwrap_or(0.0), false, " ms"),
                    ("Card, median frame", sa.gpu_p50_ms.unwrap_or(0.0), sb.gpu_p50_ms.unwrap_or(0.0), false, " ms"),
                    ("Entry: frames > 100 ms", sa.entry_over_100 as f64, sb.entry_over_100 as f64, false, ""),
                ];
                for (name, x, y, up, unit) in rows {
                    ui.label(RichText::new(name).color(C::TEXT_SOFT));
                    ui.label(format!("{x:.1}{unit}"));
                    ui.label(format!("{y:.1}{unit}"));
                    match runs::change(x, y, up) {
                        Some((pct, good)) if pct.abs() >= 0.05 => {
                            ui.label(RichText::new(format!("{pct:+.1}%")).strong().color(if good { C::GOOD } else { C::BAD }))
                        }
                        Some(_) => ui.label(RichText::new("same").color(C::DIM)),
                        None => ui.label(RichText::new("—").color(C::DIM)),
                    };
                    ui.end_row();
                }
            });
        });
        let only_b: Vec<&String> = rb.switches.iter().filter(|s| !ra.switches.contains(s)).collect();
        let only_a: Vec<&String> = ra.switches.iter().filter(|s| !rb.switches.contains(s)).collect();
        if !only_a.is_empty() || !only_b.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(format!(
                "Switches only in A: {}\nSwitches only in B: {}",
                if only_a.is_empty() { "none".into() } else { only_a.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ") },
                if only_b.is_empty() { "none".into() } else { only_b.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ") },
            )).monospace().size(11.0).color(C::DIM));
        }
    }

    fn guide_tab(ui: &mut egui::Ui) {
        let steps: [(&str, &str); 6] = [
            ("1. Baseline", "Preset Shipped, frame generation off. Play one fixed route (same save, same time of day) for 3-5 minutes and quit."),
            ("2. One change", "Switch one preset or one experiment. Play the same route again. Never change two things between A and B."),
            ("3. Repeat", "Do each setting at least twice. If A vs A differs by more than B vs A, the difference is noise."),
            ("4. Read the bound", "'CPU' (the submitting thread) means preparing submissions is the frame: memory and translation work helps. 'GPU' means shader cost: lower DLSS or the scene size."),
            ("5. Watch the picture", "Flicker, black faces, missing objects or stale lighting mean an experiment is wrong for your machine, whatever its fps. Turn it off and note it."),
            ("6. Report", "Keep the play log of any run that crashes or misdraws: Runs → hover a run to see its log path."),
        ];
        theme::section(ui, "HOW TO FIND YOUR FASTEST SAFE SETTINGS");
        for (t, d) in steps {
            theme::card(ui, |ui| {
                ui.label(RichText::new(t).strong().color(C::CYAN));
                ui.label(RichText::new(d).color(C::TEXT_SOFT));
            });
            ui.add_space(4.0);
        }
        ui.add_space(6.0);
        theme::section(ui, "WHAT IS NEXUS?");
        ui.label(RichText::new(
            "The console has one memory that the CPU and GPU share; a PC has two. Most of the runtime's lost time is noticing \
             what each side wrote, copying it across, and waiting until that is safe. NEXUS is VIREON's plan to do less of \
             each: copies that live once in CPU-mapped video memory, nothing copied back that the title never reads, and only \
             the changed 4 KiB of a 64 KiB piece fetched. The roadmap is docs/vireon/ROADMAP.md in the repository.",
        ).color(C::TEXT_SOFT));
    }

    fn bottom(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some((m, good)) = &self.message {
            ui.label(RichText::new(m).color(if *good { C::GOOD } else { C::WARN }));
        }
        let runtime = find_runtime(&self.s);
        let problems = self.s.problems(runtime.as_deref());
        if self.message.is_none()
            && let Some(p) = problems.first()
        {
            ui.label(RichText::new(p).color(C::WARN));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let running = self.status.lock().unwrap_or_else(|e| e.into_inner()).busy;
            let play = ui.add_enabled(problems.is_empty() && !running, theme::play_button(if running { "RUNNING" } else { "PLAY" }));
            if play.clicked() {
                match game::start(&self.s, &self.hw, self.status.clone(), Some(ctx.clone())) {
                    Ok(()) => {
                        save("launcher.json", &self.s);
                        self.message = None;
                    }
                    Err(e) => self.say(e, false),
                }
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::wide_button(ui, "Close").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if theme::wide_button(ui, "Logs").clicked()
                    && let Some(h) = victory_home(&self.s)
                {
                    open_folder(&h.join("logs"));
                }
                if theme::wide_button(ui, "Desktop shortcut").clicked() {
                    match make_shortcuts() {
                        Ok(()) => self.say("Shortcuts 'VIREON' and 'VIREON Play' are on the desktop.", true),
                        Err(e) => self.say(e, false),
                    }
                }
            });
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // `--start`: the game at once, with the loading screen (the "VIREON Play" shortcut).
        if std::mem::take(&mut self.start_now)
            && let Err(e) = game::start(&self.s, &self.hw, self.status.clone(), Some(ctx.clone()))
        {
            self.say(e, false);
        }
        {
            let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
            if !st.finished.is_empty() {
                let new: Vec<Run> = std::mem::take(&mut st.finished);
                drop(st);
                let n = new.len();
                self.runs.extend(new);
                save("runs.json", &self.runs);
                self.tab = Tab::Results;
                self.say(format!("{n} run{} added to the history.", if n == 1 { "" } else { "s" }), true);
            } else if let Some(e) = st.error.take() {
                drop(st);
                self.say(e, false);
            }
        }
        let loading = self.status.lock().unwrap_or_else(|e| e.into_inner()).loading.clone();
        match &loading {
            // The loading screen, until the game shows its first frame.
            Some(l) if !l.shown => {
                self.minimised = false;
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
                egui::CentralPanel::default().frame(theme::body_frame()).show(ctx, |ui| self.loading_view(ui, l));
                return;
            }
            // The game has its window: out of the way until it ends.
            Some(_) => {
                if !self.minimised {
                    self.minimised = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
            None => {
                if self.minimised {
                    self.minimised = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
        }
        egui::TopBottomPanel::top("head").frame(theme::panel_frame(16, 14)).show(ctx, |ui| self.header(ui));
        egui::TopBottomPanel::bottom("foot").frame(theme::panel_frame(16, 12)).show(ctx, |ui| self.bottom(ui, ctx));
        egui::CentralPanel::default().frame(theme::body_frame()).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                ui.add_space(4.0);
                match self.tab {
                    Tab::Play => self.simple_tab(ui),
                    Tab::Results => {
                        self.runs_tab(ui);
                        ui.add_space(10.0);
                        egui::CollapsingHeader::new(RichText::new("How to compare settings fairly").color(C::DIM))
                            .show(ui, Self::guide_tab);
                    }
                    Tab::Advanced => {
                        theme::note(ui, "Everything here is set for you by the PLAY tab. Change it only to try something; \
                            PLAY's Recommended settings puts it back.", C::DIM);
                        ui.add_space(4.0);
                        self.play_tab(ui);
                        ui.add_space(8.0);
                        self.memory_tab(ui);
                    }
                }
                ui.add_space(12.0);
            });
        });
        if self.s != self.saved {
            save("launcher.json", &self.s);
            self.saved = self.s.clone();
        }
    }
}

fn headless_play() -> std::process::ExitCode {
    let s: Settings = load("launcher.json");
    let status: Arc<Mutex<Status>> = Arc::default();
    if let Err(e) = game::start(&s, &hardware::detect(), status.clone(), None) {
        eprintln!("VIREON: {e}");
        return std::process::ExitCode::FAILURE;
    }
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let mut st = status.lock().unwrap_or_else(|e| e.into_inner());
        if !st.busy {
            let mut all: Vec<Run> = load("runs.json");
            all.append(&mut st.finished);
            save("runs.json", &all);
            return if st.error.is_some() { std::process::ExitCode::FAILURE } else { std::process::ExitCode::SUCCESS };
        }
    }
}

fn main() -> std::process::ExitCode {
    if std::env::args().any(|a| a == "--play") {
        return headless_play();
    }
    // `--summary <folder> [--entry <seconds>]`: a set of trials summarised into
    // `<folder>/summary.md` (no window; the result is the file).
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--summary") {
        let Some(folder) = args.get(i + 1) else { return std::process::ExitCode::FAILURE };
        let entry = args.iter().position(|a| a == "--entry").and_then(|j| args.get(j + 1)).and_then(|v| v.parse().ok()).unwrap_or(30.0);
        return match summary::run(Path::new(folder), entry) {
            Ok(out) => {
                println!("{}", out.display());
                std::process::ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("VIREON: {e}");
                let _ = std::fs::write(Path::new(folder).join("summary-error.txt"), &e);
                std::process::ExitCode::FAILURE
            }
        };
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VIREON")
            .with_inner_size([780.0, 940.0])
            .with_min_inner_size([620.0, 640.0]),
        ..Default::default()
    };
    match eframe::run_native("VIREON", options, Box::new(|cc| Ok(Box::new(App::new(cc))))) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("VIREON: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn when_prints_utc() {
        assert_eq!(super::when(0), "1970-01-01 00:00");
        assert_eq!(super::when(951_868_800 + 3_660), "2000-03-01 01:01");
    }
}

