//! Where instances live, and creating, cloning, renaming and deleting
//! them.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::INSTANCE_FILE;
use crate::error::{Error, Result, io};
use crate::fsutil::{absolute, copy_dir, find_ignoring_case, subdirs, temp_sibling, validate_name};
use crate::instance::Instance;

/// Environment variable that overrides the launcher's data folder.
pub const HOME_ENV: &str = "SKYFORGE_LAUNCHER_HOME";
/// A file of this name next to the launcher binary makes it portable: the
/// data folder is the binary's folder.
pub const PORTABLE_MARKER: &str = "portable.txt";
/// Folder name of the launcher's data under the platform's data folder.
pub const APP_DIR: &str = "skyforge-launcher";

/// The launcher's data folder, holding `instances/<name>/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    root: PathBuf,
}

/// One entry of [`Home::list`]: an instance folder and whether it opened.
#[derive(Debug)]
pub struct Listed {
    /// Folder name (the instance's name).
    pub name: String,
    /// The instance, or why it could not be opened.
    pub instance: Result<Instance>,
}

impl Home {
    /// A data folder at `root`; a relative `root` is taken from the
    /// current folder, now, so instance paths stay valid from anywhere.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Home {
            root: absolute(&root.into()),
        }
    }

    /// Finds the data folder: [`HOME_ENV`] if set; else the launcher's own
    /// folder when [`PORTABLE_MARKER`] sits next to the running binary;
    /// else the platform's per-user data folder (see [`platform_dir`]).
    pub fn locate() -> Result<Self> {
        if let Some(dir) = std::env::var_os(HOME_ENV).filter(|v| !v.is_empty()) {
            return Ok(Home::at(dir));
        }
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .filter(|dir| dir.join(PORTABLE_MARKER).is_file())
        {
            return Ok(Home::at(dir));
        }
        platform_dir().map(Home::at).ok_or_else(|| Error::Io {
            path: PathBuf::from(APP_DIR),
            source: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no per-user data folder found; set {HOME_ENV}"),
            ),
        })
    }

    /// The data folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder holding one subfolder per instance.
    pub fn instances_dir(&self) -> PathBuf {
        self.root.join("instances")
    }

    fn dir_of(&self, name: &str) -> PathBuf {
        self.instances_dir().join(name)
    }

    /// Every instance folder, sorted by name; a broken instance is listed
    /// with its error instead of failing the whole list.
    pub fn list(&self) -> Result<Vec<Listed>> {
        Ok(subdirs(&self.instances_dir())?
            .into_iter()
            .map(|name| Listed {
                instance: Instance::open(self.dir_of(&name)),
                name,
            })
            .collect())
    }

    /// Opens the instance called `name`.
    pub fn instance(&self, name: &str) -> Result<Instance> {
        validate_name(name)?;
        let real = find_ignoring_case(&self.instances_dir(), name)
            .ok_or_else(|| Error::NoInstance(name.to_owned()))?;
        Instance::open(self.dir_of(&real))
    }

    /// Opens an instance given by name, or by the path of its folder.
    pub fn find(&self, name_or_path: &str) -> Result<Instance> {
        let p = Path::new(name_or_path);
        if p.join(INSTANCE_FILE).is_file() {
            return Instance::open(p);
        }
        self.instance(name_or_path)
    }

    fn check_free(&self, name: &str) -> Result<()> {
        validate_name(name)?;
        match find_ignoring_case(&self.instances_dir(), name) {
            Some(_) => Err(Error::InstanceExists(name.to_owned())),
            None => Ok(()),
        }
    }

    /// Creates an instance over the game's `Data` folder, with an empty
    /// default profile. A relative `game_data` is taken from the current
    /// folder and saved absolute.
    pub fn create(&self, name: &str, game_data: impl Into<PathBuf>) -> Result<Instance> {
        self.check_free(name)?;
        let dir = self.dir_of(name);
        // Built aside and renamed in, so a failure leaves no half instance.
        let tmp = temp_sibling(&dir, "new");
        let built = Instance::init(&tmp, absolute(&game_data.into()));
        let built = built.and_then(|_| fs::rename(&tmp, &dir).map_err(io(&dir)));
        if let Err(e) = built {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
        Instance::open(&dir)
    }

    /// Copies instance `from` (settings, profiles, its own mods, overwrite
    /// and saves) to a new instance `to`. A mods folder outside the
    /// instance is shared, not copied.
    pub fn clone_instance(&self, from: &str, to: &str) -> Result<Instance> {
        let src = self.instance(from)?;
        self.check_free(to)?;
        let dir = self.dir_of(to);
        let tmp = temp_sibling(&dir, "clone");
        let copied = copy_dir(src.dir(), &tmp)
            .map(drop)
            .and_then(|()| fs::rename(&tmp, &dir).map_err(io(&dir)));
        if let Err(e) = copied {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
        Instance::open(&dir)
    }

    /// Renames instance `from` to `to`.
    pub fn rename(&self, from: &str, to: &str) -> Result<Instance> {
        let src = self.instance(from)?;
        validate_name(to)?;
        // Changing only the case of the name is allowed.
        if !from.eq_ignore_ascii_case(to) {
            self.check_free(to)?;
        }
        let dir = self.dir_of(to);
        fs::rename(src.dir(), &dir).map_err(io(src.dir()))?;
        Instance::open(&dir)
    }

    /// Deletes instance `name` and everything in its folder. Folders it
    /// only points at (the game's Data, an outside mods folder) are not
    /// touched.
    pub fn delete(&self, name: &str) -> Result<()> {
        let inst = self.instance(name)?;
        // Moved aside first so a failure midway leaves no half instance
        // under its name.
        let tmp = temp_sibling(inst.dir(), "deleted");
        fs::rename(inst.dir(), &tmp).map_err(io(inst.dir()))?;
        fs::remove_dir_all(&tmp).map_err(io(&tmp))
    }
}

/// The per-user data folder for the launcher: `$XDG_DATA_HOME` (or
/// `~/.local/share`) on Linux and other Unix, `%LOCALAPPDATA%` on Windows
/// (mods are large and belong to this machine, not the roaming profile),
/// `~/Library/Application Support` on macOS; with [`APP_DIR`] appended.
pub fn platform_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))
    };
    base.map(|b| b.join(APP_DIR))
}
