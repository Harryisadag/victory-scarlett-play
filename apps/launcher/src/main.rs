//! victory-scarlett-play launcher: picks the game folder, checks the PC, runs the first-run setup, plays, updates,
//! and (opt-in) sends reports.
#![windows_subsystem = "windows"]

mod audio;
mod checks;
mod config;
mod discord;
mod game;
mod hardware;
mod jobs;
mod presets;
mod report;
mod fsr;
mod pcpresets;
mod rt;
mod saves;
mod update;
mod verify;
mod vise;
mod catalog;
mod host;
mod sixm;
mod vodka;

use config::{Config, Engine, Lighting};
use eframe::egui::{self, Color32, RichText};
use hardware::Hardware;
use std::sync::{Arc, Mutex};

/// `Launcher.exe --setup [--game <folder>] [--no-record]`: the first-run setup without the window (for scripts and
/// tests); progress goes to `logs\setup-cli.log`. Exit code 0 when it finished.
fn setup_cli(args: &[String]) -> ! {
    use std::io::Write;
    let _ = std::fs::create_dir_all(config::logs_dir());
    let mut out = std::fs::File::create(config::logs_dir().join("setup-cli.log")).ok();
    let mut say = |s: &str| {
        if let Some(f) = out.as_mut() {
            let _ = writeln!(f, "{s}");
        }
    };
    let mut cfg = Config::load();
    if let Some(i) = args.iter().position(|a| a == "--game")
        && let Some(dir) = args.get(i + 1)
    {
        let dir = std::path::PathBuf::from(dir);
        if let Err(e) = game::check_game_dir(&dir) {
            say(&e);
            std::process::exit(2);
        }
        cfg.game_dir = Some(dir);
        cfg.save();
    }
    let hw = Hardware::detect();
    for f in hw.findings() {
        say(&format!("{} {}", if f.blocking { "BLOCKING:" } else { "note:" }, f.text));
    }
    let (Some(exe), Some(_)) = (game::victory_exe(), cfg.game_dir.as_ref()) else {
        say("victory.exe or the game folder is missing");
        std::process::exit(2);
    };
    if hw.findings().iter().any(|f| f.blocking) {
        std::process::exit(2);
    }
    let job = jobs::setup(exe.clone(), cfg.clone(), hw, !args.iter().any(|a| a == "--no-record"));
    let mut last = String::new();
    loop {
        let st = job.status.lock().unwrap();
        let line = format!("{} | {} | {:.0}%", st.step, st.detail, st.progress.max(0.0) * 100.0);
        if line != last {
            say(&line);
            last = line;
        }
        if st.done {
            if let Some(e) = &st.error {
                say(&format!("FAILED: {e}"));
                std::process::exit(1);
            }
            break;
        }
        drop(st);
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    cfg.setup_done_for = Some(jobs::setup_key(&exe, &cfg));
    cfg.save();
    say("done");
    std::process::exit(0);
}


/// Raised whenever the bundled NVIDIA-RT engine's shader translator changes (its cache key moves and every shader
/// is translated again): 1 = v0.2.2 and earlier, 2 = v0.2.3 (trustno1's translator of 2026-11-29: trees, wave64).
pub const SHADER_GEN: u32 = 2;

fn play_cli() -> i32 {
    let cfg = Config::load();
    let run = || -> Result<i32, String> {
        let exe = vodka::exe().ok_or("no vodka\\tequila.exe beside the launcher")?;
        if !vodka::prepared_marker(&exe, &cfg).exists() {
            return Err("shaders not prepared yet: press Play in the launcher once".into());
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let log = config::logs_dir().join(format!("game-{stamp}.log"));
        println!("{}", log.display());
        let watch = Arc::new(Mutex::new(game::Watch::default()));
        let mut cmd = vodka::play_command(&exe, &cfg)?;
        // Tequila's scripted pad for runs nobody plays (play_command drops the LARP_* we were started with).
        if let Some(script) = std::env::var_os("VSP_INPUT_SCRIPT") {
            cmd.env("LARP_INPUT_SCRIPT", script);
        }
        // A/B runs: `VSP_LARP_<name>` reaches the game as `LARP_<name>`.
        for (k, v) in std::env::vars() {
            if let Some(name) = k.strip_prefix("VSP_LARP_") {
                cmd.env(format!("LARP_{name}"), v);
            }
        }
        let mut child = game::spawn_logged(cmd, log, watch, None).map_err(|e| e.to_string())?;
        Ok(child.wait().map_err(|e| e.to_string())?.code().unwrap_or(1))
    };
    run().unwrap_or_else(|e| {
        eprintln!("{e}");
        2
    })
}

fn main() -> eframe::Result<()> {
    update::tidy();
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--setup") {
        setup_cli(&args);
    }
    // `--play`: the Tequila/VODKA session the Play button starts, with the saved settings, without a window (unattended
    // tests). Only once its shaders were prepared: the button's first-start preparation is not repeated here.
    if args.iter().any(|a| a == "--play") {
        std::process::exit(play_cli());
    }
    // `--mute <pid>` / `--unmute <pid>`: that process's sound off or on (quiet test runs); no window.
    if let Some(i) = args.iter().position(|a| a == "--mute" || a == "--unmute") {
        let pid = args.get(i + 1).and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
        let found = audio::set_mute(pid, args[i] == "--mute");
        std::process::exit(if found > 0 { 0 } else { 2 });
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([820.0, 700.0]).with_min_inner_size([680.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        &format!("victory-scarlett-play {}", update::VERSION),
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(App::new()))
        }),
    )
}

enum UpdateState {
    Idle,
    Checking(Arc<Mutex<Option<Result<Option<update::Release>, String>>>>),
    Available(update::Release),
    Installing(Arc<Mutex<(f32, Option<Result<std::path::PathBuf, String>>)>>),
    Message(String),
}

