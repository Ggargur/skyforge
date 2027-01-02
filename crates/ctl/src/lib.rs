//! The command line tool over the console socket of a running
//! `skyforge-viewer` (docs/testing.md, "The console socket"), for a person
//! at a terminal beside the game and for a program alike. It holds no
//! state: the game keeps it. Kept apart from `sky-game`, so that it builds
//! and starts without the renderer.

mod compare;
#[cfg(unix)]
mod game;
#[cfg(unix)]
mod replay;
mod report;

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

/// Where the socket is when no path is given, for the viewer's flag and
/// this tool alike.
pub fn default_socket() -> Result<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .map(|d| d.join("skyforge.sock"))
        .context("there is no $XDG_RUNTIME_DIR: name the socket's path")
}

const EXAMPLES: &str = "\
Examples:
  skyforge-ctl start --data ~/Skyrim/Data --cell WhiterunBanneredMare
  skyforge-ctl state
  skyforge-ctl stop

Answers go to stdout, errors to stderr; the exit code is 0 when it worked,
1 when it did not or the game refused, 2 for a command written wrong.";

/// Drives a running Skyforge, a rewrite of the game Skyrim, from the
/// command line.
///
/// The game is the program skyforge-viewer. It is reached over a Unix socket
/// it opens with --console-socket: one `start` started, or one somebody is
/// playing.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Debug, Parser)]
#[command(name = "skyforge-ctl", after_help = EXAMPLES)]
pub struct Cli {
    /// The game's socket [default: $XDG_RUNTIME_DIR/skyforge.sock].
    /// Before the command's own words
    #[arg(long, global = true)]
    socket: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

// Without Unix sockets only `compare` reads its fields.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Debug, Subcommand)]
enum Command {
    /// Starts the game with a socket, and returns once the player stands.
    ///
    /// The game keeps running after this command ends; what it prints goes
    /// to a log beside the socket. Without --cell or a save the game shows
    /// its main menu, where no player stands.
    ///
    /// Example: skyforge-ctl start --data ~/Skyrim/Data --cell WhiterunBanneredMare
    Start {
        /// The viewer's program [default: the one beside this tool, else
        /// the one in $PATH]
        #[arg(long)]
        viewer: Option<PathBuf>,
        /// Seconds to wait for the player to stand
        #[arg(long, default_value_t = 300)]
        wait: u32,
        /// The viewer's own flags (skyforge-viewer --help)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        flags: Vec<String>,
    },
    /// Starts the game again from a playtest report and plays its input,
    /// then prints where it left the recorded path.
    ///
    /// The viewer's flags that say what game the report was made in are
    /// taken from it; the data's are not (--data or --instance). The game
    /// keeps running once the replay is done. Example: skyforge-ctl replay
    /// reports/2026-01-31_20-15-00 -- --data ~/Skyrim/Data
    Replay {
        report: PathBuf,
        /// Put the player back on the recorded path when he leaves it
        #[arg(long)]
        correct: bool,
        /// The viewer's program, as for `start`
        #[arg(long)]
        viewer: Option<PathBuf>,
        /// Seconds to wait for the player to stand
        #[arg(long, default_value_t = 300)]
        wait: u32,
        /// The viewer's own flags (skyforge-viewer --help)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        flags: Vec<String>,
    },
    /// Runs one line of the game's console, and prints what it answers.
    ///
    /// Example: skyforge-ctl console player.additem 0000000f 100
    /// (`console help` lists the commands)
    Console {
        /// The line, with no quoting needed for an ordinary one
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        line: Vec<String>,
    },
    /// Holds keys and mouse buttons for a number of frames (60 are about a
    /// second).
    ///
    /// Keys: letters, digits, space, tab, esc, enter, shift, ctrl, alt, up,
    /// down, left, right, f1, f5, f9, f10; lmb and rmb are the left and right
    /// mouse buttons. Example: skyforge-ctl keys 60 w shift
    Keys {
        frames: u32,
        #[arg(required = true)]
        keys: Vec<String>,
    },
    /// Lets so many frames of the game pass, with no key held.
    ///
    /// Example: skyforge-ctl wait 120
    Wait { frames: u32 },
    /// Moves the mouse, which turns the view.
    ///
    /// Example: skyforge-ctl turn -200 0
    Turn {
        #[arg(allow_hyphen_values = true)]
        dx: String,
        #[arg(allow_hyphen_values = true)]
        dy: String,
    },
    /// Puts the mouse's cursor at a point of the window, in pixels: where
    /// `keys 1 lmb` then clicks in a menu.
    ///
    /// Example: skyforge-ctl cursor 300 240
    Cursor { x: u32, y: u32 },
    /// Saves the next frame the window shows as a PNG, where no file is.
    ///
    /// Example: skyforge-ctl look before.png
    Look { file: PathBuf },
    /// Waits until the player stands, with no load or trip under way: after
    /// a `coc`, `moveto` or quickload.
    ///
    /// Example: skyforge-ctl ready --wait 60
    Ready {
        /// Seconds to wait; 0 asks once
        #[arg(long, default_value_t = 120)]
        wait: u32,
    },
    /// Says where the game is: place, player, menu, weather and time.
    ///
    /// Example: skyforge-ctl state
    State,
    /// Ends the game, as closing its window does (no save of its own).
    ///
    /// Example: skyforge-ctl stop
    Stop,
    /// Runs a file of requests, one a line, and stops at the first refused.
    ///
    /// A line is `console <line>`, `keys <frames> <key>...`, `wait <frames>`,
    /// `turn <dx> <dy>`, `cursor <x> <y>`, `look <file.png>`, `ready`, `state` or `stop`; blank
    /// lines and lines starting with # are passed over. `ready` waits, as
    /// the command does. Example: skyforge-ctl run bug.txt
    Run {
        /// The file, or - for stdin
        file: PathBuf,
    },
    /// Compares two pictures of the same size. Needs no game.
    ///
    /// Says how many pixels differ, by how much (of 255, the most changed
    /// channel of each) and in which rectangle; the exit code is 0 whether
    /// or not they differ. Example: skyforge-ctl compare a.png b.png d.png
    Compare {
        a: PathBuf,
        b: PathBuf,
        /// Where to write the first picture, dimmed, with every differing
        /// pixel red; no file may be there
        out: Option<PathBuf>,
    },
    /// Prints a playtest report as text. Needs no game.
    ///
    /// The player's words, where it was made, the last minute by the second,
    /// the slowest frames with their parts, and the stages and activations.
    /// Example: skyforge-ctl report reports/2026-01-31_20-15-00
    Report { folder: PathBuf },
}

/// Carries a command out, its answer written to `out`.
pub fn execute(cli: Cli, out: &mut dyn Write) -> Result<()> {
    if let Command::Compare { a, b, out: picture } = &cli.command {
        return compare::run(a, b, picture.as_deref(), out);
    }
    if let Command::Report { folder } = &cli.command {
        return report::report(folder, out);
    }
    #[cfg(unix)]
    return game::run(cli.socket, cli.command, out);
    #[cfg(not(unix))]
    anyhow::bail!("the console socket needs Unix sockets")
}
