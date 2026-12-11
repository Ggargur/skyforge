//! Inside an instance (Mod Organizer 2 style): mods on the left with
//! priority by drag-and-drop, plugins or a mod's conflicts on the right,
//! profiles, installs and the Overwrite folder.

use std::path::PathBuf;

use eframe::egui;
use egui::{Color32, Panel, RichText, Ui};

use super::model::{InstallDraft, check_new_name, matches_filter, moved_index, plugin_anchor};
use super::task::{Poll, Progress, Task};
use super::widgets::{ROW_H, cell, columns, header, row};
use crate::Result;
use crate::config::ModEntry;
use crate::conflicts::{Conflicts, FileConflict, conflicts};
use crate::fsutil::count_files;
use crate::install::{
    InstallOptions, InstallStep, add_to_profiles, install_with_progress, uninstall,
};
use crate::instance::{Instance, Profile};
use crate::resolve::{Origin, PluginReport, plugin_report};
use sky_loadorder::{IMPLICIT_PLUGINS, Issue};

/// What the instance view asks the window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewAction {
    /// Go back to the instance list.
    Back,
    /// Start the game on this profile.
    Launch(String),
    /// Open a file dialog for the install source.
    PickInstall { folder: bool },
    /// Open a folder in the file manager.
    OpenFolder(PathBuf),
}

/// The right pane's tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// The plugin list.
    Plugins,
    /// The selected mod's conflicts.
    Conflicts,
}

/// A mod row being dragged.
struct ModDrag(usize);
/// A plugin row being dragged.
struct PluginDrag(usize);

/// Background work that changes the instance (install, uninstall).
struct Busy {
    label: String,
    task: Task<Result<String>>,
}

/// A result computed for one state of the profile.
struct Computed<T> {
    generation: u64,
    value: Option<T>,
    task: Option<(u64, Task<Result<T>>)>,
}

impl<T> Default for Computed<T> {
    fn default() -> Self {
        Computed {
            generation: u64::MAX,
            value: None,
            task: None,
        }
    }
}

impl<T: Send + 'static> Computed<T> {
    /// Takes a finished result, and starts the work again when the profile
    /// changed since (one run at a time: a burst of changes costs one
    /// more run, not one per change). Errors go to `error`.
    fn tick(
        &mut self,
        generation: u64,
        error: &mut Option<String>,
        start: impl FnOnce() -> Task<Result<T>>,
    ) {
        if let Some((g, t)) = &self.task {
            match t.poll() {
                Poll::Pending => return,
                Poll::Done(Ok(v)) => {
                    self.generation = *g;
                    self.value = Some(v);
                }
                Poll::Done(Err(e)) => {
                    self.generation = *g;
                    *error = Some(e.to_string());
                }
                Poll::Lost => {
                    self.generation = *g;
                    *error = Some("background work failed".to_owned());
                }
            }
            self.task = None;
        }
        if self.generation != generation {
            self.task = Some((generation, start()));
        }
    }

    fn running(&self) -> Option<&Task<Result<T>>> {
        self.task.as_ref().map(|(_, t)| t)
    }

    fn current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

/// One instance opened in the window.
pub struct InstanceView {
    instance: Instance,
    profile: Profile,
    profiles: Vec<String>,
    installed: Vec<String>,
    overwrite_files: usize,
    generation: u64,
    filter: String,
    selected: Option<Origin>,
    tab: Tab,
    plugins: Computed<PluginReport>,
    conflicts: Computed<Conflicts>,
    conflict_filter: String,
    conflict_shown: Option<ShownConflicts>,
    install: Option<InstallDraft>,
    new_profile: Option<(String, bool)>,
    remove: Option<String>,
    busy: Option<Busy>,
    /// The last message: text, and whether it is an error.
    pub message: Option<(String, bool)>,
}

impl InstanceView {
    /// Opens `instance` on its default profile.
    pub fn open(instance: Instance) -> Result<Self> {
        let profile = instance.profile(None)?;
        let mut v = InstanceView {
            instance,
            profile,
            profiles: Vec::new(),
            installed: Vec::new(),
            overwrite_files: 0,
            generation: 0,
            filter: String::new(),
            selected: None,
            tab: Tab::Plugins,
            plugins: Computed::default(),
            conflicts: Computed::default(),
            conflict_filter: String::new(),
            conflict_shown: None,
            install: None,
            new_profile: None,
            remove: None,
            busy: None,
            message: None,
        };
        v.reload()?;
        Ok(v)
    }

    /// The instance shown.
    pub fn instance(&self) -> &Instance {
        &self.instance
    }