struct App {
    cfg: Config,
    hw: Hardware,
    exe: Option<std::path::PathBuf>,
    job: Option<(JobKind, jobs::Job)>,
    record_opening: bool,
    note: Option<(bool, String)>,
    update: UpdateState,
    reporting: Option<Arc<Mutex<Option<Result<(), String>>>>>,
    /// The NVIDIA-RT layer's victory.exe, when it is there.
    rt_exe: Option<std::path::PathBuf>,
    /// The game layer, Tequila's `tequila.exe` (or an older VODKA install's `vodka.exe`), in `vodka\` beside the launcher.
    vodka_exe: Option<std::path::PathBuf>,
    /// SixM's public server list, fetched on a thread when asked for.
    /// A SixM server hosted from this PC (stopped when dropped).
    hosting: Option<host::Hosting>,
    /// This version's release notes, fetched once at start.
    whats_new: Arc<Mutex<Option<String>>>,
    /// Game processes still running with no game started from here (a crash that left one), checked every few seconds.
    leftover: Arc<Mutex<Vec<u32>>>,
    leftover_at: std::time::Instant,
    /// The mod catalogue (loaded when asked for) and the last install's outcome; `catalog_busy` while one runs.
    catalog: std::sync::Arc<std::sync::Mutex<Option<Result<Vec<catalog::Entry>, String>>>>,
    catalog_note: std::sync::Arc<std::sync::Mutex<Option<(bool, String)>>>,
    catalog_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// "Verify game files" running or done: its summary.
    verify: Option<Arc<Mutex<Option<verify::Report>>>>,
    /// The window was minimised for a game session: restored when it ends.
    minimized_for_game: bool,
    /// (NVIDIA-RT) The next Play makes every shader first (`victory play --preload`).
    rt_preload: bool,
    /// Storage figures (bytes): Scarlett caches, NVIDIA-RT caches, logs, saves; refreshed on demand.
    storage: Option<[u64; 4]>,
    /// An import being chosen: where from, and each slot found there with whether it is ticked.
    save_pick: Option<(std::path::PathBuf, Vec<(saves::Slot, bool)>)>,
    /// The last save action's result (error?, text).
    save_note: Option<(bool, String)>,
    /// The page shown.
    tab: Tab,
    /// `--screenshots <folder>`: a picture of each page saved there, then the launcher closes (checking the look
    /// without a screen capture, which a locked or idle PC does not give for this window). The folder, the page
    /// being taken, frames drawn on it, and whether its picture was asked for.
    shots: Option<(std::path::PathBuf, usize, u32, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
enum JobKind {
    Setup,
    Play,
    Dlss,
    Fsr,
    Mods,
}

impl App {
    fn new() -> Self {
        // A first start (no settings saved yet): the NVIDIA-RT settings are fitted to a card with little memory below.
        let first_start = !config::home().join("launcher.json").is_file();
        let cfg = Config::load();
        let mut app = App {
            hw: Hardware::detect(),
            exe: game::victory_exe(),
            job: None,
            record_opening: true,
            note: None,
            update: UpdateState::Idle,
            reporting: None,
            rt_exe: rt::exe(),
            vodka_exe: vodka::exe(),
            hosting: None,
            whats_new: Arc::default(),
            leftover: Arc::default(),
            leftover_at: std::time::Instant::now(),
            catalog: Default::default(),
            catalog_note: Default::default(),
            catalog_busy: Default::default(),
            verify: None,
            minimized_for_game: false,
            rt_preload: false,
            storage: None,
            save_pick: None,
            save_note: None,
            tab: Tab::Play,
            shots: {
                let args: Vec<String> = std::env::args().collect();
                args.iter().position(|a| a == "--screenshots").and_then(|i| args.get(i + 1)).map(|d| (std::path::PathBuf::from(d), 0, 0, false))
            },
            cfg,
        };
        // An engine whose shader translator changed (`SHADER_GEN`): every shader is made again, so the next Play builds
        // them first, once, instead of stuttering through each new one in the world.
        if app.cfg.engine == Engine::NvidiaRt && app.cfg.rt.shader_gen < SHADER_GEN {
            app.rt_preload = true;
        }
        // DLSS, Reflex and NVIDIA-RT's frame pipeline are NVIDIA's: an AMD card starts on Scarlett (its AMD preset).
        if first_start && app.hw.vendor == hardware::Vendor::Amd {
            app.cfg.engine = Engine::Scarlett;
            app.cfg.save();
        }
        // A first start: NVIDIA-RT's settings from the preset this PC gets (8 GB cards, CPU-limited, mid, high-end).
        if first_start {
            pcpresets::pick(&app.hw).apply_for(&mut app.cfg.rt, app.hw.screen.1);
            app.cfg.save();
        }
        // A saved choice of a layer this folder does not have falls back to the next one there.
        if app.cfg.engine == Engine::Vodka && app.vodka_exe.is_none() {
            app.cfg.engine = Engine::NvidiaRt;
        }
        if app.cfg.engine == Engine::NvidiaRt && app.rt_exe.is_none() {
            app.cfg.engine = Engine::Scarlett;
        }
        app.record_opening = !jobs::recorded(&app.cfg);
        if app.cfg.check_updates {
            app.start_update_check();
            let notes = app.whats_new.clone();
            std::thread::spawn(move || if let Ok(n) = update::notes(update::VERSION) { *notes.lock().unwrap() = Some(n) });
        }
        app
    }

    fn start_update_check(&mut self) {
        let slot = Arc::new(Mutex::new(None));
        let s = slot.clone();
        std::thread::spawn(move || *s.lock().unwrap() = Some(update::check()));
        self.update = UpdateState::Checking(slot);
    }

    /// A game still running though none was started from here: offer to close it.
    fn ui_leftover(&mut self, ui: &mut egui::Ui) {
        if matches!(self.job, Some((JobKind::Play, _))) {
            return;
        }
        if self.leftover_at.elapsed() > std::time::Duration::from_secs(4) {
            self.leftover_at = std::time::Instant::now();
            let names: Vec<String> = [&self.exe, &self.rt_exe, &self.vodka_exe].into_iter().flatten()
                .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).collect();
            let slot = self.leftover.clone();
            std::thread::spawn(move || *slot.lock().unwrap() = game::running(&names));
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(4));
        let pids = self.leftover.lock().unwrap().clone();
        if pids.is_empty() {
            return;
        }
        theme::card(ui, "The game is still running", |ui| {
            ui.label(RichText::new("A game from before (a crash or a closed window can leave one) holds the memory and the saves. Close it before you play again.").color(theme::TEXT_DIM));
            if ui.button("Close the game").clicked() {
                pids.iter().for_each(|&pid| game::end(pid));
                self.leftover.lock().unwrap().clear();
            }
        });
        ui.add_space(10.0);
    }

    /// What changed in this version, from its release notes.
    fn ui_whats_new(&self, ui: &mut egui::Ui) {
        let Some(notes) = self.whats_new.lock().unwrap().clone().filter(|n| !n.trim().is_empty()) else { return };
        ui.add_space(12.0);
        theme::card(ui, &format!("What's new in v{}", update::VERSION), |ui| {
            egui::ScrollArea::vertical().id_salt("whats_new").max_height(160.0).show(ui, |ui| {
                ui.label(RichText::new(notes).color(theme::TEXT_DIM));
            });
        });
    }

    /// The victory.exe of the chosen layer.
    fn engine_exe(&self) -> Option<std::path::PathBuf> {
        match self.cfg.engine {
            Engine::Scarlett => self.exe.clone(),
            Engine::NvidiaRt => self.rt_exe.clone(),
            Engine::Vodka => self.vodka_exe.clone(),
        }
    }

    fn setup_done(&self) -> bool {
        // NVIDIA-RT and VODKA have no setup of their own: they translate and build as they play.
        if self.cfg.engine != Engine::Scarlett {
            return true;
        }
        match &self.exe {
            Some(exe) => self.cfg.setup_done_for.as_deref() == Some(&jobs::setup_key(exe, &self.cfg)),
            None => false,
        }
    }

    fn blocking(&self) -> bool {
        self.hw.findings().iter().any(|f| f.blocking)
    }

    fn busy(&self) -> bool {
        self.job.is_some() || matches!(self.update, UpdateState::Installing(_))
    }

    fn poll(&mut self) {
        // The background job.
        let mut finished = None;
        if let Some((kind, job)) = &self.job {
            let mut st = job.status.lock().unwrap();
            if st.done {
                finished = Some((*kind, st.error.take(), st.session.take(), st.step.clone()));
            }
        }
        if let Some((kind, error, session, step)) = finished {
            self.job = None;
            match (kind, error) {
                (_, Some(e)) if e == "cancelled" => self.note = Some((false, "Stopped.".into())),
                (_, Some(e)) => self.note = Some((true, e)),
                (JobKind::Fsr, None) => self.note = Some((false, "AMD's FSR 3 frame generation files are ready.".into())),
                (JobKind::Dlss, None) => self.note = Some((false, "NVIDIA's DLSS and frame generation files are ready.".into())),
                (JobKind::Mods, None) => self.note = Some((false, step)),
                (JobKind::Setup, None) => {
                    if let Some(exe) = &self.exe {
                        self.cfg.setup_done_for = Some(jobs::setup_key(exe, &self.cfg));
                        self.cfg.save();
                    }
                    self.note = Some((false, "Setup finished. Press Play.".into()));
                }
                (JobKind::Play, None) => {
                    if let Some(exe) = &self.exe
                        && self.cfg.engine == Engine::Scarlett
                    {
                        // A play run translated again if needed: the caches now fit this build and these settings.
                        self.cfg.setup_done_for = Some(jobs::setup_key(exe, &self.cfg));
                        self.cfg.save();
                    }
                    let lost = session.as_ref().is_some_and(|s| s.watch.lost_device);
                    let crashes = session.as_ref().map(|s| s.crash_files.clone()).unwrap_or_default();
                    let mut text = step;
                    if lost {
                        text.push_str(LOST_DEVICE_HELP);
                    }
                    if !crashes.is_empty() {
                        text.push_str(&format!("
Crash files (in the logs folder): {}", crashes.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect::<Vec<_>>().join(", ")));
                    }
                    self.note = Some((lost || !crashes.is_empty(), text));
                    if let Some(session) = session
                        && self.cfg.reports != Some(false)
                        && report::available()
                        && session.minutes >= 1.0
                    {
                        let build = self.engine_exe().as_deref().map(game::build_stamp).unwrap_or_default();
                        let r = report::build(&self.cfg, &self.hw, &session, &build);
                        let slot = Arc::new(Mutex::new(None));
                        let s = slot.clone();
                        std::thread::spawn(move || *s.lock().unwrap() = Some(report::send(&r)));
                        self.reporting = Some(slot);
                    }
                }
            }
        }
        // The update check / install.
        let next = match &self.update {
            UpdateState::Checking(slot) => slot.lock().unwrap().take().map(|r| match r {
                Ok(Some(rel)) => UpdateState::Available(rel),
                Ok(None) => UpdateState::Idle,
                Err(e) => UpdateState::Message(format!("Could not check for updates: {e}")),
            }),
            UpdateState::Installing(slot) => {
                let mut s = slot.lock().unwrap();
                s.1.take().map(|r| match r {
                    Ok(new) => {
                        let _ = std::process::Command::new(new).spawn();
                        std::process::exit(0);
                    }
                    Err(e) => UpdateState::Message(format!("Update failed: {e}")),
                })
            }
            _ => None,
        };
        if let Some(n) = next {
            self.update = n;
        }
        let sent = self.reporting.as_ref().and_then(|slot| slot.lock().unwrap().take());
        if let Some(r) = sent {
            self.note = Some(match r {
                Ok(()) => (false, "Game ended. Report sent - thanks.".into()),
                Err(e) => (true, format!("Game ended. The report could not be sent: {e}")),
            });
            self.reporting = None;
        }
    }

    fn ui_update_banner(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        match &self.update {
            UpdateState::Available(r) => {
                ui.group(|ui| {
                    ui.label(RichText::new(format!("Update available: {} (you have {})", r.version, update::VERSION)).strong());
                    if !r.notes.is_empty() {
                        egui::ScrollArea::vertical().max_height(90.0).show(ui, |ui| ui.label(&r.notes));
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!self.busy(), egui::Button::new(format!("Update now ({:.0} MB)", r.size as f64 / 1e6))).clicked() {
                            action = Some(r.clone());
                        }
                        if self.busy() {
                            ui.label("(after the game or setup has finished)");
                        }
                    });
                });
            }
            UpdateState::Installing(slot) => {
                let p = slot.lock().unwrap().0;
                ui.add(egui::ProgressBar::new(p).text("Downloading the update"));
            }
            UpdateState::Message(m) => {
                ui.colored_label(Color32::from_rgb(200, 150, 40), m);
            }
            _ => {}
        }
        if let Some(r) = action {
            // The hosted server and relay run from this folder, and Windows won't replace a running program.
            self.hosting = None;
            let slot = Arc::new(Mutex::new((0.0f32, None)));
            let s = slot.clone();
            std::thread::spawn(move || {
                let p = s.clone();
                let result = update::install(&r, &move |f| p.lock().unwrap().0 = f);
                s.lock().unwrap().1 = Some(result);
            });
            self.update = UpdateState::Installing(slot);
        }
    }

    fn ui_consent(&mut self, ctx: &egui::Context) {
        if self.cfg.reports.is_some() || !report::available() {
            return;
        }
        // Reports are on by default (the player has not turned them off); this notice says so once.
        egui::Window::new("Reports are on")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.label("After each session the launcher sends a short report to the developer, so the settings for PCs like yours can be improved.");
                ui.add_space(6.0);
                ui.label(RichText::new(report::WHAT).small());
                ui.add_space(6.0);
                ui.checkbox(&mut self.cfg.report_screenshots, "Include up to 4 small screenshots");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        self.cfg.reports = Some(true);
                        self.cfg.save();
                    }
                    if ui.button("Turn reports off").clicked() {
                        self.cfg.reports = Some(false);
                        self.cfg.save();
                    }
                });
                ui.label(RichText::new("You can change this any time on the Tools page.").small().weak());
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.take_screenshots(ctx);
        if self.minimized_for_game && !matches!(self.job, Some((JobKind::Play, _))) {
            self.minimized_for_game = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if self.job.is_some() || matches!(self.update, UpdateState::Checking(_) | UpdateState::Installing(_)) || self.reporting.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        self.ui_consent(ctx);

        // The sidebar: the name, the pages as pills, and at the bottom the version, updates and logs.
        egui::SidePanel::left("nav").exact_width(210.0).resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::HEADER).stroke(egui::Stroke::new(1.0_f32, theme::LINE)).inner_margin(egui::Margin::symmetric(14, 18)))
            .show(ctx, |ui| {
                ui.label(RichText::new("VICTORY").size(26.0).strong().color(theme::ACCENT));
                ui.label(RichText::new("scarlett-play").size(14.0).color(theme::TEXT_DIM));
                ui.add_space(10.0);
                let (status, color) = match &self.job {
                    Some((JobKind::Play, _)) => ("Playing", theme::GOOD),
                    Some(_) => ("Working", theme::WARN),
                    None if self.hosting.is_some() => ("Hosting for friends", theme::ACCENT),
                    None => ("Ready", theme::TEXT_DIM),
                };
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.0, color);
                    ui.label(RichText::new(status).size(13.0).color(color));
                });
                ui.add_space(16.0);
                for tab in Tab::ALL {
                    let on = self.tab == tab;
                    let text = RichText::new(tab.label()).size(15.0).strong().color(if on { theme::BACKGROUND } else { theme::TEXT_DIM });
                    let button = egui::Button::new(text)
                        .fill(if on { Color32::WHITE } else { Color32::TRANSPARENT })
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(egui::CornerRadius::same(20))
                        .min_size(egui::vec2(ui.available_width(), 40.0));
                    if ui.add(button).clicked() {
                        self.tab = tab;
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.label(RichText::new(format!("Caches and saves:\n{}", config::home().display())).small().color(theme::TEXT_DIM));
                    ui.hyperlink_to("Project page", format!("https://github.com/{}", update::REPO));
                    ui.horizontal(|ui| {
                        if ui.small_button("Logs").on_hover_text("Open the logs folder").clicked() {
                            let _ = std::fs::create_dir_all(config::logs_dir());
                            let _ = std::process::Command::new("explorer").arg(config::logs_dir()).spawn();
                        }
                        if ui.add_enabled(!matches!(self.update, UpdateState::Checking(_) | UpdateState::Installing(_)), egui::Button::new("Check for updates").small()).clicked() {
                            self.start_update_check();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("v{}", update::VERSION)).color(theme::TEXT_DIM));
                        if self.job.is_some() {
                            ui.add(egui::Spinner::new().color(theme::ACCENT));
                        }
                    });
                });
            });

        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BACKGROUND).inner_margin(egui::Margin::symmetric(22, 18))).show(ctx, |ui| {
            theme::glow(ui.painter(), ui.max_rect().expand(22.0));
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                self.ui_update_banner(ui);
                match self.tab {
                    Tab::Play => {
                        self.ui_play(ctx, ui);
                        self.ui_whats_new(ui);
                    }
                    Tab::Graphics => self.ui_settings(ui, Self::ui_graphics),
                    Tab::Controls => self.ui_settings(ui, Self::ui_controls),
                    Tab::Saves => self.ui_saves(ui),
                    Tab::Tools => {
                        self.ui_settings(ui, Self::ui_launcher_options);
                        ui.add_space(8.0);
                        self.ui_tools(ui);
                    }
                    Tab::Pc => self.ui_pc(ui),
                }
            });
        });
    }
}

