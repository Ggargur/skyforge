//! `skyforge-launcher`: manage Skyforge instances, profiles and mods, and
//! launch the game on them. See `docs/launcher.md`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use sky_launcher::{
    Error, Home, InstallOptions, Instance, Mo2Options, Origin, Result, add_to_profiles, conflicts,
    describe, game_command, import_mo2, install, plugin_report, uninstall,
};
use sky_loadorder::Issue;

/// `println!` that ends the program quietly when stdout is closed (the
/// reader of a pipe, such as `| head`, has gone), instead of panicking.
macro_rules! out {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if let Err(e) = writeln!(std::io::stdout().lock(), $($arg)*) {
            stdout_failed(&e);
        }
    }};
}

fn stdout_failed(e: &std::io::Error) -> ! {
    if e.kind() == std::io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    eprintln!("error: writing to stdout: {e}");
    std::process::exit(1);
}

/// A path typed relative to where the command runs, made absolute so it
/// means the same thing when saved and used from elsewhere. A bare program
/// name (no folder) is left to the `PATH` search.
fn absolute_path(p: PathBuf, keep_bare: bool) -> PathBuf {
    if keep_bare && p.components().count() == 1 && !p.is_absolute() {
        return p;
    }
    std::path::absolute(&p).unwrap_or(p)
}