    /// The profile shown.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// The mod list, lowest priority first.
    pub fn mods(&self) -> &[ModEntry] {
        &self.profile.config().mods
    }

    /// The plugin view, once computed.
    pub fn plugin_report(&self) -> Option<&PluginReport> {
        self.plugins.value.as_ref()
    }

    /// The conflicts, once computed.
    pub fn conflicts(&self) -> Option<&Conflicts> {
        self.conflicts.value.as_ref()
    }

    /// Whether the plugins and conflicts shown match the profile.
    pub fn settled(&self) -> bool {
        self.busy.is_none()
            && self.plugins.current(self.generation)
            && self.conflicts.current(self.generation)
    }

    /// The install draft, when the install dialog is open.
    pub fn install_draft(&mut self) -> Option<&mut InstallDraft> {
        self.install.as_mut()
    }

    /// Opens the install dialog.
    pub fn begin_install(&mut self) {
        self.install.get_or_insert_with(InstallDraft::new);
    }

    /// Selects whose conflicts to show.
    pub fn select(&mut self, origin: Option<Origin>) {
        self.selected = origin;
    }

    /// Shows a tab of the right pane.
    pub fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
    }

    /// Re-reads the mods folder and the profile's state on disk.
    pub fn reload(&mut self) -> Result<()> {
        self.installed = self.instance.installed_mods()?;
        self.profiles = self.instance.profiles()?;
        let before = self.profile.config().mods.clone();
        self.profile.sync_mods(&self.installed);
        if self.profile.config().mods != before {
            self.profile.save()?;
        }
        self.overwrite_files = count_files(&self.instance.overwrite_dir());
        self.generation += 1;
        Ok(())
    }

    /// Switches to profile `name`.
    pub fn switch_profile(&mut self, name: &str) -> Result<()> {
        self.profile = self.instance.profile(Some(name))?;
        self.reload()
    }

    /// Changes the profile with `change` and saves it.
    pub fn edit(&mut self, change: impl FnOnce(&mut Profile) -> Result<()>) {
        let r = change(&mut self.profile).and_then(|()| self.profile.save());
        if let Err(e) = r {
            self.message = Some((e.to_string(), true));
        }
        self.generation += 1;
    }

    /// Moves the mod at `from` into gap `slot` of the mod list.
    pub fn drop_mod(&mut self, from: usize, slot: usize) {
        let Some(name) = self.mods().get(from).map(|m| m.name.clone()) else {
            return;
        };
        let to = moved_index(from, slot);
        self.edit(|p| p.move_mod(&name, to));
    }

    /// Moves the plugin row at `from` into gap `slot` of the plugin view.
    pub fn drop_plugin(&mut self, from: usize, slot: usize) {
        let Some(report) = self.plugins.value.as_mut() else {
            return;
        };
        let names: Vec<String> = report.rows.iter().map(|r| r.name.clone()).collect();
        let Some(name) = names.get(from).cloned() else {
            return;
        };
        if is_implicit(&name) {
            return;
        }
        let listed: Vec<String> = self
            .profile
            .config()
            .plugins
            .iter()
            .map(|p| p.name.to_lowercase())
            .collect();
        let anchor = plugin_anchor(&names, |n| listed.contains(&n.to_lowercase()), from, slot)
            .map(str::to_owned);
        // Shown at once; the next plugin view (masters first) settles it.
        let r = report.rows.remove(from);
        report.rows.insert(moved_index(from, slot), r);
        self.edit(|p| {
            p.place_plugin(&name, anchor.as_deref());
            Ok(())
        });
    }

    /// Enables or disables plugin `name`.
    pub fn set_plugin(&mut self, name: &str, enabled: bool) {
        if let Some(r) = self
            .plugins
            .value
            .as_mut()
            .and_then(|rep| rep.rows.iter_mut().find(|r| r.name == name))
        {
            r.enabled = enabled;
        }
        self.edit(|p| {
            p.set_plugin_enabled(name, enabled);
            Ok(())
        });
    }

    /// Creates profile `name`, empty or as a copy of the current one, and
    /// switches to it.
    pub fn create_profile(&mut self, name: &str, copy: bool) -> Result<()> {
        let from = copy.then(|| self.profile.name().to_owned());
        let p = self.instance.create_profile(name, from.as_deref())?;
        let n = p.name().to_owned();
        self.switch_profile(&n)
    }

    /// Starts installing the open install draft in the background.
    pub fn start_install(&mut self, wake: impl Fn() + Send + 'static) {
        let Some(d) = self.install.take() else { return };
        let inst = self.instance.clone();
        let enable_in = d.enable.then(|| self.profile.name().to_owned());
        let source = PathBuf::from(d.source.trim());
        let opts = InstallOptions {
            name: Some(d.mod_name()),
            replace: d.replace,
            ignore_fomod: d.ignore_fomod,
        };
        let label = format!("Installing {}", d.mod_name());
        let task = Task::spawn(wake, move |p: &Progress| {
            let done = install_with_progress(&inst, &source, &opts, &mut |ip| {
                p.set(ip.done, ip.total);
                p.note(match ip.step {
                    InstallStep::Extracting => "extracting",
                    InstallStep::Copying => "copying",
                });
            })?;
            add_to_profiles(&inst, &done, enable_in.as_deref())?;
            let plugins = if done.plugins.is_empty() {
                String::new()
            } else {
                format!(", plugins: {}", done.plugins.join(", "))
            };
            Ok(format!(
                "Installed {}: {} files{plugins}",
                done.name, done.files
            ))
        });
        self.busy = Some(Busy { label, task });
    }

    /// Starts uninstalling mod `name` in the background.
    pub fn start_remove(&mut self, name: String, wake: impl Fn() + Send + 'static) {
        let inst = self.instance.clone();
        let label = format!("Removing {name}");
        let task = Task::spawn(wake, move |p: &Progress| {
            p.note("deleting files");
            uninstall(&inst, &name)?;
            Ok(format!("Removed {name}"))
        });
        self.busy = Some(Busy { label, task });
    }

    /// Polls background work and starts what is out of date. Call once a
    /// frame.
    pub fn tick(&mut self, wake: &(impl Fn() + Clone + Send + 'static)) {
        if let Some(b) = &self.busy {
            let finished = match b.task.poll() {
                Poll::Pending => None,
                Poll::Done(Ok(m)) => Some((m, false)),
                Poll::Done(Err(e)) => Some((e.to_string(), true)),
                Poll::Lost => Some((format!("{} failed", b.label), true)),
            };
            if let Some(m) = finished {
                self.busy = None;
                // The work saved the profiles; take them from disk.
                let name = self.profile.name().to_owned();
                if let Err(e) = self.switch_profile(&name) {
                    self.message = Some((e.to_string(), true));
                } else {
                    self.message = Some(m);
                }
            }
        }
        if self.busy.is_some() {
            return;
        }
        let mut error = None;
        let g = self.generation;
        let (inst, prof) = (self.instance.clone(), self.profile.clone());
        let w = wake.clone();
        self.plugins.tick(g, &mut error, move || {
            Task::spawn(w, move |p| {
                p.note("reading plugins");
                let r = inst.resolve_profile(&prof)?;
                plugin_report(&r, &prof)
            })
        });
        let (inst, prof) = (self.instance.clone(), self.profile.clone());
        let w = wake.clone();
        self.conflicts.tick(g, &mut error, move || {
            Task::spawn(w, move |p| {
                let r = inst.resolve_profile(&prof)?;
                p.note(format!(
                    "scanning {} folders and their archives",
                    r.roots.len()
                ));
                conflicts(&r)
            })
        });
        if let Some(e) = error {
            self.message = Some((e, true));
        }
    }

    /// Whether background work is running (the window repaints for it).
    pub fn working(&self) -> bool {
        self.busy.is_some() || self.plugins.task.is_some() || self.conflicts.task.is_some()
    }

    /// Draws the view. `running` says whether a game started from this
    /// instance is still running.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        running: bool,
        wake: &(impl Fn() + Clone + Send + 'static),
    ) -> Option<ViewAction> {
        let mut action = None;
        Panel::top("instance-top").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("« Instances").clicked() {
                    action = Some(ViewAction::Back);
                }
                ui.separator();
                ui.heading(self.instance.name());
                ui.separator();
                let label = ui.label("Profile");
                let mut chosen = None;
                egui::ComboBox::from_id_salt("profile")
                    .selected_text(self.profile.name())
                    .show_ui(ui, |ui| {
                        for p in &self.profiles {
                            if ui.selectable_label(p == self.profile.name(), p).clicked() {
                                chosen = Some(p.clone());
                            }
                        }
                    })
                    .response
                    .labelled_by(label.id);
                if let Some(p) = chosen
                    && p != self.profile.name()
                    && let Err(e) = self.switch_profile(&p)
                {
                    self.message = Some((e.to_string(), true));
                }
                if ui.button("New profile…").clicked() {
                    self.new_profile = Some((String::new(), true));
                }
                ui.separator();
                if ui
                    .add_enabled(
                        self.busy.is_none() && !running,
                        egui::Button::new("Install mod…"),
                    )
                    .on_disabled_hover_text(GAME_RUNNING)
                    .clicked()
                {
                    self.begin_install();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let launch = ui.add_enabled(
                        !running,
                        egui::Button::new(RichText::new("Launch").strong())
                            .min_size(egui::vec2(96.0, 0.0)),
                    );
                    if launch.clicked() {
                        action = Some(ViewAction::Launch(self.profile.name().to_owned()));
                    }
                    if running {
                        ui.label(RichText::new("running").color(ui.visuals().warn_fg_color));
                    }
                    if ui.button("Open folder").clicked() {
                        action = Some(ViewAction::OpenFolder(self.instance.dir().to_path_buf()));
                    }
                });
            });
            ui.add_space(4.0);
        });
        Panel::bottom("instance-status").show(ui, |ui| {
            ui.horizontal(|ui| self.status_line(ui));
        });
        Panel::left("mods")
            .resizable(true)
            .default_size(ui.available_width() * 0.5)
            .min_size(320.0)
            .show(ui, |ui| {
                ui.add_enabled_ui(self.busy.is_none(), |ui| {
                    if let Some(a) = self.mods_pane(ui, running) {
                        action = Some(a);
                    }
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Plugins, "Plugins");
                ui.selectable_value(&mut self.tab, Tab::Conflicts, "Conflicts");
            });
            ui.separator();
            match self.tab {
                Tab::Plugins => {
                    ui.add_enabled_ui(self.busy.is_none(), |ui| self.plugins_pane(ui))
                        .inner
                }
                Tab::Conflicts => self.conflicts_pane(ui),
            }
        });
        self.dialogs(ui, running, wake, &mut action);
        action
    }

    fn status_line(&self, ui: &mut Ui) {
        if let Some(b) = &self.busy {
            ui.spinner();
            let p = b.task.progress();
            let mut text = b.label.clone();
            let note = p.text();
            if !note.is_empty() {
                text = format!("{text}: {note}");
            }
            if let (Some(f), Some((d, t))) = (p.fraction(), p.counts()) {
                ui.add(
                    egui::ProgressBar::new(f)
                        .desired_width(240.0)
                        .text(format!("{d} / {t}")),
                );
            }
            ui.label(text);
            return;
        }
        let updating = match (self.conflicts.running(), self.plugins.running()) {
            (Some(t), _) => Some((t.progress().text(), t.elapsed())),
            (None, Some(t)) => Some((t.progress().text(), t.elapsed())),
            (None, None) => None,
        };
        if let Some((note, elapsed)) = updating {
            ui.spinner();
            ui.label(format!("Updating: {note} ({:.1} s)", elapsed.as_secs_f32()));
            return;
        }
        if let Some((m, err)) = &self.message {
            let color = if *err {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().text_color()
            };
            ui.label(RichText::new(m).color(color));
        } else {
            ui.label(RichText::new(self.instance.dir().display().to_string()).weak());
        }
    }

    fn mods_pane(&mut self, ui: &mut Ui, running: bool) -> Option<ViewAction> {
        let mut action = None;
        let enabled = self.mods().iter().filter(|m| m.enabled).count();
        ui.horizontal(|ui| {
            ui.strong("Mods");
            ui.label(RichText::new(format!("{enabled} of {} enabled", self.mods().len())).weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Filter")
                        .desired_width(160.0),
                );
            });
        });
        let widths = [28.0, 26.0, 0.0, 90.0, 52.0];
        header(ui, &widths, &["", "", "Mod", "Conflicts", "Priority"]);
        let filtering = !self.filter.trim().is_empty();
        let shown: Vec<usize> = (0..self.mods().len())
            .filter(|&i| matches_filter(&self.mods()[i].name, &self.filter))
            .collect();
        let mut toggled = None;
        let mut dropped = None;
        let mut menu = None;
        let current = self.conflicts.current(self.generation);
        egui::ScrollArea::vertical()
            .id_salt("mod-list")
            .auto_shrink([false, false])
            .max_height(ui.available_height() - ROW_H - 4.0)
            .show_rows(ui, ROW_H, shown.len(), |ui, range| {
                for &i in &shown[range] {
                    let m = &self.profile.config().mods[i];
                    let origin = Origin::Mod(m.name.clone());
                    let selected = self.selected.as_ref() == Some(&origin);
                    // Reordering a filtered list would be ambiguous.
                    let payload = (!filtering).then_some(ModDrag(i));
                    let r = row(ui, &m.name, i, selected, None, payload, |p: &ModDrag| p.0);
                    let c = columns(r.rect, &widths);
                    grip(ui, c[0]);
                    let mut on = m.enabled;
                    if check(ui, c[1], &mut on, true, &m.name).changed() {
                        toggled = Some((m.name.clone(), on));
                    }
                    let text_color = if m.enabled {
                        ui.visuals().text_color()
                    } else {
                        ui.visuals().weak_text_color()
                    };
                    cell(ui, c[2], &m.name, text_color, false);
                    if let Some(oc) = self.conflicts.value.as_ref().and_then(|cs| cs.of(&origin)) {
                        let (text, color) =
                            conflict_badge(ui, oc.wins.len(), oc.loses.len(), oc.is_redundant());
                        let color = if current {
                            color
                        } else {
                            ui.visuals().weak_text_color()
                        };
                        cell(ui, c[3], &text, color, false);
                    }
                    cell(
                        ui,
                        c[4],
                        &i.to_string(),
                        ui.visuals().weak_text_color(),
                        true,
                    );
                    if r.response.clicked() {
                        self.selected = Some(origin);
                    }
                    if r.response.double_clicked() {
                        self.tab = Tab::Conflicts;
                    }
                    let name = m.name.clone();
                    r.response.context_menu(|ui| {
                        let label = if on { "Disable" } else { "Enable" };
                        if ui.button(label).clicked() {
                            menu = Some(ModMenu::Toggle(name.clone(), !on));
                            ui.close();
                        }
                        if ui.button("Move to top priority").clicked() {
                            menu = Some(ModMenu::Move(name.clone(), usize::MAX));
                            ui.close();
                        }
                        if ui.button("Move to lowest priority").clicked() {
                            menu = Some(ModMenu::Move(name.clone(), 0));
                            ui.close();
                        }
                        if ui.button("Show conflicts").clicked() {
                            menu = Some(ModMenu::Conflicts(name.clone()));
                            ui.close();
                        }
                        if ui.button("Open folder").clicked() {
                            menu = Some(ModMenu::Open(name.clone()));
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(!running, egui::Button::new("Remove…"))
                            .on_disabled_hover_text(GAME_RUNNING)
                            .clicked()
                        {
                            menu = Some(ModMenu::Remove(name.clone()));
                            ui.close();
                        }
                    });
                    if let Some(d) = r.dropped {
                        dropped = Some(d);
                    }
                }
            });
        // Overwrite: above every mod, always last.
        let selected = self.selected == Some(Origin::Overwrite);
        let r = row::<ModDrag>(
            ui,
            "Overwrite",
            self.mods().len(),
            selected,
            None,
            None,
            |p| p.0,
        );
        let c = columns(r.rect, &widths);
        cell(
            ui,
            c[2],
            "Overwrite",
            ui.visuals().strong_text_color(),
            false,
        );
        cell(
            ui,
            c[3],
            &match self.overwrite_files {
                1 => "1 file".to_owned(),
                n => format!("{n} files"),
            },
            ui.visuals().weak_text_color(),
            false,
        );
        if r.response.clicked() {
            self.selected = Some(Origin::Overwrite);
        }
        let overwrite = self.instance.overwrite_dir();
        r.response.context_menu(|ui| {
            if ui.button("Open folder").clicked() {
                action = Some(ViewAction::OpenFolder(overwrite.clone()));
                ui.close();
            }
            if ui.button("Show conflicts").clicked() {
                menu = Some(ModMenu::OverwriteConflicts);
                ui.close();
            }
        });
        if let Some((name, on)) = toggled {
            self.edit(|p| p.set_mod_enabled(&name, on));
        }
        if let Some((from, slot)) = dropped {
            self.drop_mod(from, slot);
        }
        match menu {
            Some(ModMenu::Toggle(n, on)) => self.edit(|p| p.set_mod_enabled(&n, on)),
            Some(ModMenu::Move(n, to)) => self.edit(|p| p.move_mod(&n, to)),
            Some(ModMenu::Conflicts(n)) => {
                self.selected = Some(Origin::Mod(n));
                self.tab = Tab::Conflicts;
            }
            Some(ModMenu::OverwriteConflicts) => {
                self.selected = Some(Origin::Overwrite);
                self.tab = Tab::Conflicts;
            }
            Some(ModMenu::Open(n)) => {
                action = Some(ViewAction::OpenFolder(self.instance.mods_dir().join(n)));
            }
            Some(ModMenu::Remove(n)) => self.remove = Some(n),
            None => {}
        }
        action
    }

    fn plugins_pane(&mut self, ui: &mut Ui) {
        let Some(report) = &self.plugins.value else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading plugins…");
            });
            return;
        };
        let loaded = report.rows.iter().filter(|r| r.index.is_some()).count();
        let problems = report.issues.len();
        ui.horizontal(|ui| {
            ui.strong("Plugins");
            ui.label(RichText::new(format!("{loaded} loaded of {}", report.rows.len())).weak());
            if problems > 0 {
                ui.label(
                    RichText::new(format!("{problems} master problem(s)"))
                        .color(ui.visuals().warn_fg_color),
                );
            }
        });
        let widths = [28.0, 26.0, 0.0, 48.0, 150.0, 60.0];
        header(ui, &widths, &["", "", "Plugin", "Type", "Mod", "Index"]);
        let indices = load_indices(report);
        let warn_tint = ui.visuals().warn_fg_color.gamma_multiply(0.15);
        let mut toggled = None;
        let mut dropped = None;
        egui::ScrollArea::vertical()
            .id_salt("plugin-list")
            .auto_shrink([false, false])
            .show_rows(ui, ROW_H, report.rows.len(), |ui, range| {
                for i in range {
                    let p = &report.rows[i];
                    let fixed = is_implicit(&p.name);
                    let issues: Vec<String> = report
                        .issues
                        .iter()
                        .filter_map(|is| issue_text(is, &p.name))
                        .chain(p.error.iter().cloned())
                        .collect();
                    let tint = (!issues.is_empty() && p.enabled).then_some(warn_tint);
                    let payload = (!fixed).then_some(PluginDrag(i));
                    let r = row(ui, &p.name, i, false, tint, payload, |d: &PluginDrag| d.0);
                    let c = columns(r.rect, &widths);
                    if !fixed {
                        grip(ui, c[0]);
                    }
                    let mut on = p.enabled || fixed;
                    if check(ui, c[1], &mut on, !fixed, &p.name).changed() && !fixed {
                        toggled = Some((p.name.clone(), on));
                    }
                    let color = if !issues.is_empty() {
                        ui.visuals().warn_fg_color
                    } else if p.index.is_some() {
                        ui.visuals().text_color()
                    } else {
                        ui.visuals().weak_text_color()
                    };
                    cell(ui, c[2], &p.name, color, false);
                    let kind = p
                        .info
                        .as_ref()
                        .map_or("", |i| match (i.is_master, i.is_light) {
                            (_, true) => "ESL",
                            (true, false) => "ESM",
                            (false, false) => "ESP",
                        });
                    cell(ui, c[3], kind, ui.visuals().weak_text_color(), false);
                    let from = p.origin.as_ref().map(Origin::to_string).unwrap_or_default();
                    cell(ui, c[4], &from, ui.visuals().weak_text_color(), false);
                    cell(ui, c[5], &indices[i], ui.visuals().weak_text_color(), true);
                    if !issues.is_empty() {
                        r.response.on_hover_text(issues.join("\n"));
                    }
                    if let Some(d) = r.dropped {
                        dropped = Some(d);
                    }
                }
            });
        if let Some((name, on)) = toggled {
            self.set_plugin(&name, on);
        }
        if let Some((from, slot)) = dropped {
            self.drop_plugin(from, slot);
        }
    }

    fn conflicts_pane(&mut self, ui: &mut Ui) {
        let Some(all) = &self.conflicts.value else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Scanning files…");
            });
            return;
        };
        let mut chosen = None;
        ui.horizontal(|ui| {
            let label = ui.label("Conflicts of");
            let text = self
                .selected
                .as_ref()
                .map_or_else(|| "choose…".to_owned(), Origin::to_string);
            egui::ComboBox::from_id_salt("conflict-origin")
                .selected_text(text)
                .width(260.0)
                .show_ui(ui, |ui| {
                    for (o, c) in &all.by_origin {
                        let label = format!("{o}  (+{} -{})", c.wins.len(), c.loses.len());
                        if ui
                            .selectable_label(self.selected.as_ref() == Some(o), label)
                            .clicked()
                        {
                            chosen = Some(o.clone());
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            ui.add(
                egui::TextEdit::singleline(&mut self.conflict_filter)
                    .hint_text("Filter paths")
                    .desired_width(200.0),
            );
        });
        if let Some(o) = chosen {
            self.selected = Some(o);
        }
        let Some(origin) = &self.selected else {
            ui.label("Select a mod on the left to see which files it wins and loses.");
            return;
        };
        let Some(c) = all.of(origin) else {
            ui.label(format!(
                "{origin} is not enabled in this profile, so the game reads none of its files."
            ));
            return;
        };
        let mut summary = format!(
            "{} files: wins {}, loses {}",
            c.files,
            c.wins.len(),
            c.loses.len()
        );
        if c.is_redundant() {
            summary.push_str(". Every file is overridden: the mod changes nothing.");
        }
        ui.label(summary);
        ui.separator();
        let generation = self.conflicts.generation;
        let stale = self.conflict_shown.as_ref().is_none_or(|s| {
            s.origin != *origin || s.filter != self.conflict_filter || s.generation != generation
        });
        if stale {
            let filter = &self.conflict_filter;
            let pick = |files: &[FileConflict]| {
                files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| matches_filter(&f.path, filter))
                    .map(|(i, _)| i)
                    .collect()
            };
            self.conflict_shown = Some(ShownConflicts {
                origin: origin.clone(),
                filter: filter.clone(),
                generation,
                wins: pick(&c.wins),
                loses: pick(&c.loses),
            });
        }
        let Some(shown) = &self.conflict_shown else {
            return;
        };
        ui.columns(2, |cols| {
            conflict_list(
                &mut cols[0],
                "wins",
                &format!("Wins ({})", shown.wins.len()),
                &c.wins,
                &shown.wins,
                |f| {
                    let l: Vec<String> = f.losers.iter().map(ToString::to_string).collect();
                    format!("over {}", l.join(", "))
                },
            );
            conflict_list(
                &mut cols[1],
                "loses",
                &format!("Loses ({})", shown.loses.len()),
                &c.loses,
                &shown.loses,
                |f| format!("to {}", f.winner),
            );
        });
    }

    fn dialogs(
        &mut self,
        ui: &mut Ui,
        running: bool,
        wake: &(impl Fn() + Clone + Send + 'static),
        action: &mut Option<ViewAction>,
    ) {
        let ctx = ui.ctx().clone();
        if self.install.is_some() {
            let mut close = false;
            let mut start = false;
            let installed = self.installed.clone();
            let profile = self.profile.name().to_owned();
            let d = self.install.as_mut().expect("checked");
            egui::Modal::new(egui::Id::unique("install-dialog")).show(&ctx, |ui| {
                ui.set_width(520.0);
                ui.heading("Install a mod");
                ui.add_space(6.0);
                ui.label("Folder or .zip archive");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.source).desired_width(300.0));
                    if ui.button("Archive…").clicked() {
                        *action = Some(ViewAction::PickInstall { folder: false });
                    }
                    if ui.button("Folder…").clicked() {
                        *action = Some(ViewAction::PickInstall { folder: true });
                    }
                });
                ui.label("Name");
                let default_name = d.mod_name();
                ui.add(
                    egui::TextEdit::singleline(&mut d.name)
                        .hint_text(default_name)
                        .desired_width(300.0),
                );
                ui.checkbox(&mut d.enable, format!("Enable in profile {profile}"));
                ui.checkbox(&mut d.replace, "Replace a mod of the same name");
                ui.checkbox(
                    &mut d.ignore_fomod,
                    "Install a FOMOD installer's files as they are",
                );
                ui.add_space(6.0);
                let problem = if running {
                    Some(GAME_RUNNING.to_owned())
                } else {
                    d.problem(&installed)
                };
                if let Some(p) = &problem {
                    ui.label(RichText::new(p).color(ui.visuals().warn_fg_color));
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(problem.is_none(), egui::Button::new("Install"))
                        .clicked()
                    {
                        start = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
            if start {
                self.start_install(wake.clone());
            } else if close {
                self.install = None;
            }
        }
        if let Some((name, copy)) = &mut self.new_profile {
            let mut close = false;
            let mut create = false;
            let problem = check_new_name(name.trim(), &self.profiles, None).err();
            let current = self.profile.name().to_owned();
            egui::Modal::new(egui::Id::unique("profile-dialog")).show(&ctx, |ui| {
                ui.set_width(360.0);
                ui.heading("New profile");
                ui.add(egui::TextEdit::singleline(name).hint_text("Name"));
                ui.checkbox(copy, format!("Copy of {current}"));
                if let Some(p) = &problem {
                    ui.label(RichText::new(p).color(ui.visuals().warn_fg_color));
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(problem.is_none(), egui::Button::new("Create"))
                        .clicked()
                    {
                        create = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
            if create {
                let (n, c) = (name.trim().to_owned(), *copy);
                self.new_profile = None;
                if let Err(e) = self.create_profile(&n, c) {
                    self.message = Some((e.to_string(), true));
                }
            } else if close {
                self.new_profile = None;
            }
        }
        if let Some(name) = self.remove.clone() {
            let mut close = false;
            let mut go = false;
            egui::Modal::new(egui::Id::unique("remove-dialog")).show(&ctx, |ui| {
                ui.set_width(380.0);
                ui.heading(format!("Remove {name}?"));
                ui.label("Its folder is deleted and every profile stops listing it.");
                if running {
                    ui.label(RichText::new(GAME_RUNNING).color(ui.visuals().warn_fg_color));
                }
                ui.horizontal(|ui| {
                    let remove = egui::Button::new(
                        RichText::new("Remove").color(ui.visuals().error_fg_color),
                    );
                    if ui.add_enabled(!running, remove).clicked() {
                        go = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
            if go {
                self.remove = None;
                self.start_remove(name, wake.clone());
            } else if close {
                self.remove = None;
            }
        }
    }
}

/// The Conflicts tab's lists after the path filter: indices into the
/// origin's wins and loses, kept while the origin, the filter and the scan
/// stay the same.
struct ShownConflicts {
    origin: Origin,
    filter: String,
    generation: u64,
    wins: Vec<usize>,
    loses: Vec<usize>,
}

/// Why mods cannot be installed or removed: the game has indexed the
/// instance's files and may still read them.
const GAME_RUNNING: &str =
    "the game is running on this instance; install and remove mods after it exits";

enum ModMenu {
    Toggle(String, bool),
    Move(String, usize),
    Conflicts(String),
    OverwriteConflicts,
    Open(String),
    Remove(String),
}

/// A row's enable checkbox in `cell`, named for accessibility. A child
/// UI keeps it from moving the row layout.
fn check(
    ui: &mut Ui,
    cell: egui::Rect,
    on: &mut bool,
    enabled: bool,
    name: &str,
) -> egui::Response {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cell)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    if !enabled {
        child.disable();
    }
    child
        .add(egui::Checkbox::without_text(on))
        .accessible_name(format!("Enable {name}"))
}

/// The drag handle: three short lines (drawn, as the default fonts have
/// no such symbol).
fn grip(ui: &Ui, cell: egui::Rect) {
    let c = cell.center();
    let stroke = egui::Stroke::new(1.0, ui.visuals().weak_text_color());
    for dy in [-4.0, 0.0, 4.0] {
        ui.painter()
            .hline(egui::Rangef::new(c.x - 5.0, c.x + 5.0), c.y + dy, stroke);
    }
}

fn is_implicit(name: &str) -> bool {
    IMPLICIT_PLUGINS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(name))
}

fn issue_text(issue: &Issue, plugin: &str) -> Option<String> {
    match issue {
        Issue::MissingMaster { plugin: p, master } if p.eq_ignore_ascii_case(plugin) => {
            Some(format!("needs master {master}, which is not loaded"))
        }
        Issue::MisorderedMaster { plugin: p, master } if p.eq_ignore_ascii_case(plugin) => {
            Some(format!("loads before its master {master}"))
        }
        _ => None,
    }
}

/// The index each row would have in the original game: `00`, `01`… for
/// full plugins, `FE:000`… for light ones; empty when not loaded.
fn load_indices(report: &PluginReport) -> Vec<String> {
    let (mut full, mut light) = (0usize, 0usize);
    report
        .rows
        .iter()
        .map(|r| {
            if r.index.is_none() {
                return String::new();
            }
            if r.info.as_ref().is_some_and(|i| i.is_light) {
                light += 1;
                format!("FE:{:03X}", light - 1)
            } else {
                full += 1;
                format!("{:02X}", full - 1)
            }
        })
        .collect()
}

fn conflict_badge(ui: &Ui, wins: usize, loses: usize, redundant: bool) -> (String, Color32) {
    let v = ui.visuals();
    if redundant {
        return ("redundant".to_owned(), v.error_fg_color);
    }
    match (wins, loses) {
        (0, 0) => (String::new(), v.weak_text_color()),
        (w, 0) => (format!("+{w}"), Color32::from_rgb(110, 190, 110)),
        (0, l) => (format!("-{l}"), v.warn_fg_color),
        (w, l) => (format!("+{w} -{l}"), v.text_color()),
    }
}

fn conflict_list(
    ui: &mut Ui,
    id: &str,
    title: &str,
    files: &[FileConflict],
    shown: &[usize],
    detail: impl Fn(&FileConflict) -> String,
) {
    ui.strong(title);
    egui::ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, shown.len(), |ui, range| {
            for f in shown[range].iter().map(|&i| &files[i]) {
                ui.horizontal(|ui| {
                    ui.label(&f.path);
                    ui.label(RichText::new(detail(f)).weak());
                });
            }
        });
}