impl App {
    /// `--screenshots`: each page drawn for a few frames, its picture saved as `<page>.bmp`, then the next.
    fn take_screenshots(&mut self, ctx: &egui::Context) {
        let Some((dir, page, frames, asked)) = &mut self.shots else { return };
        let images: Vec<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| {
            i.raw.events.iter().filter_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }).collect()
        });
        for image in images {
            let name = Tab::ALL[*page].label().trim().replace([' ', '&'], "");
            let _ = std::fs::create_dir_all(&*dir);
            let _ = std::fs::write(dir.join(format!("{}-{name}.bmp", *page + 1)), bmp(&image));
            *page += 1;
            *frames = 0;
            *asked = false;
        }
        if *page >= Tab::ALL.len() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.tab = Tab::ALL[*page];
        *frames += 1;
        if *frames >= 4 && !*asked {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            *asked = true;
        }
        ctx.request_repaint();
    }
}

/// `image` as a 24-bit BMP file.
fn bmp(image: &egui::ColorImage) -> Vec<u8> {
    let [w, h] = image.size;
    let row = (w * 3).next_multiple_of(4);
    let size = 54 + row * h;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in (0..h).rev() {
        for x in 0..w {
            let c = image.pixels[y * w + x];
            out.extend_from_slice(&[c.b(), c.g(), c.r()]);
        }
        out.resize(out.len() + row - w * 3, 0);
    }
    out
}

/// How a resolution setting reads.
fn res_label(res: &str) -> String {
    match res {
        "1440" => "2560x1440".to_owned(),
        "1080to1440" => "1920x1080 upscaled to 1440".to_owned(),
        "4k" => "3840x2160".to_owned(),
        "wide" => "5120x1440 (32:9)".to_owned(),
        other => other.to_owned(),
    }
}

/// The launcher's pages.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Play,
    Graphics,
    Controls,
    Saves,
    Tools,
    Pc,
}

impl Tab {
    const ALL: [Tab; 6] = [Tab::Play, Tab::Graphics, Tab::Controls, Tab::Saves, Tab::Tools, Tab::Pc];

    fn label(self) -> &'static str {
        match self {
            Tab::Play => "  Play  ",
            Tab::Graphics => "  Graphics  ",
            Tab::Controls => "  Controls & mods  ",
            Tab::Saves => "  Saves  ",
            Tab::Tools => "  Tools  ",
            Tab::Pc => "  Your PC  ",
        }
    }
}

/// The launcher's colours and spacing.
mod theme {
    use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};

    // Near-black glass with a purple accent and a pink flare.
    pub const ACCENT: Color32 = Color32::from_rgb(154, 60, 255);
    pub const ACCENT_DARK: Color32 = Color32::from_rgb(122, 31, 224);
    pub const FLARE: Color32 = Color32::from_rgb(255, 79, 216);
    pub const TEAL: Color32 = Color32::from_rgb(185, 138, 255);
    pub const BACKGROUND: Color32 = Color32::from_rgb(11, 11, 12);
    pub const HEADER: Color32 = Color32::from_rgb(17, 17, 19);
    pub const CARD: Color32 = Color32::from_rgb(24, 24, 27);
    pub const LINE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);
    pub const TEXT_DIM: Color32 = Color32::from_rgb(133, 133, 140);
    pub const BAD: Color32 = Color32::from_rgb(239, 90, 80);
    pub const WARN: Color32 = Color32::from_rgb(232, 176, 60);
    pub const GOOD: Color32 = Color32::from_rgb(80, 200, 120);

    pub fn apply(ctx: &egui::Context) {
        ctx.set_visuals(egui::Visuals::dark());
        ctx.all_styles_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8.0, 7.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
            style.spacing.interact_size.y = 24.0;
            style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
            style.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
            style.text_styles.insert(TextStyle::Heading, FontId::proportional(20.0));
            style.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
            let v = &mut style.visuals;
            v.panel_fill = BACKGROUND;
            v.window_fill = CARD;
            v.extreme_bg_color = HEADER;
            v.hyperlink_color = TEAL;
            v.selection.bg_fill = ACCENT_DARK;
            v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
            v.window_corner_radius = CornerRadius::same(16);
            for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
                w.corner_radius = CornerRadius::same(10);
            }
            v.widgets.inactive.weak_bg_fill = Color32::from_rgb(36, 36, 40);
            v.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 44, 66);
            v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
            v.widgets.active.weak_bg_fill = ACCENT_DARK;
        });
    }

    /// A soft purple and pink glow behind the page, as rings fading out.
    pub fn glow(painter: &egui::Painter, rect: egui::Rect) {
        for (center, color, radius) in [(rect.left_top() + egui::vec2(rect.width() * 0.2, 0.0), ACCENT, rect.width() * 0.55), (rect.right_bottom(), FLARE, rect.width() * 0.45)] {
            for i in 0..24 {
                let f = 1.0 - i as f32 / 24.0;
                painter.circle_filled(center, radius * f, color.gamma_multiply(0.012));
            }
        }
    }

    /// A rounded panel around a group of settings, with its title.
    pub fn card<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0_f32, LINE))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(egui::Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(title).size(16.0).strong().color(Color32::WHITE));
                ui.add_space(4.0);
                add(ui)
            })
            .inner
    }
}

impl App {
    /// A page of settings: greyed out while a job runs, saved when one changes.
    fn ui_settings(&mut self, ui: &mut egui::Ui, page: fn(&mut Self, &mut egui::Ui) -> bool) {
        let busy = self.busy();
        if busy {
            ui.label(RichText::new("Settings are locked while the game or a download runs.").color(theme::WARN));
        }
        let changed = ui.add_enabled_ui(!busy, |ui| page(self, ui)).inner;
        if changed {
            self.cfg.save();
        }
    }

