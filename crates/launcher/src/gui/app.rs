//! The launcher window: the instance list (Prism Launcher style), its
//! dialogs, started games and their logs, and the instance view.

use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui;
use egui::{Panel, RichText, Sense, Ui, vec2};

use super::model::{InstanceDialog, SettingsDraft, typed_path};
use super::task::{Poll, Task};
use super::view::{InstanceView, ViewAction};
use super::widgets::log_lines;
use crate::home::Home;
use crate::instance::Instance;
use crate::launch::{GameRun, game_command, lock_log};

/// How the window starts.
#[derive(Debug, Clone)]
pub struct GuiOptions {
    /// The launcher's data folder.
    pub home: Home,
    /// An instance to open at once (by name or folder).
    pub open: Option<String>,
    /// Save the window to this PNG once it has settled, then close.
    pub screenshot: Option<PathBuf>,
}

/// A pending `--screenshot`.
struct Shot {
    path: PathBuf,
    frames: u32,
    started: std::time::Instant,
    requested: bool,
}

/// Frames drawn before a screenshot, so layout and fonts have settled.
const SHOT_FRAMES: u32 = 20;
/// A screenshot is taken after this long even if background work is
/// still running.
const SHOT_TIMEOUT: Duration = Duration::from_secs(60);

/// Opens the launcher window and runs it until it is closed.
pub fn run(options: GuiOptions) -> Result<(), String> {
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Skyforge Launcher")
            .with_app_id("skyforge-launcher")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Skyforge Launcher",
        native,
        Box::new(move |_cc| Ok(Box::new(LauncherApp::new(options)))),
    )
    .map_err(|e| e.to_string())
}

/// One instance in the list.
struct Entry {
    name: String,
    info: Result<Summary, String>,
}

/// What the list shows of an instance that opened.
struct Summary {
    instance: Instance,
    profiles: usize,
    installed: usize,
    enabled: usize,
    /// Whether the game's Data folder was there when the list was read.
    data_found: bool,
}

impl Summary {
    fn of(instance: Instance) -> Result<Self, String> {
        let installed = instance.installed_mods().map_err(|e| e.to_string())?;
        let profiles = instance.profiles().map_err(|e| e.to_string())?.len();
        let profile = instance.profile(None).map_err(|e| e.to_string())?;
        let enabled = profile
            .mods(&installed)
            .iter()
            .filter(|m| m.enabled)
            .count();
        Ok(Summary {
            data_found: instance.game_data().is_dir(),
            instance,
            profiles,
            installed: installed.len(),
            enabled,
        })
    }
}

/// A game started from the launcher.
struct Run {
    /// The instance folder it runs on.
    dir: PathBuf,
    instance: String,
    profile: String,
    game: GameRun,
    exit: Option<String>,
}

/// Which field a file dialog fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickFor {
    CreateData,
    SettingsData,
    SettingsExecutable,
    InstallArchive,
    InstallFolder,
}

/// The launcher's state.
pub struct LauncherApp {
    home: Home,
    ctx: Option<egui::Context>,
    entries: Vec<Entry>,
    list_error: Option<String>,
    selected: Option<String>,
    dialog: Option<InstanceDialog>,
    dialog_error: Option<String>,
    view: Option<Box<InstanceView>>,
    runs: Vec<Run>,
    message: Option<(String, bool)>,
    picker: Option<(PickFor, Task<Option<PathBuf>>)>,
    open: Option<String>,
    shot: Option<Shot>,
}

impl LauncherApp {
    /// The launcher on data folder `options.home`.
    pub fn new(options: GuiOptions) -> Self {
        let mut app = LauncherApp {
            home: options.home,
            ctx: None,
            entries: Vec::new(),
            list_error: None,
            selected: None,
            dialog: None,
            dialog_error: None,
            view: None,
            runs: Vec::new(),
            message: None,
            picker: None,
            open: options.open,
            shot: options.screenshot.map(|path| Shot {
                path,
                frames: 0,
                started: std::time::Instant::now(),
                requested: false,
            }),
        };
        app.refresh();
        app
    }