#[derive(Parser, Debug)]
#[command(
    name = "skyforge-launcher",
    about = "Skyforge instances, profiles and mods",
    long_about = "Skyforge instances, profiles and mods. Without a command it opens the \
                  launcher window (when built with the `gui` feature)."
)]
struct Cli {
    /// Launcher data folder (default: $SKYFORGE_LAUNCHER_HOME, portable
    /// mode, or the per-user data folder).
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    /// Open the window on this instance (name or folder) instead of the
    /// instance list.
    #[arg(long, value_name = "INSTANCE")]
    open: Option<String>,
    /// Save the window as a PNG once it has settled, then close it.
    #[arg(long, value_name = "FILE")]
    screenshot: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Create, list, copy, rename, delete and configure instances.
    #[command(subcommand)]
    Instance(InstanceCmd),
    /// Create and list profiles.
    #[command(subcommand)]
    Profile(ProfileCmd),
    /// Install, list, enable, disable and order mods.
    #[command(subcommand)]
    Mod(ModCmd),
    /// Show the load order: flags, where each plugin comes from, missing
    /// masters.
    Plugins {
        instance: String,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Enable, disable and order plugins.
    #[command(subcommand)]
    Plugin(PluginCmd),
    /// Show which files each mod wins and loses, and to whom.
    Conflicts {
        instance: String,
        #[arg(long)]
        profile: Option<String>,
        /// Only this mod (`<Data>` and `<Overwrite>` name the others).
        #[arg(long = "mod")]
        only: Option<String>,
        /// List every file, not only the counts.
        #[arg(long)]
        files: bool,
    },
    /// Start Skyforge on an instance.
    Launch {
        instance: String,
        #[arg(long)]
        profile: Option<String>,
        /// Print the command instead of running it.
        #[arg(long)]
        dry_run: bool,
        /// Extra arguments for Skyforge, after `--`.
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// Import a Mod Organizer 2 profile folder as a new instance.
    ImportMo2 {
        /// `<MO2 instance>/profiles/<profile>`.
        profile_dir: PathBuf,
        /// Name of the new instance.
        #[arg(long)]
        name: String,
        /// The game's Data folder (default: from ModOrganizer.ini).
        #[arg(long)]
        data: Option<PathBuf>,
        /// Copy the mods into the instance instead of using MO2's mods
        /// folder in place.
        #[arg(long)]
        copy: bool,
    },
}

#[derive(Subcommand, Debug)]
enum InstanceCmd {
    /// Create an instance over the game's Data folder.
    Create {
        name: String,
        /// The game's `Data` folder (Steam or GOG install).
        #[arg(long)]
        data: PathBuf,
    },
    /// List instances.
    List,
    /// Show an instance's settings.
    Show { name: String },
    /// Copy an instance.
    Clone { from: String, to: String },
    /// Rename an instance.
    Rename { from: String, to: String },
    /// Delete an instance and everything in its folder.
    Delete {
        name: String,
        /// Confirm the deletion.
        #[arg(long)]
        yes: bool,
    },
    /// Change an instance's settings.
    Set {
        name: String,
        /// The game's Data folder.
        #[arg(long)]
        data: Option<PathBuf>,
        /// Profile used when none is named.
        #[arg(long)]
        default_profile: Option<String>,
        /// Program to launch.
        #[arg(long)]
        executable: Option<PathBuf>,
        /// Launch the default program again.
        #[arg(long)]
        clear_executable: bool,
        /// Drop every launch argument (before `--arg` adds).
        #[arg(long)]
        clear_args: bool,
        /// Add a launch argument (repeatable), e.g. `--arg=--no-lod`.
        #[arg(long = "arg", allow_hyphen_values = true)]
        args: Vec<String>,
        /// Set an environment variable, `KEY=VALUE` (repeatable).
        #[arg(long = "env")]
        env: Vec<String>,
        /// Remove an environment variable (repeatable).
        #[arg(long = "unset-env")]
        unset_env: Vec<String>,
    },
}

#[derive(Subcommand, Debug)]
enum ProfileCmd {
    /// Create a profile, empty or as a copy of another.
    Create {
        instance: String,
        name: String,
        #[arg(long)]
        from: Option<String>,
    },
    /// List profiles.
    List { instance: String },
}

#[derive(Subcommand, Debug)]
enum ModCmd {
    /// List mods by priority (lowest first) with their state.
    List {
        instance: String,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Install a mod from a folder or a .zip archive.
    Install {
        instance: String,
        source: PathBuf,
        /// Mod name (default: the folder or archive name).
        #[arg(long)]
        name: Option<String>,
        /// Profile to enable it in (default: the instance's default).
        #[arg(long)]
        profile: Option<String>,
        /// Do not enable it anywhere.
        #[arg(long)]
        disabled: bool,
        /// Replace an installed mod of the same name.
        #[arg(long)]
        replace: bool,
        /// Install a mod with a FOMOD installer as it is.
        #[arg(long)]
        ignore_fomod: bool,
    },
    /// Uninstall a mod: delete its folder and drop it from every profile.
    Remove {
        instance: String,
        name: String,
        /// Confirm the deletion.
        #[arg(long)]
        yes: bool,
    },
    /// Enable a mod.
    Enable {
        instance: String,
        name: String,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Disable a mod.
    Disable {
        instance: String,
        name: String,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Move a mod to a priority (0 is lowest; files of higher mods win).
    Order {
        instance: String,
        name: String,
        priority: usize,
        #[arg(long)]
        profile: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
enum PluginCmd {
    /// Enable a plugin (added at the end of the load order if new).
    Enable {
        instance: String,
        name: String,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Disable a plugin.
    Disable {
        instance: String,
        name: String,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Move a plugin to a position in the profile's list (0 is first).
    Order {
        instance: String,
        name: String,
        position: usize,
        #[arg(long)]
        profile: Option<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let home = match cli.home.clone().map(Home::at).map_or_else(Home::locate, Ok) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let Some(cmd) = cli.cmd else {
        return window(home, cli.open, cli.screenshot);
    };
    if cli.open.is_some() || cli.screenshot.is_some() {
        eprintln!("error: --open and --screenshot are for the window; leave out the command");
        return ExitCode::from(2);
    }
    match run(&home, cmd) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Opens the launcher window.
#[cfg(feature = "gui")]
fn window(home: Home, open: Option<String>, screenshot: Option<PathBuf>) -> ExitCode {
    let screenshot = screenshot.map(|p| absolute_path(p, false));
    let options = sky_launcher::gui::GuiOptions {
        home,
        open,
        screenshot,
    };
    match sky_launcher::gui::run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: the launcher window failed: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Without the window, no command is a usage error.
#[cfg(not(feature = "gui"))]
fn window(_home: Home, _open: Option<String>, _screenshot: Option<PathBuf>) -> ExitCode {
    use clap::CommandFactory as _;
    let _ = Cli::command().print_help();
    eprintln!("\nerror: this launcher was built without the window; give a command");
    ExitCode::from(2)
}

fn run(home: &Home, cmd: Cmd) -> Result<ExitCode> {
    match cmd {
        Cmd::Instance(c) => instance_cmd(home, c)?,
        Cmd::Profile(ProfileCmd::Create {
            instance,
            name,
            from,
        }) => {
            let i = home.find(&instance)?;
            i.create_profile(&name, from.as_deref())?;
            out!("created profile {name}");
        }
        Cmd::Profile(ProfileCmd::List { instance }) => {
            let i = home.find(&instance)?;
            for p in i.profiles()? {
                let mark = if p == i.config().default_profile {
                    " (default)"
                } else {
                    ""
                };
                out!("{p}{mark}");
            }
        }
        Cmd::Mod(c) => mod_cmd(home, c)?,
        Cmd::Plugins { instance, profile } => {
            let i = home.find(&instance)?;
            let p = i.profile(profile.as_deref())?;
            let r = i.resolve_profile(&p)?;
            let report = plugin_report(&r, &p)?;
            for row in &report.rows {
                let idx = row
                    .index
                    .map_or_else(|| "  -".to_owned(), |n| format!("{n:3}"));
                let flags = row
                    .info
                    .as_ref()
                    .map_or("   ", |i| match (i.is_master, i.is_light) {
                        (_, true) => "ESL",
                        (true, false) => "ESM",
                        (false, false) => "ESP",
                    });
                // `=`: loaded whatever the profile says (a master or a
                // Creation Club plugin); `*`: loaded by the profile.
                let state = match (row.implicit, row.index.is_some()) {
                    (true, _) => "=",
                    (false, true) => "*",
                    (false, false) => " ",
                };
                let from = row
                    .origin
                    .as_ref()
                    .map(Origin::to_string)
                    .unwrap_or_default();
                let err = row
                    .error
                    .as_deref()
                    .map(|e| format!("  [{e}]"))
                    .unwrap_or_default();
                out!("{idx} {state} {flags} {}  ({from}){err}", row.name);
            }
            for issue in &report.issues {
                match issue {
                    Issue::MissingMaster { plugin, master } => {
                        out!("warning: {plugin} needs master {master}, which is not loaded");
                    }
                    Issue::MisorderedMaster { plugin, master } => {
                        out!("warning: {plugin} loads before its master {master}");
                    }
                }
            }
            if !report.issues.is_empty() {
                return Ok(ExitCode::from(2));
            }
        }
        Cmd::Plugin(c) => plugin_cmd(home, c)?,
        Cmd::Conflicts {
            instance,
            profile,
            only,
            files,
        } => {
            let i = home.find(&instance)?;
            let r = i.resolve(profile.as_deref())?;
            let all = conflicts(&r)?;
            for (origin, c) in &all.by_origin {
                if only
                    .as_deref()
                    .is_some_and(|m| !origin.to_string().eq_ignore_ascii_case(m))
                {
                    continue;
                }
                let redundant = if c.is_redundant() {
                    "  (every file overridden)"
                } else {
                    ""
                };
                out!(
                    "{origin}: {} files, wins {}, loses {}{redundant}",
                    c.files,
                    c.wins.len(),
                    c.loses.len()
                );
                if files {
                    for f in &c.wins {
                        let losers: Vec<String> =
                            f.losers.iter().map(ToString::to_string).collect();
                        out!("  + {}  over {}", f.path, losers.join(", "));
                    }
                    for f in &c.loses {
                        out!("  - {}  to {}", f.path, f.winner);
                    }
                }
            }
        }
        Cmd::Launch {
            instance,
            profile,
            dry_run,
            extra,
        } => {
            let i = home.find(&instance)?;
            let p = i.profile(profile.as_deref())?;
            let r = i.resolve_profile(&p)?;
            for m in &r.missing_mods {
                eprintln!("warning: enabled mod {m} is not installed");
            }
            for m in &r.missing_plugins {
                eprintln!("warning: enabled plugin {m} is in no enabled mod or Data");
            }
            let mut cmd = game_command(&i, p.name(), &extra);
            let program = PathBuf::from(cmd.get_program());
            if dry_run {
                out!("{}", describe(&cmd));
                return Ok(ExitCode::SUCCESS);
            }
            let status = cmd.status().map_err(|source| Error::Io {
                path: program.clone(),
                source,
            })?;
            return Ok(match status.code() {
                Some(0) => ExitCode::SUCCESS,
                Some(c) => ExitCode::from(u8::try_from(c).unwrap_or(1)),
                None => ExitCode::FAILURE,
            });
        }
        Cmd::ImportMo2 {
            profile_dir,
            name,
            data,
            copy,
        } => {
            let opts = Mo2Options {
                name,
                game_data: data,
                copy,
            };
            let (i, report) = import_mo2(home, &profile_dir, &opts)?;
            out!(
                "imported {} as {}: {} mods, {} plugins, {} INIs, {} saves",
                profile_dir.display(),
                i.name(),
                report.mods,
                report.plugins,
                report.inis,
                report.saves
            );
            for m in &report.missing_mods {
                eprintln!("warning: mod {m} is listed but its folder is missing; skipped");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn instance_cmd(home: &Home, cmd: InstanceCmd) -> Result<()> {
    match cmd {
        InstanceCmd::Create { name, data } => {
            if !data.is_dir() {
                eprintln!("warning: {} is not a folder", data.display());
            }
            let i = home.create(&name, data)?;
            out!("created {} in {}", i.name(), i.dir().display());
        }
        InstanceCmd::List => {
            for l in home.list()? {
                match l.instance {
                    Ok(i) => out!("{}  ({})", l.name, i.game_data().display()),
                    Err(e) => out!("{}  [broken: {e}]", l.name),
                }
            }
        }
        InstanceCmd::Show { name } => {
            let i = home.find(&name)?;
            let c = i.config();
            out!("name: {}", i.name());
            out!("folder: {}", i.dir().display());
            out!("game data: {}", c.game_data.display());
            out!("mods: {}", i.mods_dir().display());
            out!("overwrite: {}", i.overwrite_dir().display());
            out!("default profile: {}", c.default_profile);
            if let Some(e) = &c.launch.executable {
                out!("executable: {}", e.display());
            }
            out!("launch args: {:?}", c.launch.args);
            for (k, v) in &c.launch.env {
                out!("env: {k}={v}");
            }
        }
        InstanceCmd::Clone { from, to } => {
            let i = home.clone_instance(&from, &to)?;
            out!("cloned {from} to {}", i.name());
        }
        InstanceCmd::Rename { from, to } => {
            let i = home.rename(&from, &to)?;
            out!("renamed {from} to {}", i.name());
        }
        InstanceCmd::Delete { name, yes } => {
            if !yes {
                return Err(Error::Usage(format!(
                    "deleting {name} removes its mods, saves and profiles; pass --yes to confirm"
                )));
            }
            home.delete(&name)?;
            out!("deleted {name}");
        }
        InstanceCmd::Set {
            name,
            data,
            default_profile,
            executable,
            clear_executable,
            clear_args,
            args,
            env,
            unset_env,
        } => {
            let mut i = home.find(&name)?;
            if let Some(p) = &default_profile {
                // Must exist.
                i.profile(Some(p))?;
            }
            let c = i.config_mut();
            if let Some(d) = data {
                c.game_data = absolute_path(d, false);
            }
            if let Some(p) = default_profile {
                c.default_profile = p;
            }
            if clear_executable {
                c.launch.executable = None;
            }
            if let Some(e) = executable {
                c.launch.executable = Some(absolute_path(e, true));
            }
            if clear_args {
                c.launch.args.clear();
            }
            c.launch.args.extend(args);
            for kv in env {
                let Some((k, v)) = sky_launcher::config::parse_env(&kv) else {
                    return Err(Error::Usage(format!("--env {kv:?} is not KEY=VALUE")));
                };
                c.launch.env.insert(k, v);
            }
            for k in unset_env {
                c.launch.env.remove(&k);
            }
            i.save()?;
            out!("saved {}", i.name());
        }
    }
    Ok(())
}

fn with_profile(
    home: &Home,
    instance: &str,
    profile: Option<&str>,
    change: impl FnOnce(&Instance, &mut sky_launcher::Profile) -> Result<()>,
) -> Result<()> {
    let i = home.find(instance)?;
    let mut p = i.profile(profile)?;
    p.sync_mods(&i.installed_mods()?);
    change(&i, &mut p)?;
    p.save()
}

fn mod_cmd(home: &Home, cmd: ModCmd) -> Result<()> {
    match cmd {
        ModCmd::List { instance, profile } => {
            let i = home.find(&instance)?;
            let p = i.profile(profile.as_deref())?;
            for (n, m) in p.mods(&i.installed_mods()?).iter().enumerate() {
                let state = if m.enabled { "+" } else { "-" };
                out!("{n:3} {state} {}", m.name);
            }
        }
        ModCmd::Install {
            instance,
            source,
            name,
            profile,
            disabled,
            replace,
            ignore_fomod,
        } => {
            let i = home.find(&instance)?;
            let opts = InstallOptions {
                name,
                replace,
                ignore_fomod,
            };
            let installed = install(&i, &source, &opts)?;
            let target = i.profile(profile.as_deref())?.name().to_owned();
            add_to_profiles(&i, &installed, (!disabled).then_some(target.as_str()))?;
            let from = if installed.data_root.as_os_str().is_empty() {
                String::new()
            } else {
                format!(" (from {})", installed.data_root.display())
            };
            out!(
                "installed {}: {} files{from}, plugins: {}",
                installed.name,
                installed.files,
                if installed.plugins.is_empty() {
                    "none".to_owned()
                } else {
                    installed.plugins.join(", ")
                }
            );
        }
        ModCmd::Remove {
            instance,
            name,
            yes,
        } => {
            if !yes {
                return Err(Error::Usage(format!(
                    "removing {name} deletes its folder; pass --yes to confirm"
                )));
            }
            uninstall(&home.find(&instance)?, &name)?;
            out!("removed {name}");
        }
        ModCmd::Enable {
            instance,
            name,
            profile,
        } => with_profile(home, &instance, profile.as_deref(), |_, p| {
            p.set_mod_enabled(&name, true)
        })?,
        ModCmd::Disable {
            instance,
            name,
            profile,
        } => with_profile(home, &instance, profile.as_deref(), |_, p| {
            p.set_mod_enabled(&name, false)
        })?,
        ModCmd::Order {
            instance,
            name,
            priority,
            profile,
        } => with_profile(home, &instance, profile.as_deref(), |_, p| {
            p.move_mod(&name, priority)
        })?,
    }
    Ok(())
}

fn plugin_cmd(home: &Home, cmd: PluginCmd) -> Result<()> {
    match cmd {
        PluginCmd::Enable {
            instance,
            name,
            profile,
        } => with_profile(home, &instance, profile.as_deref(), |_, p| {
            p.set_plugin_enabled(&name, true);
            Ok(())
        }),
        PluginCmd::Disable {
            instance,
            name,
            profile,
        } => with_profile(home, &instance, profile.as_deref(), |_, p| {
            p.set_plugin_enabled(&name, false);
            Ok(())
        }),
        PluginCmd::Order {
            instance,
            name,
            position,
            profile,
        } => with_profile(home, &instance, profile.as_deref(), |_, p| {
            p.move_plugin(&name, position)
        }),
    }
}