    /// The Play page: the folder, the layer, what will run, the warnings and the Play button.
    fn ui_play(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let busy = self.busy();
        self.ui_leftover(ui);
        theme::card(ui, "Game", |ui| {
            ui.horizontal(|ui| {
                match &self.cfg.game_dir {
                    Some(p) => ui.label(RichText::new(format!("✔ {}", p.display())).color(theme::GOOD)),
                    None => ui.label(RichText::new("✖ No game folder chosen yet").color(theme::BAD)),
                };
                if ui.add_enabled(!busy, egui::Button::new(if self.cfg.game_dir.is_some() { "Change..." } else { "Choose..." })).clicked()
                    && let Some(dir) = rfd::FileDialog::new().set_title("The folder with game_scarlett_master.exe").pick_folder()
                {
                    match game::check_game_dir(&dir) {
                        Ok(()) => {
                            self.cfg.game_dir = Some(dir);
                            self.cfg.save();
                            self.note = None;
                        }
                        Err(e) => self.note = Some((true, e)),
                    }
                }
            });
            let mut changed = false;
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Layer:");
                    let r = ui
                        .add_enabled(self.vodka_exe.is_some(), egui::RadioButton::new(self.cfg.engine == Engine::Vodka, "Tequila (recommended)"))
                        .on_hover_text("skuza-oss/vodka: about twice NVIDIA-RT's frame rate on an RTX 5070 Ti. F10 in the game is its settings menu (picture, DLSS, frame generation, controls), F9 its performance panel. Mods and the mod menu: VISE, on the Controls & mods page. Its first start builds every shader behind the loading screens (about 40 minutes, once).")
                        .on_disabled_hover_text("vodka\\vodka.exe is not in this folder");
                    if r.clicked() && self.cfg.engine != Engine::Vodka {
                        self.cfg.engine = Engine::Vodka;
                        changed = true;
                    }
                    let rt_there = self.rt_exe.is_some();
                    let r = ui
                        .add_enabled(rt_there, egui::RadioButton::new(self.cfg.engine == Engine::NvidiaRt, "NVIDIA-RT"))
                        .on_hover_text("A faster frame pipeline, DLSS, frame generation up to 6x, Reflex, HDR10, 21:9 and 32:9. F1 in the game is its settings menu, F3 its stats. No setup: the first session translates as it goes.")
                        .on_disabled_hover_text("victory-rt\\victory.exe is not in this folder");
                    if r.clicked() && self.cfg.engine != Engine::NvidiaRt {
                        self.cfg.engine = Engine::NvidiaRt;
                        changed = true;
                    }
                    changed |= ui
                        .radio_value(&mut self.cfg.engine, Engine::Scarlett, "Scarlett")
                        .on_hover_text("Op-lite/victory-scarlett with this project's fixes: records the opening so faces and scenes come out right. Slower on NVIDIA cards; the one for AMD cards")
                        .changed();
                });
            });
            if changed {
                self.cfg.save();
            }
            if self.cfg.engine == Engine::NvidiaRt {
                let rt = &self.cfg.rt;
                let fg = if rt.framegen > 1 { format!("frame generation {}x", rt.framegen) } else { "no frame generation".into() };
                let console = if rt.series_s { "Series S" } else { "Series X" };
                let controls = if rt.native_mouse { "keyboard & mouse" } else { "controller" };
                ui.label(
                    RichText::new(format!("{} · {} · DLSS {} · {} · {}", console, res_label(&rt.res), rt.dlss, fg, controls)).color(theme::TEXT_DIM),
                )
                .on_hover_text("Change these on the Graphics and Controls & mods pages");
            }
            if self.cfg.engine == Engine::Vodka {
                let console = if self.cfg.rt.series_s { "Series S" } else { "Series X" };
                let mods = match self.vodka_exe.as_deref().and_then(|e| e.parent()) {
                    Some(d) if vise::enabled(d) => "VISE mod menu on (F4 / Insert)",
                    Some(d) if vise::installed(d).is_some() => "VISE off",
                    _ => "no mod menu",
                };
                let story = self.vodka_exe.as_deref().and_then(vodka::story_mods_dir).is_some();
                let story_ok = vodka::story_mods_allowed(&self.cfg) && self.hosting.is_none();
                let mods = if self.cfg.coop {
                    "co-op: no VISE"
                } else if story && story_ok && self.cfg.story_mods {
                    "story mode mod menu on (F4), VISE off"
                } else {
                    mods
                };
                if self.vodka_exe.as_deref().and_then(vodka::truekeys_dir).is_some()
                    && ui
                        .add_enabled(!busy && !self.cfg.coop, egui::Checkbox::new(&mut self.cfg.truekeys, "TrueKeys keyboard & mouse"))
                        .on_hover_text("FiveNine/truekeys: keys send the game's own actions, with keycap prompts. Replaces Tequila's keyboard mode for the session; your game folder is not changed. Keys: %LOCALAPPDATA%\\victory-scarlett-play\\truekeys\\truekeys.ini. Not in co-op.")
                        .changed()
                {
                    self.cfg.save();
                }
                if story {
                    if ui
                        .add_enabled(!busy && story_ok, egui::Checkbox::new(&mut self.cfg.story_mods, "Story mode mod menu (Kerosene, offline only)"))
                        .on_hover_text("ACDevkit/Kerosene on ViceHook: F4 (or RB + D-pad Left) opens it in the game - vehicles, weapons, teleports, god mode, weather. VISE is off for the session and comes back after. Never loaded online, while hosting, or in co-op, VR or Whiskey.")
                        .on_disabled_hover_text("Offline only: clear the FasterMP server, stop hosting, and turn co-op, VR and Whiskey off")
                        .changed()
                    {
                        self.cfg.save();
                    }
                    if self.cfg.story_mods && story_ok {
                        ui.label(RichText::new("⚠ What you change with this menu can end up in your save for good: use a separate save slot.").color(theme::WARN));
                    }
                }
                if self.vodka_exe.as_deref().and_then(vodka::vr_exe).is_some() {
                    if ui
                        .add_enabled(!busy && !self.cfg.coop, egui::Checkbox::new(&mut self.cfg.vr, "Play in VR (experimental, PC VR headset)"))
                        .on_hover_text("BVRMods/vodka-vr, built on VODKA 0.8.1 (VR is not on Tequila yet): 3D, head tracking, motion controllers. Prepares its own shaders on first start. Needs DLSS or FSR on in F10; frame generation is off in VR. Not in co-op.")
                        .changed()
                    {
                        self.cfg.save();
                    }
                    if self.cfg.vr && !self.cfg.coop {
                        ui.label(RichText::new("Start your headset first (Quest Link, SteamVR or Virtual Desktop). F11 recentres, Ctrl+F11 switches to a virtual screen, F10 > VR has the settings.").color(theme::TEXT_DIM));
                    }
                }
                if self.vodka_exe.as_deref().and_then(vodka::whiskey_exe).is_some()
                    && ui
                        .add_enabled(!busy && !self.cfg.coop && !self.cfg.vr, egui::Checkbox::new(&mut self.cfg.whiskey, "Whiskey engine (VODKA fork with sunlight and shadow fixes)"))
                        .on_hover_text("nerofrizzy/Whiskey v0.1.1: VODKA v0.7.0 plus fixes for black squares on sunlit railings, docks and trees. Same mods, saves and F10 menu. Prepares its own shaders on first start. Co-op always uses Tequila.")
                        .changed()
                {
                    self.cfg.save();
                }
                ui.label(RichText::new(format!("{console} · picture, DLSS and frame generation: F10 in the game · {mods}")).color(theme::TEXT_DIM));
                if self.vodka_exe.as_deref().and_then(vodka::coop_exe).is_some()
                    && ui
                        .add_enabled(!busy, egui::Checkbox::new(&mut self.cfg.coop, "Co-op: 2-4 players on this PC (4PlayersCoop)"))
                        .on_hover_text("vyksav/4PlayersCoop, ported to Tequila. One screen, a controller each (player 1 may use keyboard and mouse). P2 joins with F8 or RB + D-pad Left, then P2 > Create P2. Same saves as solo; VISE stays off.")
                        .changed()
                {
                    self.cfg.save();
                }
            }
        });
        ui.add_space(8.0);

        // Everything that stops or spoils a session, in one place.
        let mut warnings: Vec<(bool, String)> = self.hw.findings().into_iter().map(|f| (f.blocking, f.text)).collect();
        if self.engine_exe().is_none() {
            warnings.push((
                true,
                format!(
                    "victory.exe was not found next to the launcher (expected in the '{}' folder). Re-extract the release zip.",
                    match self.cfg.engine {
                        Engine::Scarlett => "victory",
                        Engine::NvidiaRt => "victory-rt",
                        Engine::Vodka => "vodka",
                    }
                ),
            ));
        }
        if self.cfg.engine == Engine::NvidiaRt {
            let heavy = rt::too_heavy_for(&self.cfg.rt, self.hw.vram_gb);
            if !heavy.is_empty() {
                warnings.push((false, format!("{:.0} GB of video memory is not enough for: {}. See the Graphics page.", self.hw.vram_gb, heavy.join(", "))));
            }
        }
        if self.job.is_none() {
            let (free_ram, free_commit) = hardware::free_now();
            if let Some((bad, text)) = hardware::memory_advice(free_ram, free_commit) {
                warnings.push((bad, text));
            }
            // Keep the figure current while the window is open.
            ctx.request_repaint_after(std::time::Duration::from_secs(3));
        }
        for (bad, text) in &warnings {
            ui.colored_label(if *bad { theme::BAD } else { theme::WARN }, format!("{} {text}", if *bad { "✖" } else { "⚠" }));
        }
        if self.cfg.engine == Engine::NvidiaRt && !rt::has_dlss() {
            ui.colored_label(theme::WARN, "⚠ NVIDIA's DLSS and frame generation files are not on this PC yet: without them the game uses its own upscaling and no frame generation.");
            if ui
                .add_enabled(!busy && self.rt_exe.is_some(), egui::Button::new("Download them from NVIDIA's GitHub (about 70 MB, once)"))
                .on_hover_text("NVIDIA's own files under NVIDIA's licences, from github.com/NVIDIA-RTX/Streamline, into %LOCALAPPDATA%\\victory\\nvidia-sdk. Not part of this project.")
                .clicked()
                && let Some(exe) = self.rt_exe.clone()
            {
                self.note = None;
                self.job = Some((JobKind::Dlss, jobs::get_dlss(rt::get_dlss_command(&exe), rt::has_dlss)));
            }
        }
        // AMD FSR 3 frame generation: what a card without DLSS frame generation has (or what was asked for).
        let wants_fsr = self.cfg.rt.fg_type == "fsr" || (self.cfg.rt.fg_type == "auto" && !fsr::dlss_framegen_card(&self.hw.gpu));
        if self.cfg.engine == Engine::NvidiaRt && wants_fsr && self.cfg.rt.framegen != 1 && !fsr::ready() {
            ui.colored_label(theme::WARN, "⚠ Frame generation on this card is AMD FSR 3's (2x), and its files are not on this PC yet.");
            if ui
                .add_enabled(!busy, egui::Button::new("Download them from AMD's GitHub (about 30 MB, once)"))
                .on_hover_text("AMD's signed FidelityFX DLLs (SDK v2.4.0, checked against their SHA-256) and AMD's licence, into %LOCALAPPDATA%\\victory-scarlett-play\\fidelityfx. Not part of this project.")
                .clicked()
            {
                self.note = None;
                self.job = Some((JobKind::Fsr, jobs::get_fsr()));
            }
        }
        // The game layer's runtimes, from their makers through its own checked downloader: D3D12 (needed to start at all),
        // and on NVIDIA cards DLSS with Streamline.
        let nvidia = self.hw.vendor == hardware::Vendor::Nvidia;
        if self.cfg.engine == Engine::Vodka
            && let Some(exe) = self.vodka_exe.clone()
            && (!vodka::has_d3d12(&exe) || nvidia && !vodka::has_dlss(&exe))
        {
            let missing = if vodka::has_d3d12(&exe) { "NVIDIA's DLSS files" } else { "Microsoft's Direct3D 12 runtime (needed to start)" };
            let text = format!("{missing} for Tequila {} not on this PC yet.", if nvidia { "are" } else { "is" });
            ui.colored_label(if vodka::has_d3d12(&exe) { theme::WARN } else { theme::BAD }, format!("⚠ {text}"));
            warnings.push((!vodka::has_d3d12(&exe), text));
            if ui
                .add_enabled(!busy, egui::Button::new("Download them (Microsoft's NuGet, NVIDIA's GitHub; about 120 MB, once)"))
                .on_hover_text("Tequila's own scripts\\get-runtimes.ps1: each file checked against its pinned SHA-256, into the vodka folder. Not part of this project.")
                .clicked()
            {
                self.note = None;
                let e = exe.clone();
                self.job = Some((JobKind::Dlss, jobs::get_dlss(vodka::get_runtimes_command(&exe, nvidia), move || vodka::has_d3d12(&e) && (!nvidia || vodka::has_dlss(&e)))));
            }
        }
        if warnings.is_empty() && self.job.is_none() {
            let (free_ram, _) = hardware::free_now();
            ui.label(RichText::new(format!("✔ Ready. {free_ram:.0} GB of RAM free.")).color(theme::GOOD));
        }
        ui.add_space(8.0);

        let setup_done = self.setup_done();
        if !setup_done {
            theme::card(ui, "First-run setup", |ui| {
                if jobs::recorded(&self.cfg) {
                    ui.label("New build or settings: the game's shaders are translated again and the recorded graphics compiled ahead. About 6 minutes. (Play does this by itself too.)");
                    ui.checkbox(&mut self.record_opening, "Also record the opening again (not needed after an update; about 9 minutes more)");
                } else {
                    // No recording for this lighting yet (first run, or ray tracing switched on): record it.
                    self.record_opening = true;
                    ui.label("Setup translates the game's shaders, plays the opening by itself in a black window to record the graphics it needs (nothing is shown, so the story isn't spoiled - don't touch it), and compiles them ahead, so faces, skin and the first scenes come out right. About 15 minutes, once.");
                    ui.checkbox(&mut self.record_opening, "Include the opening recording (recommended; uses a separate, temporary save)");
                }
            });
            ui.add_space(8.0);
        }
        if self.cfg.engine == Engine::NvidiaRt && self.job.is_none() {
            ui.checkbox(&mut self.rt_preload, "Build all shaders before the game starts, this time")
                .on_hover_text("A few minutes once, then no stutter from new shaders (the launcher shows the time left). Run it again after an update or a new graphics driver. Stopped, it goes on where it was next time.");
        }

        let ready = self.cfg.game_dir.is_some()
            && self.engine_exe().is_some_and(|e| self.cfg.engine != Engine::Vodka || vodka::has_d3d12(&e))
            && !self.blocking();
        let can = ready && !busy;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let play = egui::Button::new(RichText::new("▶   PLAY").size(24.0).strong().color(Color32::WHITE))
                .fill(if can { theme::ACCENT } else { theme::CARD })
                .stroke(if can { egui::Stroke::new(1.0_f32, theme::FLARE.gamma_multiply(0.6)) } else { egui::Stroke::NONE })
                .min_size(egui::vec2(240.0, 56.0))
                .corner_radius(egui::CornerRadius::same(28));
            let r = ui.add_enabled(can, play);
            let r = if setup_done {
                r
            } else if jobs::recorded(&self.cfg) {
                r.on_hover_text("New build or settings: Play first brings the shaders and recorded graphics up to date (a few minutes), then starts the game")
            } else {
                r.on_hover_text("Setup not done: the first session will have missing faces and pop-in (run the first-run setup first)")
            };
            if r.clicked()
                && let Some(exe) = self.engine_exe()
            {
                self.note = None;
                // A copy of every save first (the newest 10 are kept): a session that goes wrong cannot cost one.
                if self.cfg.backup_saves
                    && let Err(e) = saves::backup(&config::saves_dir())
                {
                    self.save_note = Some((true, format!("The save backup before Play failed: {e}")));
                }
                let preload = self.cfg.engine == Engine::NvidiaRt && std::mem::take(&mut self.rt_preload);
                if preload && self.cfg.rt.shader_gen < SHADER_GEN {
                    self.cfg.rt.shader_gen = SHADER_GEN;
                    self.cfg.save();
                }
                // (Not while a preload runs: its progress is shown here.)
                if self.cfg.minimize_while_playing && !preload {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    self.minimized_for_game = true;
                }
                let refresh = if self.cfg.engine == Engine::NvidiaRt { preload } else { !setup_done };
                let mut cfg = self.cfg.clone();
                cfg.story_mods &= self.hosting.is_none();
                self.job = Some((JobKind::Play, jobs::play(exe, cfg, self.hw.clone(), refresh, self.cfg.report_screenshots && self.cfg.reports != Some(false))));
            }
            if self.cfg.engine == Engine::Scarlett
                && ui.add_enabled(can, egui::Button::new(if setup_done { "Run setup again" } else { "Run first-run setup" }).min_size(egui::vec2(0.0, 56.0))).clicked()
                && let Some(exe) = self.exe.clone()
            {
                self.note = None;
                self.job = Some((JobKind::Setup, jobs::setup(exe, self.cfg.clone(), self.hw.clone(), self.record_opening)));
            }
        });

        if let Some((kind, job)) = &self.job {
            ui.add_space(8.0);
            theme::card(ui, "Running", |ui| {
                let st = job.status.lock().unwrap();
                ui.label(RichText::new(&st.step).strong());
                if st.progress >= 0.0 {
                    ui.add(egui::ProgressBar::new(st.progress).show_percentage().fill(theme::ACCENT_DARK));
                } else {
                    ui.add(egui::Spinner::new().color(theme::ACCENT));
                }
                ui.label(RichText::new(&st.detail).small());
                drop(st);
                let label = match kind {
                    JobKind::Play => "Stop the game",
                    JobKind::Setup => "Cancel setup",
                    JobKind::Dlss | JobKind::Fsr | JobKind::Mods => "Cancel the download",
                };
                if ui.button(label).clicked() {
                    job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
        let mut tdr_result = None;
        if let Some((bad, text)) = &self.note {
            ui.add_space(8.0);
            if *bad {
                ui.colored_label(theme::BAD, text);
            } else {
                ui.label(text);
            }
            if text.contains(LOST_DEVICE_HELP)
                && hardware::tdr_delay().is_none_or(|d| d < 10)
                && ui.button("Give the graphics card 10 s before Windows resets it (asks for administrator rights; restart after)").clicked()
            {
                tdr_result = Some(match hardware::set_tdr_delay_10() {
                    Ok(()) => (false, "TdrDelay is 10 s now. Restart Windows for it to take effect.".to_owned()),
                    Err(e) => (true, format!("TdrDelay: {e}")),
                });
            }
        }
        if tdr_result.is_some() {
            self.note = tdr_result;
        }
    }

    /// The Graphics page.
    fn ui_graphics(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        if self.cfg.engine == Engine::Vodka {
            theme::card(ui, "Picture", |ui| {
                ui.label("Tequila keeps its picture settings in the game: press F10 for DLSS, frame generation, HDR, window mode and the rest. They are remembered between sessions. The game draws at your monitor's size. F9 shows its performance panel.");
                ui.add_space(4.0);
                changed |= ui
                    .checkbox(&mut self.cfg.rt.series_s, "Series S profile (lower resolution inside: faster, softer)")
                    .on_hover_text("The console the game is told it runs on. Series X is the one to play on; Series S helps cards with little memory.")
                    .changed();
            });
            return changed;
        }
        if self.cfg.engine == Engine::NvidiaRt {
            theme::card(ui, "Preset", |ui| changed |= ui_preset(ui, &mut self.cfg.rt, &self.hw));
            ui.add_space(8.0);
            theme::card(ui, "Picture", |ui| {
                changed |= ui_rt(ui, &mut self.cfg.rt, self.hw.vendor == hardware::Vendor::Nvidia, &self.hw.gpu, self.hw.vram_gb);
            });
            ui.add_space(8.0);
            theme::card(ui, "Streaming", |ui| {
                changed |= ui
                    .checkbox(&mut self.cfg.rt.scarlett_fixes, "Scarlett's fixes (depth planes in time for tiled lighting, storage workers per CPU core)")
                    .on_hover_text("Ported from the Scarlett build: VICTORY_PLANE_NOW and VICTORY_DSTORAGE_WORKERS=physical. Turn off to compare.")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.cfg.rt.cut_hold, "Wait at scene changes until the scene has loaded (can freeze for seconds in the open world)")
                    .on_hover_text("At a camera cut the game waits (up to 3 s) for its reads and pipelines instead of showing black ground and missing objects")
                    .changed();
            });
            return changed;
        }
        let auto = presets::pick(&self.hw);
        let current = presets::chosen(&self.cfg, &self.hw);
        theme::card(ui, "Preset", |ui| {
            egui::ComboBox::from_label("Preset")
                .selected_text(if self.cfg.preset.is_none() { format!("Automatic: {}", auto.label) } else { current.label.to_owned() })
                .show_ui(ui, |ui| {
                    changed |= ui.selectable_value(&mut self.cfg.preset, None, format!("Automatic: {}", auto.label)).changed();
                    for p in presets::ALL {
                        changed |= ui
                            .selectable_value(&mut self.cfg.preset, Some(p.name.to_owned()), format!("{}{}", p.label, if p.tested { "" } else { " (untested)" }))
                            .changed();
                    }
                });
            ui.label(RichText::new(current.about).small().color(theme::TEXT_DIM));
        });
        ui.add_space(8.0);
        theme::card(ui, "Picture", |ui| {
            ui.horizontal(|ui| {
                ui.label("Lighting:");
                changed |= ui.radio_value(&mut self.cfg.lighting, Lighting::Fast, "Standard").on_hover_text("The game's lighting without ray tracing (recommended)").changed();
                changed |= ui.radio_value(&mut self.cfg.lighting, Lighting::Balanced, "Brighter shadows").on_hover_text("Adds a fill light where shadows come out too dark: same speed, an approximation").changed();
                changed |= ui.radio_value(&mut self.cfg.lighting, Lighting::RayTraced, "Ray traced").on_hover_text("The game's own ray tracing: right lighting, much slower").changed();
            });
            ui.horizontal(|ui| {
                ui.label("Render scale:");
                changed |= ui.radio_value(&mut self.cfg.render_scale, 1.0, "Full").changed();
                changed |= ui.radio_value(&mut self.cfg.render_scale, 0.75, "75%").on_hover_text("Less work for the graphics card, a little softer").changed();
                changed |= ui.radio_value(&mut self.cfg.render_scale, 0.5, "50%").on_hover_text("Much less work for the graphics card, softer; helps weaker cards, not a slow CPU").changed();
            });
            ui.horizontal(|ui| {
                ui.label("Console mode:");
                let preset_console = current.console;
                changed |= ui
                    .radio_value(&mut self.cfg.console, None, format!("Automatic ({})", if preset_console == "series-s" { "Series S" } else { "Series X" }))
                    .changed();
                changed |= ui.radio_value(&mut self.cfg.console, Some("series-x".into()), "Series X").on_hover_text("Full resolution (the game renders at 1440p and upscales)").changed();
                changed |= ui
                    .radio_value(&mut self.cfg.console, Some("series-s".into()), "Series S")
                    .on_hover_text("Lower resolution and smaller memory budgets: easier on the graphics card and VRAM; does little for a slow CPU")
                    .changed();
            });
            changed |= ui
                .checkbox(&mut self.cfg.cut_hold, "Hold the picture at scene changes until the scene has loaded")
                .on_hover_text("After a camera cut the last picture stays up to 0.8 s while the new scene streams in, instead of showing black ground and missing textures")
                .changed();
            changed |= ui.checkbox(&mut self.cfg.hooks, "Faster memory hooks (10-15 ms a frame less; a few small textures may flicker)").changed();
        });
        changed
    }

    /// The Controls & mods page.
    fn ui_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        if self.cfg.engine == Engine::Vodka {
            theme::card(ui, "Controls", |ui| {
                ui.label("Tequila has mouse & keyboard and controllers built in. Change keys in the game: F10 > Key bindings.");
            });
            ui.add_space(8.0);
            theme::card(ui, "Mods & mod menu (VISE)", |ui| self.ui_vise(ui));
            ui.add_space(8.0);
            theme::card(ui, "Online free-roam (FasterMP, formerly SixM)", |ui| changed |= self.ui_sixm(ui));
            ui.add_space(8.0);
            theme::card(ui, "More mods (PortWatch catalogue)", |ui| self.ui_catalog(ui));
            return changed;
        }
        if self.cfg.engine == Engine::NvidiaRt {
            theme::card(ui, "Controls", |ui| {
                // One choice for the controls: keyboard and mouse sets its keys, the mouse and the
                // prompts together (three separate boxes did not agree with each other).
                let mut keyboard = self.cfg.rt.native_mouse;
                changed |= ui.radio_value(&mut keyboard, false, "Controller").changed();
                changed |= ui.radio_value(&mut keyboard, true, "Keyboard & mouse (GTA V PC keys)").changed();
                self.cfg.rt.native_mouse = keyboard;
                self.cfg.rt.keyboard_icons = keyboard;
                self.cfg.kbm = keyboard;
                if keyboard {
                    ui.add_space(4.0);
                    egui::Grid::new("keys").num_columns(2).spacing([24.0, 3.0]).show(ui, |ui| {
                        for (keys, what) in KEYS {
                            ui.label(RichText::new(*keys).strong().color(theme::TEAL));
                            ui.label(*what);
                            ui.end_row();
                        }
                    });
                    ui.label(
                        RichText::new("The game's prompts show these keys. Change them in bindings.ini in %LOCALAPPDATA%/victory; [ and ] change the mouse speed in the game.")
                            .small()
                            .color(theme::TEXT_DIM),
                    );
                    ui.horizontal(|ui| {
                        if ui.small_button("Open bindings.ini").clicked() {
                            let file = config::engine_home().join("bindings.ini");
                            if file.is_file() {
                                let _ = std::process::Command::new("notepad").arg(file).spawn();
                            } else {
                                self.note = Some((false, "bindings.ini is written at the first start with keyboard & mouse.".into()));
                            }
                        }
                    });
                    changed |= ui
                        .checkbox(&mut self.cfg.rt.mouse_1to1, "1:1 mouse aiming (experimental: if the camera does not turn, untick it)")
                        .on_hover_text("The mouse goes straight into the game's own aiming. Off, the mouse drives the camera like a stick: always works, a little less direct.")
                        .changed();
                }
            });
            ui.add_space(8.0);
            theme::card(ui, "Mods", |ui| {
                changed |= ui
                    .checkbox(&mut self.cfg.rt.mod_menu, "Mod menu (Insert opens it): teleport, vehicles, god mode, weather... (offline)")
                    .on_hover_text("The Swave mod menu (from VIctory-TUFF): an overlay over the game window. Insert opens and closes it; arrow keys, Enter and Backspace work it. F8 saves where you stand to %LOCALAPPDATA%/victory/test-spots.txt.")
                    .changed();
            });
            return changed;
        }
        theme::card(ui, "Controls", |ui| {
            changed |= ui
                .checkbox(&mut self.cfg.kbm, "Mouse & keyboard (GTA PC layout - press F2 or ~ in game to lock the mouse for looking, Esc to free it)")
                .on_hover_text("W A S D move, mouse looks, left/right click shoot/aim, Shift sprint, Space jump, F enter vehicle, R reload, Tab weapon wheel, Q cover, E interact, Ctrl crouch, C look back, V camera, P pause, M phone. An Xbox controller works at the same time.")
                .changed();
            if self.cfg.kbm {
                ui.horizontal(|ui| {
                    ui.label("Mouse sensitivity:");
                    changed |= ui.add(egui::Slider::new(&mut self.cfg.mouse_sensitivity, 0.25..=3.0).step_by(0.05)).changed();
                    changed |= ui.checkbox(&mut self.cfg.mouse_invert_y, "Invert Y").changed();
                });
            }
        });
        changed
    }

    /// VISE: install or update, on or off, its plugins one by one, and the folders to drop mods into.
    fn ui_vise(&mut self, ui: &mut egui::Ui) {
        let Some(dir) = self.vodka_exe.as_deref().and_then(|e| e.parent()).map(std::path::Path::to_path_buf) else {
            ui.label("vodka\\vodka.exe is not in this folder.");
            return;
        };
        let busy = self.busy();
        let installed = vise::installed(&dir);
        ui.label("VISE (github.com/letilav0/VISE, MIT) is the script hook: it loads .asi mods and Luau scripts into the game, and brings a mod menu - vehicles, weapons, teleports, god mode, noclip, outfits, weather. In the game, F4 or Insert opens it (once the shaders are built).");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            match &installed {
                Some(v) => ui.label(RichText::new(format!("✔ VISE {v} installed")).color(theme::GOOD)),
                None => ui.label(RichText::new("Not installed").color(theme::TEXT_DIM)),
            };
            if ui
                .add_enabled(!busy, egui::Button::new(if installed.is_some() { "Update to the newest" } else { "Install VISE (about 10 MB)" }))
                .on_hover_text("The newest release from VISE's GitHub; every file is checked against the release's SHA-256 list. Your vise.ini and menu settings are kept.")
                .clicked()
            {
                self.note = None;
                self.job = Some((JobKind::Mods, jobs::get_vise(dir.clone())));
            }
        });
        if let Some((JobKind::Mods, job)) = &self.job {
            let st = job.status.lock().unwrap();
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().color(theme::ACCENT));
                ui.label(format!("{} {}", st.step, st.detail));
            });
        } else if let Some((bad, text)) = &self.note {
            ui.colored_label(if *bad { theme::BAD } else { theme::GOOD }, text);
        }
        if installed.is_none() {
            return;
        }
        let mut err = None;
        ui.add_enabled_ui(!busy, |ui| {
            let mut on = vise::enabled(&dir);
            if ui.checkbox(&mut on, "Load VISE with the game").changed()
                && let Err(e) = vise::set_enabled(&dir, on)
            {
                err = Some(e);
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Plugins (.asi):").strong());
            for (name, mut on) in vise::plugins(&dir) {
                let hint = match name.to_ascii_lowercase().as_str() {
                    "vise-menu.asi" => " - the mod menu (F4 / Insert)",
                    "vise-mnk.asi" => " - VISE's own mouse & keyboard (off: Tequila has its own)",
                    "vise-luau.asi" => " - runs the Luau scripts in scripts\\",
                    "vise-vfs.asi" => " - loose file mods from mods\\ and mods\\stream\\",
                    "hello.asi" => " - a sample",
                    _ => "",
                };
                if ui.checkbox(&mut on, format!("{name}{hint}")).changed()
                    && let Err(e) = vise::set_plugin(&dir, &name, on)
                {
                    err = Some(e);
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Scripts (.luau):").strong());
            for (name, mut on) in vise::scripts(&dir) {
                let hint = match name.to_ascii_lowercase().as_str() {
                    "nofilter.luau" => " - NoFilter: no vignette or colour tint (U compares)",
                    "siren-yield.luau" => " - Make Way: traffic moves aside for your siren (Ctrl + J)",
                    _ => "",
                };
                if ui.checkbox(&mut on, format!("{name}{hint}")).changed()
                    && let Err(e) = vise::set_script(&dir, &name, on)
                {
                    err = Some(e);
                }
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (label, sub) in [("Open plugins folder (.asi mods)", "plugins"), ("Open scripts folder (.luau)", "scripts"), ("Open mods folder (files)", "mods")] {
                if ui.small_button(label).clicked() {
                    let folder = dir.join(sub);
                    let _ = std::fs::create_dir_all(&folder);
                    let _ = std::process::Command::new("explorer").arg(folder).spawn();
                }
            }
        });
        ui.label(RichText::new("Close the game before turning mods on or off. Mods run code on your PC: only add ones you trust.").small().color(theme::TEXT_DIM));
        if let Some(e) = err {
            self.note = Some((true, format!("VISE: {e}")));
        }
    }

    /// SixM: pick the server the game joins (or none, and browse with F8 in game), and host one.
    fn ui_sixm(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.label("FasterMP (formerly SixM; fastermp.app, GPL-3.0, built from source): online free roam, races and deathmatch with other players - everyone on their own PC with Tequila. In game, F8 opens the server browser and F9 the console.");
        if !sixm::installed() {
            ui.label(RichText::new("sixm\\sixm_host.dll and sixm\\sixm.dll are not in this folder.").color(theme::TEXT_DIM));
            return false;
        }
        changed |= self.ui_host(ui);
        ui.add_space(6.0);
        ui.label(RichText::new("Join a game").strong());
        ui.label(RichText::new("Paste the address your host gave you into Server, or type browse to pick a public server with F8 in game, then press Play.").small().color(theme::TEXT_DIM));
        egui::Grid::new("sixm").num_columns(2).show(ui, |ui| {
            ui.label("Your name");
            changed |= ui.text_edit_singleline(&mut self.cfg.sixm_name).changed();
            ui.end_row();
            ui.label("Server");
            changed |= ui.add(egui::TextEdit::singleline(&mut self.cfg.sixm_server).hint_text("host:port, or browse - empty to play offline")).changed();
            ui.end_row();
        });
        ui.label(
            RichText::new("Joins once you are in the world. Switching servers while playing: F8 in game. Online sessions turn VISE off and put it back after. Only join servers you trust.")
                .small()
                .color(theme::TEXT_DIM),
        );
        changed
    }

    /// Mods from PortWatch's catalogue that testers marked as working on VODKA, installed into VISE's folders.
    fn ui_catalog(&mut self, ui: &mut egui::Ui) {
        use std::sync::atomic::Ordering::Relaxed;
        let Some(dir) = self.vodka_exe.as_deref().and_then(|e| e.parent()).map(std::path::Path::to_path_buf) else {
            return;
        };
        if vise::installed(&dir).is_none() {
            ui.label(RichText::new("Install VISE first (above): these mods load through it.").color(theme::TEXT_DIM));
            return;
        }
        ui.label("Mods listed on portwatch-vi.xyz that testers marked as working on VODKA. Install puts a mod's newest release into VISE's folders; Remove takes exactly those files away. Mods are other people's code: check a mod's page and only install ones you trust.");
        let busy = self.catalog_busy.load(Relaxed);
        if ui.add_enabled(!busy, egui::Button::new("Load the list")).clicked() {
            let (slot, ctx) = (self.catalog.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                *slot.lock().unwrap() = Some(catalog::fetch());
                ctx.request_repaint();
            });
        }
        if let Some((bad, text)) = self.catalog_note.lock().unwrap().clone() {
            ui.colored_label(if bad { theme::BAD } else { theme::GOOD }, text);
        }
        if busy {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().color(theme::ACCENT));
                ui.label("Working...");
            });
        }
        let list = self.catalog.lock().unwrap().clone();
        let entries = match list {
            Some(Ok(e)) => e,
            Some(Err(e)) => {
                ui.colored_label(theme::BAD, e);
                return;
            }
            None => return,
        };
        let installed = catalog::installed(&dir);
        egui::ScrollArea::vertical().max_height(360.0).id_salt("catalog").show(ui, |ui| {
            for e in entries {
                ui.horizontal(|ui| {
                    let ui_ctx = ui.ctx().clone();
                    let run = |action: fn(&std::path::Path, &str) -> Result<String, String>| {
                        let (note, flag, ctx, dir, repo) = (self.catalog_note.clone(), self.catalog_busy.clone(), ui_ctx.clone(), dir.clone(), e.repo.clone());
                        flag.store(true, Relaxed);
                        std::thread::spawn(move || {
                            let r = action(&dir, &repo);
                            *note.lock().unwrap() = Some(match r {
                                Ok(t) => (false, t),
                                Err(t) => (true, format!("{repo}: {t}")),
                            });
                            flag.store(false, Relaxed);
                            ctx.request_repaint();
                        });
                    };
                    match installed.get(&e.repo) {
                        Some(tag) => {
                            if ui.add_enabled(!busy, egui::Button::new("Update").small()).on_hover_text(format!("Installed: {tag}")).clicked() {
                                run(catalog::install);
                            }
                            if ui.add_enabled(!busy, egui::Button::new("Remove").small()).clicked() {
                                run(|d, r| catalog::remove(d, r).map(|()| format!("{r} removed")));
                            }
                        }
                        None => {
                            if ui.add_enabled(!busy, egui::Button::new("Install").small()).clicked() {
                                run(catalog::install);
                            }
                        }
                    }
                    if ui.small_button("Page").clicked() {
                        let _ = std::process::Command::new("explorer").arg(format!("https://github.com/{}", e.repo)).spawn();
                    }
                    ui.label(RichText::new(&e.name).strong());
                    ui.label(RichText::new(format!("{} · {} likes · works on VODKA for {}/{} testers", e.category, e.likes, e.vodka_yes, e.vodka_of)).small().color(theme::TEXT_DIM));
                });
                if !e.description.is_empty() {
                    ui.label(RichText::new(&e.description).small().color(theme::TEXT_DIM));
                }
                ui.add_space(2.0);
            }
        });
    }

    /// Host a SixM server from this PC: one code for friends to paste.
    fn ui_host(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.add_space(6.0);
        ui.label(RichText::new("Host a game").strong());
        if let Some(h) = &self.hosting {
            let st = h.state.lock().unwrap().clone();
            if let Some(e) = &st.error {
                ui.colored_label(theme::BAD, e);
            } else if let Some(addr) = &st.address {
                ui.horizontal(|ui| {
                    ui.label("Code for your friends:");
                    ui.label(RichText::new(addr).strong().color(theme::GOOD));
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(addr.clone());
                    }
                });
                ui.label(RichText::new(format!("{} · they paste it into Server below and press Play. You join your own game automatically.", st.step)).small().color(theme::TEXT_DIM));
            } else {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().color(theme::ACCENT));
                    ui.label(&st.step);
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
            if ui.button("Stop hosting").clicked() {
                self.hosting = None;
            }
            return false;
        }
        ui.horizontal(|ui| {
            changed |= ui
                .radio_value(&mut self.cfg.host_via, host::Via::Playit, "Over the internet (playit.gg)")
                .on_hover_text("Friends need nothing: they paste your code. The first time, you approve this PC once on playit.gg (free).")
                .changed();
            changed |= ui
                .radio_value(&mut self.cfg.host_via, host::Via::Tailscale, "Private group (Tailscale)")
                .on_hover_text("Everyone installs Tailscale and is in your Tailscale network (invite them once). Traffic goes straight between your PCs.")
                .changed();
        });
        if self.cfg.host_via == host::Via::Tailscale {
            ui.horizontal(|ui| {
                if !host::has_tailscale() && ui.small_button("Get Tailscale").clicked() {
                    let _ = std::process::Command::new("explorer").arg("https://tailscale.com/download").spawn();
                }
                if ui.small_button("Invite friends to your Tailscale").clicked() {
                    let _ = std::process::Command::new("explorer").arg("https://login.tailscale.com/admin/users").spawn();
                }
            });
        }
        if ui.add_enabled(!self.busy(), egui::Button::new("Start hosting")).on_hover_text("Runs a private FasterMP server on this PC while the launcher is open.").clicked() {
            match host::start(self.cfg.host_via, &self.cfg.sixm_name) {
                Ok(h) => {
                    self.hosting = Some(h);
                    self.cfg.sixm_server = format!("127.0.0.1:{}", host::PORT);
                    changed = true;
                }
                Err(e) => self.note = Some((true, e)),
            }
        }
        changed
    }

    /// The launcher's own options (Tools page).
    fn ui_launcher_options(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        theme::card(ui, "Launcher", |ui| {
            changed |= ui.checkbox(&mut self.cfg.minimize_while_playing, "Minimise the launcher while the game runs").changed();
            changed |= ui.checkbox(&mut self.cfg.check_updates, "Check for updates at start").changed();
            if discord::available() {
                if ui.checkbox(&mut self.cfg.discord, "Show what I'm playing on Discord").changed() {
                    changed = true;
                    if sixm::installed()
                        && let Err(e) = sixm::set_discord(self.cfg.discord, false)
                    {
                        self.note = Some((true, format!("FasterMP's Discord status could not be changed: {e}")));
                    }
                }
                ui.label(RichText::new("Your Discord profile shows story mode, online or co-op and for how long - never the server or your name.").small().color(theme::TEXT_DIM));
            }
            if report::available() {
                let mut on = self.cfg.reports != Some(false);
                if ui.checkbox(&mut on, "Send a report after each session (hardware, fps, crash logs)").changed() {
                    self.cfg.reports = Some(on);
                    changed = true;
                }
                if on {
                    changed |= ui.checkbox(&mut self.cfg.report_screenshots, "   with up to 4 small screenshots").changed();
                }
            }
        });
        changed
    }

    /// The Your PC page.
    fn ui_pc(&mut self, ui: &mut egui::Ui) {
        let hw = &self.hw;
        theme::card(ui, "Your PC", |ui| {
            egui::Grid::new("hw").num_columns(2).spacing([20.0, 4.0]).show(ui, |ui| {
                for (what, value) in [
                    ("CPU", format!("{} ({} threads, AVX2 {})", hw.cpu, hw.threads, if hw.avx2 { "yes" } else { "NO" })),
                    ("GPU", format!("{} - {:.0} GB, driver {}", hw.gpu, hw.vram_gb, hw.driver)),
                    ("Memory", format!("{:.0} GB RAM ({:.1} free), RAM + page file {:.0} GB", hw.ram_gb, hw.free_ram_gb, hw.commit_limit_gb)),
                    ("Windows", hw.windows.clone()),
                ] {
                    ui.label(RichText::new(what).color(theme::TEXT_DIM));
                    ui.label(value);
                    ui.end_row();
                }
            });
        });
        let findings = self.hw.findings();
        if !findings.is_empty() {
            ui.add_space(8.0);
            for f in findings {
                ui.colored_label(if f.blocking { theme::BAD } else { theme::WARN }, format!("{} {}", if f.blocking { "✖" } else { "⚠" }, f.text));
            }
        }
    }
}