    /// Re-reads the instance list.
    pub fn refresh(&mut self) {
        match self.home.list() {
            Ok(list) => {
                self.list_error = None;
                self.entries = list
                    .into_iter()
                    .map(|l| Entry {
                        info: l.instance.map_err(|e| e.to_string()).and_then(Summary::of),
                        name: l.name,
                    })
                    .collect();
            }
            Err(e) => {
                self.entries.clear();
                self.list_error = Some(e.to_string());
            }
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|s| !self.entries.iter().any(|e| &e.name == s))
        {
            self.selected = None;
        }
        if self.selected.is_none() {
            self.selected = self.entries.first().map(|e| e.name.clone());
        }
    }

    /// Instance names in the list.
    pub fn instance_names(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.name.clone()).collect()
    }

    /// The selected instance's name.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Selects an instance of the list.
    pub fn select(&mut self, name: &str) {
        self.selected = Some(name.to_owned());
    }

    /// The open dialog.
    pub fn dialog(&self) -> Option<&InstanceDialog> {
        self.dialog.as_ref()
    }

    /// The open dialog, to fill in.
    pub fn dialog_mut(&mut self) -> Option<&mut InstanceDialog> {
        self.dialog.as_mut()
    }

    /// Opens a dialog.
    pub fn open_dialog(&mut self, d: InstanceDialog) {
        self.dialog_error = None;
        self.dialog = Some(d);
    }

    /// The instance view, when an instance is open.
    pub fn view(&mut self) -> Option<&mut InstanceView> {
        self.view.as_deref_mut()
    }

    /// The last message shown: text, and whether it is an error.
    pub fn message(&self) -> Option<&(String, bool)> {
        self.message.as_ref()
    }

    /// Opens instance `name` (or folder) in the instance view.
    pub fn open_instance(&mut self, name: &str) {
        let r = self.home.find(name).and_then(InstanceView::open);
        match r {
            Ok(v) => {
                self.selected = Some(v.instance().name().to_owned());
                self.view = Some(Box::new(v));
            }
            Err(e) => self.message = Some((e.to_string(), true)),
        }
    }

    fn waker(&self) -> impl Fn() + Clone + Send + 'static {
        let ctx = self.ctx.clone();
        move || {
            if let Some(c) = &ctx {
                c.request_repaint();
            }
        }
    }

    /// Carries out the open dialog. Errors keep it open and are shown in it.
    pub fn confirm_dialog(&mut self) {
        let Some(d) = self.dialog.clone() else { return };
        if let Some(p) = d.problem(&self.instance_names()) {
            self.dialog_error = Some(p);
            return;
        }
        let done: Result<(String, Option<String>), String> = match &d {
            InstanceDialog::Create { name, data } => {
                let data = typed_path(data).unwrap_or_default();
                let warn = (!data.is_dir()).then(|| format!("{} is not a folder", data.display()));
                self.home
                    .create(name.trim(), data)
                    .map(|i| (format!("Created {}", i.name()), warn))
                    .map_err(|e| e.to_string())
            }
            InstanceDialog::Clone { from, name } => self
                .home
                .clone_instance(from, name.trim())
                .map(|i| (format!("Copied {from} to {}", i.name()), None))
                .map_err(|e| e.to_string()),
            InstanceDialog::Rename { from, name } => {
                if self.running(from) {
                    Err(format!("{from} is running; rename it after the game exits"))
                } else {
                    self.home
                        .rename(from, name.trim())
                        .map(|i| (format!("Renamed {from} to {}", i.name()), None))
                        .map_err(|e| e.to_string())
                }
            }
            InstanceDialog::Delete { name } => {
                if self.running(name) {
                    Err(format!("{name} is running; delete it after the game exits"))
                } else {
                    self.home
                        .delete(name)
                        .map(|()| (format!("Deleted {name}"), None))
                        .map_err(|e| e.to_string())
                }
            }
            InstanceDialog::Settings {
                name,
                draft,
                profiles,
            } => self
                .home
                .instance(name)
                .map_err(|e| e.to_string())
                .and_then(|mut i| {
                    let warnings = draft.apply(i.config_mut(), profiles)?;
                    i.save().map_err(|e| e.to_string())?;
                    Ok((format!("Saved {name}"), warnings.first().cloned()))
                }),
        };
        match done {
            Ok((msg, warn)) => {
                let select = match &d {
                    InstanceDialog::Create { name, .. }
                    | InstanceDialog::Clone { name, .. }
                    | InstanceDialog::Rename { name, .. } => Some(name.trim().to_owned()),
                    InstanceDialog::Settings { name, .. } => Some(name.clone()),
                    InstanceDialog::Delete { .. } => None,
                };
                self.dialog = None;
                self.dialog_error = None;
                self.message = Some(match warn {
                    Some(w) => (format!("{msg}; warning: {w}"), true),
                    None => (msg, false),
                });
                self.selected = select;
                self.refresh();
            }
            Err(e) => self.dialog_error = Some(e),
        }
    }

    fn running(&mut self, name: &str) -> bool {
        self.runs
            .iter_mut()
            .any(|r| r.instance.eq_ignore_ascii_case(name) && r.exit.is_none())
    }

    /// Starts the game on `instance` and `profile`, its output going to
    /// `logs/latest.log`, which the log panel follows.
    pub fn launch(&mut self, instance: &Instance, profile: &str) {
        let cmd = game_command(instance, profile, &[]);
        let log = instance.logs_dir().join("latest.log");
        match GameRun::spawn(cmd, &log) {
            Ok(game) => {
                self.runs.retain(|r| r.dir != instance.dir());
                self.runs.push(Run {
                    dir: instance.dir().to_path_buf(),
                    instance: instance.name().to_owned(),
                    profile: profile.to_owned(),
                    game,
                    exit: None,
                });
                self.message = Some((format!("Started {} ({profile})", instance.name()), false));
            }
            Err(e) => self.message = Some((format!("Could not start the game: {e}"), true)),
        }
    }

    fn poll_runs(&mut self) {
        for r in &mut self.runs {
            if r.exit.is_none()
                && let Some(status) = r.game.poll()
            {
                r.exit = Some(match status.code() {
                    Some(c) => format!("exited with code {c}"),
                    None => format!("ended: {status}"),
                });
            }
        }
    }

    fn pick(&mut self, what: PickFor) {
        if self.picker.is_some() {
            return;
        }
        let task = Task::spawn(self.waker(), move |_| {
            let d = rfd::FileDialog::new();
            match what {
                PickFor::InstallArchive => d.add_filter("Zip archive", &["zip"]).pick_file(),
                PickFor::SettingsExecutable => d.pick_file(),
                PickFor::CreateData | PickFor::SettingsData | PickFor::InstallFolder => {
                    d.pick_folder()
                }
            }
        });
        self.picker = Some((what, task));
    }

    fn poll_picker(&mut self) {
        let Some((what, task)) = &self.picker else {
            return;
        };
        let path = match task.poll() {
            Poll::Pending => return,
            Poll::Done(p) => p,
            Poll::Lost => {
                self.message = Some((
                    "The file dialog could not open; type the path instead".to_owned(),
                    true,
                ));
                None
            }
        };
        let what = *what;
        self.picker = None;
        let Some(path) = path else { return };
        let text = path.display().to_string();
        match (what, &mut self.dialog) {
            (PickFor::CreateData, Some(InstanceDialog::Create { data, .. })) => *data = text,
            (PickFor::SettingsData, Some(InstanceDialog::Settings { draft, .. })) => {
                draft.game_data = text;
            }
            (PickFor::SettingsExecutable, Some(InstanceDialog::Settings { draft, .. })) => {
                draft.executable = text;
            }
            (PickFor::InstallArchive | PickFor::InstallFolder, _) => {
                if let Some(d) = self.view.as_mut().and_then(|v| v.install_draft()) {
                    d.source = text;
                }
            }
            _ => {}
        }
    }

    /// Draws the window and handles what happened. Called once a frame.
    pub fn show(&mut self, ui: &mut Ui) {
        if self.ctx.is_none() {
            self.ctx = Some(ui.ctx().clone());
        }
        if let Some(name) = self.open.take() {
            self.open_instance(&name);
        }
        self.poll_runs();
        self.poll_picker();
        let wake = self.waker();
        let current_dir = match &self.view {
            Some(v) => Some(v.instance().dir().to_path_buf()),
            None => self
                .selected_summary()
                .map(|s| s.instance.dir().to_path_buf()),
        };
        self.log_panel(ui, current_dir.as_deref());
        if let Some(v) = &mut self.view {
            v.tick(&wake);
            let running = self
                .runs
                .iter()
                .any(|r| r.dir == v.instance().dir() && r.exit.is_none());
            match v.ui(ui, running, &wake) {
                Some(ViewAction::Back) => {
                    self.view = None;
                    self.refresh();
                }
                Some(ViewAction::Launch(profile)) => {
                    let inst = v.instance().clone();
                    self.launch(&inst, &profile);
                }
                Some(ViewAction::PickInstall { folder }) => self.pick(if folder {
                    PickFor::InstallFolder
                } else {
                    PickFor::InstallArchive
                }),
                Some(ViewAction::OpenFolder(p)) => self.open_folder(&p),
                None => {}
            }
        } else {
            self.list_ui(ui);
            self.dialog_ui(ui);
        }
        let working = self.picker.is_some() || self.view.as_ref().is_some_and(|v| v.working());
        if working || self.runs.iter().any(|r| r.exit.is_none()) {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        self.screenshot(ui.ctx(), working);
    }

    /// Takes the `--screenshot` once the window has settled: enough frames
    /// drawn and no background work (a running game does not count).
    fn screenshot(&mut self, ctx: &egui::Context, working: bool) {
        let Some(shot) = &mut self.shot else { return };
        shot.frames += 1;
        ctx.request_repaint();
        let ready =
            shot.frames >= SHOT_FRAMES && (!working || shot.started.elapsed() > SHOT_TIMEOUT);
        if shot.requested || !ready {
            return;
        }
        shot.requested = true;
        let path = shot.path.clone();
        let c = ctx.clone();
        ctx.request_screenshot(move |image| {
            match super::shot::save_png(&path, &image) {
                Ok(()) => eprintln!("saved {}", path.display()),
                Err(e) => eprintln!("error: {}: {e}", path.display()),
            }
            c.send_viewport_cmd(egui::ViewportCommand::Close);
        });
    }

    fn selected_summary(&self) -> Option<&Summary> {
        let name = self.selected.as_ref()?;
        self.entries
            .iter()
            .find(|e| &e.name == name)
            .and_then(|e| e.info.as_ref().ok())
    }

    fn open_folder(&mut self, path: &Path) {
        let program = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(e) = std::process::Command::new(program).arg(path).spawn() {
            self.message = Some((format!("{program} {}: {e}", path.display()), true));
        }
    }

    fn log_panel(&mut self, ui: &mut Ui, dir: Option<&Path>) {
        let Some(i) = dir.and_then(|d| self.runs.iter().position(|r| r.dir == d)) else {
            return;
        };
        let mut close = false;
        let mut copy = None;
        let mut kill = false;
        let mut open = None;
        Panel::bottom("run-log")
            .resizable(true)
            .default_size(220.0)
            .min_size(80.0)
            .show(ui, |ui| {
                let r = &self.runs[i];
                ui.horizontal(|ui| {
                    ui.strong(format!("Log: {} ({})", r.instance, r.profile));
                    match &r.exit {
                        None => {
                            ui.spinner();
                            ui.label(format!("running, process {}", r.game.id()));
                        }
                        Some(e) => {
                            ui.label(RichText::new(e).weak());
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if r.exit.is_some() {
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        } else if ui.button("Stop").clicked() {
                            kill = true;
                        }
                        if ui
                            .button("Copy")
                            .on_hover_text("Copy the whole log")
                            .clicked()
                        {
                            copy = Some(lock_log(r.game.log()).text());
                        }
                        if ui.button("Log folder").clicked() {
                            open = Some(r.dir.join("logs"));
                        }
                    });
                });
                ui.separator();
                let log = lock_log(r.game.log());
                if log.dropped() > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{} earlier lines not kept (see the log file)",
                            log.dropped()
                        ))
                        .weak(),
                    );
                }
                log_lines(ui, &log);
            });
        if let Some(text) = copy {
            ui.ctx().copy_text(text);
            self.message = Some(("Log copied".to_owned(), false));
        }
        if kill && let Err(e) = self.runs[i].game.kill() {
            self.message = Some((e.to_string(), true));
        }
        if let Some(p) = open {
            self.open_folder(&p);
        }
        if close {
            self.runs.remove(i);
        }
    }

    fn list_ui(&mut self, ui: &mut Ui) {
        Panel::top("list-top").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Skyforge Launcher");
                ui.separator();
                if ui.button("New instance…").clicked() {
                    self.open_dialog(InstanceDialog::Create {
                        name: String::new(),
                        data: String::new(),
                    });
                }
                if ui.button("Refresh").clicked() {
                    self.refresh();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(self.home.root().display().to_string()).weak())
                        .on_hover_text("The launcher's data folder");
                });
            });
            ui.add_space(4.0);
        });
        Panel::bottom("list-status").show(ui, |ui| {
            let (text, err) = self
                .message
                .clone()
                .unwrap_or_else(|| (format!("{} instances", self.entries.len()), false));
            let color = if err {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().text_color()
            };
            ui.label(RichText::new(text).color(color));
        });
        Panel::right("actions")
            .resizable(false)
            .default_size(220.0)
            .show(ui, |ui| self.actions(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(e) = &self.list_error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            if self.entries.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.heading("No instances yet");
                    ui.label("An instance is one setup over the game's Data folder: its own mods, profiles, saves and settings.");
                    ui.add_space(8.0);
                    if ui.button("Create one…").clicked() {
                        self.open_dialog(InstanceDialog::Create {
                            name: String::new(),
                            data: String::new(),
                        });
                    }
                });
                return;
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                    let mut open = None;
                    for i in 0..self.entries.len() {
                        if let Some(o) = self.card(ui, i) {
                            open = Some(o);
                        }
                    }
                    if let Some(name) = open {
                        self.open_instance(&name);
                    }
                });
            });
        });
    }

    /// One instance tile; returns its name when double-clicked.
    fn card(&mut self, ui: &mut Ui, i: usize) -> Option<String> {
        let size = vec2(250.0, 104.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let e = &self.entries[i];
        let selected = self.selected.as_deref() == Some(&e.name);
        let running = self
            .runs
            .iter()
            .any(|r| r.instance == e.name && r.exit.is_none());
        let v = ui.visuals().clone();
        let (fill, stroke) = if selected {
            (v.selection.bg_fill.gamma_multiply(0.5), v.selection.stroke)
        } else if resp.hovered() {
            (v.widgets.hovered.weak_bg_fill, v.widgets.hovered.bg_stroke)
        } else {
            (v.faint_bg_color, v.widgets.noninteractive.bg_stroke)
        };
        ui.painter()
            .rect(rect, 6.0, fill, stroke, egui::StrokeKind::Inside);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink(10.0))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.horizontal(|ui| {
            ui.label(RichText::new(&e.name).strong().size(17.0));
            if running {
                ui.label(RichText::new("running").color(v.warn_fg_color));
            }
        });
        match &e.info {
            Ok(s) => {
                child.label(format!(
                    "{} of {} mods enabled · {} profile{}",
                    s.enabled,
                    s.installed,
                    s.profiles,
                    if s.profiles == 1 { "" } else { "s" }
                ));
                let data = s.instance.game_data();
                let color = if s.data_found {
                    v.weak_text_color()
                } else {
                    v.error_fg_color
                };
                child.add(
                    egui::Label::new(
                        RichText::new(data.display().to_string())
                            .color(color)
                            .small(),
                    )
                    .truncate(),
                );
            }
            Err(err) => {
                child.add(
                    egui::Label::new(RichText::new(err).color(v.error_fg_color).small()).wrap(),
                );
            }
        }
        let name = e.name.clone();
        let ok = e.info.is_ok();
        if resp.clicked() {
            self.selected = Some(name.clone());
        }
        (resp.double_clicked() && ok).then_some(name)
    }

    fn actions(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        let Some(name) = self.selected.clone() else {
            ui.label("Select an instance.");
            return;
        };
        let summary = self.selected_summary().map(|s| s.instance.clone());
        ui.heading(&name);
        ui.add_space(6.0);
        let wide = vec2(ui.available_width(), 30.0);
        let running = self.running(&name);
        let ok = summary.is_some();
        let launch = ui.add_enabled(
            ok && !running,
            egui::Button::new(RichText::new("Launch").strong().size(16.0)).min_size(wide),
        );
        if launch.clicked()
            && let Some(i) = &summary
        {
            let profile = i.config().default_profile.clone();
            self.launch(i, &profile);
        }
        let wide = vec2(ui.available_width(), 24.0);
        if ui
            .add_enabled(ok, egui::Button::new("Mods and plugins").min_size(wide))
            .clicked()
        {
            self.open_instance(&name);
        }
        ui.add_space(6.0);
        if ui
            .add_enabled(ok, egui::Button::new("Settings…").min_size(wide))
            .clicked()
            && let Some(i) = &summary
        {
            let profiles = i.profiles().unwrap_or_default();
            self.open_dialog(InstanceDialog::Settings {
                name: name.clone(),
                draft: SettingsDraft::of(i.config()),
                profiles,
            });
        }
        if ui
            .add_enabled(ok, egui::Button::new("Clone…").min_size(wide))
            .clicked()
        {
            self.open_dialog(InstanceDialog::Clone {
                from: name.clone(),
                name: format!("{name} copy"),
            });
        }
        if ui
            .add_enabled(!running, egui::Button::new("Rename…").min_size(wide))
            .clicked()
        {
            self.open_dialog(InstanceDialog::Rename {
                from: name.clone(),
                name: name.clone(),
            });
        }
        if ui
            .add_enabled(!running, egui::Button::new("Delete…").min_size(wide))
            .clicked()
        {
            self.open_dialog(InstanceDialog::Delete { name: name.clone() });
        }
        ui.add_space(6.0);
        if ui
            .add(egui::Button::new("Open folder").min_size(wide))
            .clicked()
        {
            let dir = self.home.instances_dir().join(&name);
            self.open_folder(&dir);
        }
    }

    fn dialog_ui(&mut self, ui: &mut Ui) {
        let Some(mut d) = self.dialog.take() else {
            return;
        };
        let names = self.instance_names();
        let picking = self.picker.is_some();
        let mut confirm = false;
        let mut cancel = false;
        let mut pick = None;
        let ctx = ui.ctx().clone();
        let resp = egui::Modal::new(egui::Id::unique("instance-dialog")).show(&ctx, |ui| {
            ui.set_width(540.0);
            let ok = match &mut d {
                InstanceDialog::Create { name, data } => {
                    ui.heading("New instance");
                    ui.add_space(6.0);
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(name).desired_width(300.0));
                    ui.label("The game's Data folder (only read)");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(data).desired_width(400.0));
                        if ui.add_enabled(!picking, egui::Button::new("Browse…")).clicked() {
                            pick = Some(PickFor::CreateData);
                        }
                    });
                    "Create"
                }
                InstanceDialog::Clone { from, name } => {
                    ui.heading(format!("Copy {from}"));
                    ui.label("Settings, profiles, mods, Overwrite and saves are copied. An outside mods folder is shared.");
                    ui.label("Name of the copy");
                    ui.add(egui::TextEdit::singleline(name).desired_width(300.0));
                    "Copy"
                }
                InstanceDialog::Rename { from, name } => {
                    ui.heading(format!("Rename {from}"));
                    ui.add(egui::TextEdit::singleline(name).desired_width(300.0));
                    "Rename"
                }
                InstanceDialog::Delete { name } => {
                    ui.heading(format!("Delete {name}?"));
                    ui.label("This deletes the instance folder: its mods, profiles, saves and settings. The game's Data folder and an outside mods folder are not touched.");
                    "Delete"
                }
                InstanceDialog::Settings { name, draft, profiles } => {
                    ui.heading(format!("{name}: settings"));
                    ui.add_space(6.0);
                    egui::Grid::new("settings").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                        ui.label("Data folder");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut draft.game_data).desired_width(330.0));
                            if ui.add_enabled(!picking, egui::Button::new("Browse…")).clicked() {
                                pick = Some(PickFor::SettingsData);
                            }
                        });
                        ui.end_row();
                        let label = ui.label("Default profile");
                        egui::ComboBox::from_id_salt("default-profile")
                            .selected_text(draft.default_profile.clone())
                            .show_ui(ui, |ui| {
                                for p in profiles.iter() {
                                    ui.selectable_value(&mut draft.default_profile, p.clone(), p);
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        ui.end_row();
                        ui.label("Program");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.executable)
                                    .hint_text("skyforge-viewer (default)")
                                    .desired_width(330.0),
                            );
                            if ui.add_enabled(!picking, egui::Button::new("Browse…")).clicked() {
                                pick = Some(PickFor::SettingsExecutable);
                            }
                        });
                        ui.end_row();
                        ui.label("Arguments\n(one per line)");
                        ui.add(
                            egui::TextEdit::multiline(&mut draft.args)
                                .hint_text("--worldspace\nTamriel\n--no-lod")
                                .code_editor()
                                .desired_rows(4)
                                .desired_width(400.0),
                        );
                        ui.end_row();
                        ui.label("Environment\n(KEY=VALUE)");
                        ui.add(
                            egui::TextEdit::multiline(&mut draft.env)
                                .hint_text("RUST_LOG=info")
                                .code_editor()
                                .desired_rows(3)
                                .desired_width(400.0),
                        );
                        ui.end_row();
                    });
                    "Save"
                }
            };
            ui.add_space(8.0);
            let problem = d.problem(&names);
            let shown = self.dialog_error.clone().or_else(|| problem.clone());
            if let Some(p) = &shown {
                ui.label(RichText::new(p).color(ui.visuals().warn_fg_color));
            }
            ui.horizontal(|ui| {
                let danger = matches!(d, InstanceDialog::Delete { .. });
                let text = if danger {
                    RichText::new(ok).color(ui.visuals().error_fg_color)
                } else {
                    RichText::new(ok)
                };
                if ui.add_enabled(problem.is_none(), egui::Button::new(text)).clicked() {
                    confirm = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if resp.should_close() && !confirm {
            cancel = true;
        }
        if cancel {
            self.dialog_error = None;
            return;
        }
        let before = self.dialog.replace(d);
        debug_assert!(before.is_none());
        if let Some(p) = pick {
            self.pick(p);
        }
        if confirm {
            self.confirm_dialog();
        }
    }
}

impl eframe::App for LauncherApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