/// The keyboard & mouse layout the engine ships (its `bindings.ini`), for the Controls page.
const KEYS: &[(&str, &str)] = &[
    ("W A S D", "Move"),
    ("Mouse", "Look"),
    ("Right / left click", "Aim / shoot"),
    ("Shift", "Sprint"),
    ("Space", "Jump"),
    ("F", "Enter or leave a vehicle"),
    ("E", "Interact"),
    ("R", "Reload"),
    ("Tab", "Weapon wheel"),
    ("Q", "Cover"),
    ("Ctrl", "Crouch"),
    ("C", "Look behind"),
    ("V", "Camera view"),
    ("Esc / P", "Pause and map"),
    ("Arrow keys", "Phone"),
];

/// Appended to the note after a session that lost the graphics card (Kemerd/VIctory-NVIDIA-RT's advice).
const LOST_DEVICE_HELP: &str = "\nThe graphics card stopped answering. These layers push the card harder and longer than most games: take off any GPU overclock or undervolt (MSI Afterburner, the NVIDIA app's auto-tune) and test at stock clocks; and give Windows more time before it resets the card (the button below sets TdrDelay to 10 s).";

/// The NVIDIA-RT layer's choices (its `PLAY.cmd`'s ten). Returns whether one changed.
fn ui_rt(ui: &mut egui::Ui, rt: &mut config::RtSettings, nvidia: bool, gpu: &str, vram_gb: f64) -> bool {
    let mut changed = false;
    // A card with little memory and settings that need more: a report from an RTX 3060 Ti (8 GB) at 4K with frame
    // generation asked for (2026-11-27) had the card full, 12.6 GB spilled into the PC's memory, 13,220 textures
    // held back in 5 s for want of room, 1% lows of 3.3 fps.
    let heavy = rt::too_heavy_for(rt, vram_gb);
    if !heavy.is_empty() {
        ui.colored_label(
            Color32::from_rgb(220, 80, 70),
            format!("⚠ {vram_gb:.0} GB of video memory is not enough for: {}. Textures stay blurry or missing and the game stutters.", heavy.join(", ")),
        );
        if ui.button("Use the settings for cards with 8-10 GB").on_hover_text("2560x1440, Series S, DLSS Performance, frame generation not loaded").clicked() {
            rt::fit_low_vram(rt);
            changed = true;
        }
    }
    if !nvidia {
        ui.colored_label(Color32::from_rgb(210, 160, 50), "⚠ This layer is made for NVIDIA RTX cards: DLSS, frame generation and Reflex need one.");
    }
    egui::Grid::new("rt").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
        ui.label("Resolution");
        egui::ComboBox::from_id_salt("rt-res")
            .selected_text(res_label(&rt.res))
            .show_ui(ui, |ui| {
                for (v, l) in [
                    ("1440", "2560x1440"),
                    ("1080to1440", "1920x1080 upscaled to 1440 (faster)"),
                    ("4k", "3840x2160"),
                    ("3440x1440", "3440x1440 (21:9)"),
                    ("wide", "5120x1440 (32:9)"),
                ] {
                    changed |= ui.selectable_value(&mut rt.res, v.to_owned(), l).changed();
                }
            });
        ui.end_row();
        ui.label("Window");
        ui.horizontal(|ui| {
            changed |= ui.radio_value(&mut rt.windowed, false, "Fullscreen, no border").changed();
            changed |= ui.radio_value(&mut rt.windowed, true, "In a window").changed();
        });
        ui.end_row();
        ui.label("DLSS");
        ui.horizontal(|ui| {
            for (v, l) in [("quality", "Quality"), ("balanced", "Balanced"), ("performance", "Performance"), ("dlaa", "DLAA"), ("off", "Off")] {
                changed |= ui.radio_value(&mut rt.dlss, v.to_owned(), l).changed();
            }
        });
        ui.end_row();
        ui.label("Frame generation");
        let rtx50 = gpu.contains("RTX 50");
        egui::ComboBox::from_id_salt("rt-fg")
            .selected_text(match rt.framegen {
                0 => "Off, or as saved in F1".to_owned(),
                1 => "Not loaded".to_owned(),
                n => format!("{n}x from the start"),
            })
            .show_ui(ui, |ui| {
                changed |= ui.selectable_value(&mut rt.framegen, 0, "Off, or as saved in F1 (turning it on in F1 needs its Save and restart)").changed();
                changed |= ui.selectable_value(&mut rt.framegen, 2, "2x from the start").changed();
                for n in 3..=6 {
                    let label = if rtx50 { format!("{n}x from the start") } else { format!("{n}x from the start (needs an RTX 50)") };
                    changed |= ui.selectable_value(&mut rt.framegen, n, label).changed();
                }
                changed |= ui.selectable_value(&mut rt.framegen, 1, "Not loaded (saves 1.5-2 GB of VRAM)").changed();
            });
        ui.end_row();
        ui.label("Frame gen type");
        ui.horizontal(|ui| {
            changed |= ui
                .radio_value(&mut rt.fg_type, "auto".to_owned(), "Auto")
                .on_hover_text("DLSS frame generation on an RTX 40/50, else AMD FSR 3 (2x)")
                .changed();
            changed |= ui.radio_value(&mut rt.fg_type, "dlss".to_owned(), "DLSS").changed();
            changed |= ui
                .radio_value(&mut rt.fg_type, "fsr".to_owned(), "AMD FSR 3")
                .on_hover_text("2x at most. On Series X it needs DLSS upscaling (an RTX card); other cards: Series S")
                .changed();
        });
        ui.end_row();
        ui.label("NVIDIA Reflex");
        ui.horizontal(|ui| {
            changed |= ui.radio_value(&mut rt.reflex, "boost".to_owned(), "On + boost").changed();
            changed |= ui.radio_value(&mut rt.reflex, "on".to_owned(), "On").changed();
            changed |= ui.radio_value(&mut rt.reflex, "off".to_owned(), "Off").on_hover_text("Frame generation turns it on anyway").changed();
        });
        ui.end_row();
        ui.label("Frame cap");
        egui::ComboBox::from_id_salt("rt-fps")
            .selected_text(if rt.fps_cap >= 1000 { "None".to_owned() } else { rt.fps_cap.to_string() })
            .show_ui(ui, |ui| {
                for (v, l) in [(1000, "None"), (30, "30"), (60, "60"), (120, "120"), (144, "144")] {
                    changed |= ui.selectable_value(&mut rt.fps_cap, v, l).changed();
                }
            });
        ui.end_row();
        ui.label("Console");
        ui.horizontal(|ui| {
            changed |= ui.radio_value(&mut rt.series_s, false, "Series X (recommended)").changed();
            changed |= ui.radio_value(&mut rt.series_s, true, "Series S").on_hover_text("1280x720 inside: much softer; only for weaker cards").changed();
        });
        ui.end_row();
        ui.label("Lighting");
        ui.add_enabled_ui(!rt.ray_tracing, |ui| {
            ui.horizontal(|ui| {
                changed |= ui
                    .radio_value(&mut rt.light, "both".to_owned(), "Probes + fill light")
                    .on_hover_text("Scarlett's light probes (no violet vegetation, no stale light) plus this layer's fill light in the shadows")
                    .changed();
                changed |= ui
                    .radio_value(&mut rt.light, "probes".to_owned(), "Probes (Scarlett)")
                    .on_hover_text("As the Scarlett build lights it: the game's probes only; shadows darker")
                    .changed();
                changed |= ui
                    .radio_value(&mut rt.light, "fill".to_owned(), "Fill light (original)")
                    .on_hover_text("As VIctory-NVIDIA ships it: a stand-in fill light, the probes left out")
                    .changed();
            });
        });
        ui.end_row();
        ui.label("Shaders");
        ui.horizontal(|ui| {
            let mut wait = rt.first_wait_ms > 0;
            if ui
                .checkbox(&mut wait, "Wait for a new shader instead of skipping what uses it")
                .on_hover_text("Fewer black or missing objects while shaders are still being built (a fresh cache, after an update), at the cost of short stutters. inkVI's first-use wait")
                .changed()
            {
                rt.first_wait_ms = if wait { 250 } else { 0 };
                changed = true;
            }
        });
        ui.end_row();
        ui.label("Speed");
        ui.horizontal(|ui| {
            changed |= ui.radio_value(&mut rt.fast, true, "Fast (recommended)").changed();
            changed |= ui.radio_value(&mut rt.fast, false, "Plain").on_hover_text("The official release's settings").changed();
            if rt.fast {
                changed |= ui
                    .checkbox(&mut rt.pieces, "pipelines from pieces")
                    .on_hover_text("Kemerd: pipelines built from the game's loose parts, so more is drawn. Some vertex inputs are guessed: turn off if meshes look stretched or distorted")
                    .changed();
            }
        });
        ui.end_row();
    });
    changed |= ui.checkbox(&mut rt.hdr, "HDR10 (turn Windows HDR on first)").changed();
    changed |= ui
        .checkbox(&mut rt.partial_textures, "Partial texture refresh (experimental: froze the game in a test)")
        .on_hover_text("Ahmedx360: a changed texture is re-read only where it changed. Less CPU per frame; new, turn off if textures look wrong")
        .changed();
    changed |= ui
        .checkbox(&mut rt.clean_skin, "Cleaner character skin (may cost some fps)")
        .on_hover_text("victory-sley-fork measured no more pixelated, noisy skin with textures refreshed only once memory holds still")
        .changed();
    changed |= ui
        .checkbox(&mut rt.card_boost, "16 GB card memory boost (experimental; needs Resizable BAR on)")
        .on_hover_text("Vice-Tay's settings for 16 GB cards: the game's small buffers and read windows kept in the card's memory (4 GB through Resizable BAR). 16 -> 27 fps on an 8-core PC with an RTX 5080 there; not measured on other PCs yet")
        .changed();
    changed |= ui
        .checkbox(&mut rt.indoor_reflections, "Indoor floor reflections fix (frosted floors; may dull outdoor reflections)")
        .on_hover_text("Reflections that find nothing are held to the room's light instead of the sky's: clean floors indoors. Turn off if cars or windows outdoors look dull")
        .changed();
    changed |= ui
        .checkbox(&mut rt.motion_blur, "Motion blur (the game's own; off: no ghosting or blocky smears on camera turns)")
        .on_hover_text("At these frame rates the game's motion blur smears twice as long as on the console and leaves blocks of an older picture when the camera turns")
        .changed();
    ui.horizontal(|ui| {
        ui.label("Texture detail:");
        changed |= ui.radio_value(&mut rt.mip_drop, 0, "Full").changed();
        changed |= ui.radio_value(&mut rt.mip_drop, 1, "Lower (8 GB cards)").on_hover_text("Large textures one level down: less video memory").changed();
        changed |= ui.radio_value(&mut rt.mip_drop, 2, "Lowest").changed();
    });
    if rt.res == "wide" || rt.res.contains('x') {
        changed |= ui.checkbox(&mut rt.ui_stretch, "Stretch the interface across the ultrawide screen (instead of 16:9 in the middle)").changed();
    }
    changed |= ui
        .checkbox(&mut rt.ray_tracing, "The game's own ray tracing (experimental: 5-8 fps)")
        .on_hover_text("VICTORY_RT_NATIVE: the title's builder calls on the RTX cores")
        .changed();
    ui.label(
        RichText::new("In the game: F1 settings menu (keys can be rebound there), F3 stats. The launcher's resolution, DLSS, frame generation, HDR and window choices win over what F1 saved; every other F1 choice is kept.")
            .small()
            .weak(),
    );
    changed
}

/// Bytes in a folder and everything under it.
fn dir_size(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

impl App {
    /// Verify game files; storage (cache sizes, clearing a cache).
    fn ui_tools(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Tools").default_open(true).show(ui, |ui| {
            let busy = self.busy();
            ui.horizontal(|ui| {
                let running = self.verify.as_ref().is_some_and(|v| v.lock().unwrap().is_none());
                if ui
                    .add_enabled(self.cfg.game_dir.is_some() && !running, egui::Button::new("Verify game files"))
                    .on_hover_text("Checks that every archive and pack is there, not empty, and readable. Reads only: nothing in the game folder is changed.")
                    .clicked()
                    && let Some(dir) = self.cfg.game_dir.clone()
                {
                    let slot = Arc::new(Mutex::new(None));
                    let s = slot.clone();
                    std::thread::spawn(move || *s.lock().unwrap() = Some(verify::check(&dir)));
                    self.verify = Some(slot);
                }
                if running {
                    ui.add(egui::Spinner::new());
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
                }
            });
            if let Some(v) = &self.verify
                && let Some(r) = v.lock().unwrap().as_ref()
            {
                let color = if r.problems.is_empty() { Color32::from_rgb(90, 170, 90) } else { Color32::from_rgb(220, 80, 70) };
                ui.colored_label(color, r.summary());
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Storage").strong());
                if ui.small_button("Measure").clicked() {
                    self.storage = Some([dir_size(&config::cache_dir()), dir_size(&config::rt_cache_dir()), dir_size(&config::logs_dir()), dir_size(&config::saves_dir())]);
                }
            });
            if let Some([scarlett, rt, logs, saves]) = self.storage {
                let gb = |b: u64| format!("{:.2} GB", b as f64 / 1e9);
                let mut clear = None;
                egui::Grid::new("storage").num_columns(3).spacing([12.0, 2.0]).show(ui, |ui| {
                    ui.label("Scarlett shaders and pipelines");
                    ui.label(gb(scarlett));
                    if ui
                        .add_enabled(!busy && scarlett > 0, egui::Button::new("Clear"))
                        .on_hover_text("Built again by the next setup or Play (minutes); the opening recording is lost too")
                        .clicked()
                    {
                        clear = Some(config::cache_dir());
                    }
                    ui.end_row();
                    ui.label("NVIDIA-RT shaders and pipelines");
                    ui.label(gb(rt));
                    if ui.add_enabled(!busy && rt > 0, egui::Button::new("Clear")).on_hover_text("Built again while playing").clicked() {
                        clear = Some(config::rt_cache_dir());
                    }
                    ui.end_row();
                    ui.label("Logs");
                    ui.label(gb(logs));
                    if ui.add_enabled(!busy && logs > 0, egui::Button::new("Clear")).clicked() {
                        clear = Some(config::logs_dir());
                    }
                    ui.end_row();
                    ui.label("Saves (never cleared here)");
                    ui.label(gb(saves));
                    ui.end_row();
                });
                if let Some(dir) = clear {
                    let _ = std::fs::remove_dir_all(&dir);
                    if dir == config::cache_dir() {
                        self.cfg.setup_done_for = None;
                        self.cfg.save();
                    }
                    self.storage = None;
                }
            }
        });
    }
}

impl App {
    /// Saves: what there is, backup, export, import from other builds.
    fn ui_saves(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Saves").default_open(true).show(ui, |ui| {
            let busy = self.busy();
            if busy {
                ui.label(RichText::new("While the game runs, saves are only shown: import and export after it has closed.").small().weak());
            }
            let data = config::saves_dir();
            let mine = saves::ours(&data);
            if mine.is_empty() {
                ui.label("No saves yet.");
            }
            for s in &mine {
                ui.label(format!("• {}", s.label()));
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy && !mine.is_empty(), egui::Button::new("Back up now")).clicked() {
                    self.save_note = Some(match saves::backup(&data) {
                        Ok(Some(f)) => (false, format!("Backed up to {}", f.display())),
                        Ok(None) => (false, "Nothing to back up.".into()),
                        Err(e) => (true, format!("Backup failed: {e}")),
                    });
                }
                if ui.add_enabled(!busy && !mine.is_empty(), egui::Button::new("Export to a zip...")).clicked()
                    && let Some(to) = rfd::FileDialog::new().set_title("Export saves").set_file_name("gta-saves.zip").add_filter("zip", &["zip"]).save_file()
                {
                    self.save_note = Some(match saves::export(&data, &to) {
                        Ok(n) => (false, format!("Exported {n} files to {}", to.display())),
                        Err(e) => (true, format!("Export failed: {e}")),
                    });
                }
                if ui.button("Open backups folder").clicked() {
                    let _ = std::fs::create_dir_all(saves::backups_dir());
                    let _ = std::process::Command::new("explorer").arg(saves::backups_dir()).spawn();
                }
            });
            if ui.checkbox(&mut self.cfg.backup_saves, "Back up every save before each Play (the newest 10 kept)").changed() {
                self.cfg.save();
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Import").strong());
            ui.label(
                RichText::new("An imported save becomes the newest version of its slot; what you had stays on disk under it (and in the backups).")
                    .small()
                    .weak(),
            );
            let mut pick_from: Option<std::path::PathBuf> = None;
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (label, path) in saves::known_sources(&data) {
                        if ui.button(format!("From {label}")).on_hover_text(path.display().to_string()).clicked() {
                            pick_from = Some(path);
                        }
                    }
                    if ui.button("From a folder...").on_hover_text("Another build's data or saves folder, or XCL's gamesave folder").clicked()
                        && let Some(dir) = rfd::FileDialog::new().set_title("A folder with saves").pick_folder()
                    {
                        pick_from = Some(dir);
                    }
                    if ui.button("From a zip...").on_hover_text("A zip this launcher exported or backed up").clicked()
                        && let Some(f) = rfd::FileDialog::new().set_title("A saves zip").add_filter("zip", &["zip"]).pick_file()
                    {
                        pick_from = Some(f);
                    }
                });
            });
            if let Some(path) = pick_from {
                match saves::read_source(&path) {
                    Ok(slots) => {
                        let ticked = slots
                            .into_iter()
                            .map(|s| {
                                let story = s.is_story();
                                (s, story)
                            })
                            .collect();
                        self.save_pick = Some((path, ticked));
                        self.save_note = None;
                    }
                    Err(e) => self.save_note = Some((true, e)),
                }
            }
            let mut done = None;
            if let Some((from, slots)) = &mut self.save_pick {
                ui.group(|ui| {
                    ui.label(format!("Saves in {}:", from.display()));
                    for (slot, on) in slots.iter_mut() {
                        ui.checkbox(on, slot.label());
                    }
                    ui.horizontal(|ui| {
                        let n = slots.iter().filter(|(_, on)| *on).count();
                        if ui.add_enabled(!busy && n > 0, egui::Button::new(format!("Import {n} selected"))).clicked() {
                            // A backup of what is there first.
                            let backed = saves::backup(&data);
                            let mut errors = Vec::new();
                            for (slot, _) in slots.iter().filter(|(_, on)| *on) {
                                if let Err(e) = saves::import(&data, slot) {
                                    errors.push(format!("{}: {e}", slot.name));
                                }
                            }
                            done = Some(if errors.is_empty() {
                                let before = match backed {
                                    Ok(Some(f)) => format!("Your saves from before it are in {}.", f.display()),
                                    _ => String::new(),
                                };
                                (false, format!("Imported {n}. {before}"))
                            } else {
                                (true, format!("Import failed for: {}", errors.join("; ")))
                            });
                        }
                        if ui.button("Cancel").clicked() {
                            done = Some((false, String::new()));
                        }
                    });
                });
            }
            if let Some(note) = done {
                self.save_pick = None;
                self.save_note = (!note.1.is_empty()).then_some(note);
            }
            if let Some((bad, text)) = &self.save_note {
                if *bad {
                    ui.colored_label(Color32::from_rgb(220, 80, 70), text);
                } else {
                    ui.label(RichText::new(text).small());
                }
            }
        });
    }
}

/// NVIDIA-RT's PC preset: which one this PC was given, the one the settings hold now (or Custom), and a choice.
fn ui_preset(ui: &mut egui::Ui, rt: &mut config::RtSettings, hw: &hardware::Hardware) -> bool {
    let mut changed = false;
    let suggested = pcpresets::pick(hw);
    let now = pcpresets::matching(rt, hw.screen.1);
    ui.horizontal(|ui| {
        ui.label("PC preset:");
        egui::ComboBox::from_id_salt("pc-preset")
            .selected_text(match now {
                Some(p) if p == suggested => format!("{} (picked for this PC)", p.label()),
                Some(p) => p.label().to_owned(),
                None => "Custom".to_owned(),
            })
            .width(360.0)
            .show_ui(ui, |ui| {
                for p in pcpresets::ALL {
                    let text = if p == suggested { format!("{} (picked for this PC)", p.label()) } else { p.label().to_owned() };
                    if ui.selectable_label(now == Some(p), text).on_hover_text(p.about()).clicked() && now != Some(p) {
                        p.apply_for(rt, hw.screen.1);
                        changed = true;
                    }
                }
            });
    });
    let about = match now {
        Some(p) => p.about().to_owned(),
        None => format!("Your own settings. For this PC: {} - {}", suggested.label(), suggested.about()),
    };
    ui.label(RichText::new(about).small().weak());
    changed
}
