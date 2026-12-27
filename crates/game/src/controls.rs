//! The game's controls: `interface/controls/pc/controlmap.txt` (read
//! through the VFS, so a mod's loose file wins), the DirectInput codes it
//! is written in, the mouse's `[Controls]` settings and the decision of
//! taking the pointer. See `docs/getting-started.md`.
//!
//! The file's layout is its own header's: blank lines separate the input
//! contexts, `//` starts a comment, fields are separated by tabs (event
//! name, keyboard scan code, mouse button, gamepad code, three remappable
//! flags, an optional group mask). `0xff` is unbound, `,` separates
//! alternatives, `+` is a chord, `!0,Event` takes the same column of an
//! event of context 0.
//!
//! `ControlMap_Custom.txt`, which the game writes beside its executable
//! when the player remaps a key, is not read: its layout is not documented
//! in public.

use std::collections::HashSet;

use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

/// Where the file is in the data.
pub const CONTROLMAP_PATH: &str = "interface/controls/pc/controlmap.txt";

/// The input contexts read here, by their place in the file (the file's own
/// comments name them in order).
pub const GAMEPLAY: usize = 0;
pub const MENU_MODE: usize = 1;
pub const ITEM_MENU: usize = 3;
pub const FAVORITES_MENU: usize = 6;
pub const MAP_MENU: usize = 7;
pub const BOOK: usize = 10;
pub const LOCKPICKING: usize = 15;

/// Mouse codes of the file.
pub const MOUSE_LEFT: u16 = 0;
pub const MOUSE_RIGHT: u16 = 1;
pub const MOUSE_MIDDLE: u16 = 2;
pub const WHEEL_UP: u16 = 8;
pub const WHEEL_DOWN: u16 = 9;

/// The code of "unbound".
const UNBOUND: u16 = 0xff;

/// Limits on a file (vanilla: 9 KiB, 18 contexts, at most 45 events in
/// one): beyond them the rest is dropped.
const MAX_FILE: usize = 256 * 1024;
const MAX_CONTEXTS: usize = 64;
const MAX_EVENTS: usize = 256;
const MAX_ALTERNATIVES: usize = 16;
const MAX_CHORD: usize = 4;
const MAX_NAME: usize = 64;

/// Which device a code is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Keyboard,
    Mouse,
}

/// The codes pressed together: the last one triggers, the others are held.
pub type Chord = Vec<u16>;

/// One event's bindings in one context (the gamepad column is kept for the
/// day a gamepad is read).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Binding {
    pub event: String,
    pub keyboard: Vec<Chord>,
    pub mouse: Vec<Chord>,
    pub gamepad: Vec<Chord>,
    /// Keyboard, mouse, gamepad.
    pub remappable: [bool; 3],
    pub group: u32,
}

impl Binding {
    pub fn chords(&self, device: Device) -> &[Chord] {
        match device {
            Device::Keyboard => &self.keyboard,
            Device::Mouse => &self.mouse,
        }
    }
}

/// The bindings of every input context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlMap {
    pub contexts: Vec<Vec<Binding>>,
}

/// One alternative of a field before its references are resolved.
enum Alt {
    Codes(Chord),
    /// `!N,Event`.
    Ref(usize, String),
}

fn parse_code(s: &str) -> Option<u16> {
    let s = s.trim();
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    u16::from_str_radix(hex, 16).ok()
}

fn parse_field(field: &str) -> Vec<Alt> {
    let mut out = Vec::new();
    let mut tokens = field.split(',').map(str::trim);
    while let Some(t) = tokens.next() {
        if out.len() >= MAX_ALTERNATIVES {
            break;
        }
        if let Some(context) = t.strip_prefix('!') {
            let event = tokens.next().unwrap_or_default();
            if let Ok(c) = context.parse::<usize>()
                && !event.is_empty()
                && event.len() <= MAX_NAME
            {
                out.push(Alt::Ref(c, event.to_owned()));
            }
            continue;
        }
        let chord: Option<Chord> = t.split('+').map(parse_code).collect();
        if let Some(chord) = chord
            && chord.len() <= MAX_CHORD
            && chord.iter().all(|&c| c != UNBOUND)
        {
            out.push(Alt::Codes(chord));
        }
    }
    out
}

impl ControlMap {
    /// The text of a `controlmap.txt`. Lines that cannot be read are
    /// skipped.
    pub fn parse(text: &str) -> ControlMap {
        let mut end = text.len().min(MAX_FILE);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let text = text[..end].trim_start_matches('\u{feff}');
        type Line = (String, [Vec<Alt>; 3], [bool; 3], u32);
        let mut contexts: Vec<Vec<Line>> = Vec::new();
        let mut current: Vec<Line> = Vec::new();
        for line in text.lines() {
            if line.trim().is_empty() {
                if !current.is_empty() && contexts.len() < MAX_CONTEXTS {
                    contexts.push(std::mem::take(&mut current));
                }
                continue;
            }
            let line = line.split("//").next().unwrap_or_default();
            let mut fields = line.split('\t').map(str::trim).filter(|f| !f.is_empty());
            let (Some(name), Some(keyboard), Some(mouse), Some(gamepad)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if name.len() > MAX_NAME || current.len() >= MAX_EVENTS {
                continue;
            }
            let mut remappable = [false; 3];
            for flag in &mut remappable {
                *flag = fields.next() == Some("1");
            }
            let group = fields
                .next()
                .and_then(|m| m.strip_prefix("0x"))
                .and_then(|m| u32::from_str_radix(m, 16).ok())
                .unwrap_or(0);
            current.push((
                name.to_owned(),
                [
                    parse_field(keyboard),
                    parse_field(mouse),
                    parse_field(gamepad),
                ],
                remappable,
                group,
            ));
        }
        if !current.is_empty() && contexts.len() < MAX_CONTEXTS {
            contexts.push(current);
        }
        // `!0,Event`: the same column of an event of the first context
        // (only its own codes: references do not chain).
        let own = |column: usize, event: &str| -> Vec<Chord> {
            contexts
                .first()
                .and_then(|c| c.iter().find(|l| l.0 == event))
                .map(|l| {
                    l.1[column]
                        .iter()
                        .filter_map(|a| match a {
                            Alt::Codes(c) => Some(c.clone()),
                            Alt::Ref(..) => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let resolve = |column: usize, alts: &[Alt]| -> Vec<Chord> {
            let mut out: Vec<Chord> = Vec::new();
            for a in alts {
                match a {
                    Alt::Codes(c) => out.push(c.clone()),
                    Alt::Ref(GAMEPLAY, event) => out.extend(own(column, event)),
                    Alt::Ref(..) => {}
                }
                out.truncate(MAX_ALTERNATIVES);
            }
            out
        };
        ControlMap {
            contexts: contexts
                .iter()
                .map(|c| {
                    c.iter()
                        .map(|(event, fields, remappable, group)| Binding {
                            event: event.clone(),
                            keyboard: resolve(0, &fields[0]),
                            mouse: resolve(1, &fields[1]),
                            gamepad: resolve(2, &fields[2]),
                            remappable: *remappable,
                            group: *group,
                        })
                        .collect()
                })
                .collect(),
        }
    }

    /// The file through the VFS. Missing, not text's size, or with no
    /// gameplay binding: the built-in defaults. A context the file does
    /// not reach (cut short) is the defaults' too.
    pub fn load(vfs: &Vfs) -> ControlMap {
        let bytes = match vfs.read(CONTROLMAP_PATH) {
            Ok(b) if b.len() <= MAX_FILE => b,
            Ok(b) => {
                eprintln!("controls: {CONTROLMAP_PATH} is {} bytes; defaults", b.len());
                return ControlMap::default();
            }
            Err(e) => {
                eprintln!("controls: no {CONTROLMAP_PATH} ({e}); defaults");
                return ControlMap::default();
            }
        };
        ControlMap::parse(&String::from_utf8_lossy(&bytes)).or_defaults()
    }

    /// This map with what it lacks taken from the defaults (see
    /// [`ControlMap::load`]).
    pub fn or_defaults(mut self) -> ControlMap {
        let defaults = ControlMap::default();
        let bound = self.contexts.first().is_some_and(|c| {
            c.iter()
                .any(|b| !b.keyboard.is_empty() || !b.mouse.is_empty())
        });
        if !bound {
            eprintln!("controls: {CONTROLMAP_PATH} binds nothing in the game; defaults");
            return defaults;
        }
        let have = self.contexts.len();
        self.contexts
            .extend(defaults.contexts.into_iter().skip(have));
        self
    }

    /// The bindings of one context.
    pub fn context(&self, context: usize) -> &[Binding] {
        self.contexts.get(context).map_or(&[], Vec::as_slice)
    }

    /// The event `code` triggers in `context` with `held` also down: the
    /// longest chord that is all pressed, the file's first among equals.
    pub fn event(
        &self,
        context: usize,
        device: Device,
        code: u16,
        held: &HashSet<u16>,
    ) -> Option<&str> {
        let mut best: Option<(usize, &str)> = None;
        for b in self.context(context) {
            for chord in b.chords(device) {
                let Some((&last, others)) = chord.split_last() else {
                    continue;
                };
                if last == code
                    && others.iter().all(|c| held.contains(c))
                    && best.is_none_or(|(n, _)| chord.len() > n)
                {
                    best = Some((chord.len(), &b.event));
                }
            }
        }
        best.map(|(_, e)| e)
    }

    /// Whether `code` alone is one of `event`'s bindings in `context`.
    pub fn binds(&self, context: usize, device: Device, code: u16, event: &str) -> bool {
        self.context(context)
            .iter()
            .filter(|b| b.event == event)
            .any(|b| b.chords(device).iter().any(|c| c[..] == [code]))
    }
}

/// An event of the defaults: its name, keyboard and mouse codes.
type Default_ = (&'static str, &'static [u16], &'static [u16]);

/// The default keys (UESP "Skyrim:Controls"), as the game binds them.
const DEFAULT_GAMEPLAY: &[Default_] = &[
    ("Console", &[0x29, 0x94], &[]),
    ("Forward", &[0x11], &[]),
    ("Back", &[0x1f], &[]),
    ("Strafe Left", &[0x1e], &[]),
    ("Strafe Right", &[0x20], &[]),
    ("Left Attack/Block", &[], &[MOUSE_RIGHT]),
    ("Right Attack/Block", &[], &[MOUSE_LEFT]),
    ("Activate", &[0x12], &[]),
    ("Ready Weapon", &[0x13], &[]),
    ("Tween Menu", &[0x0f], &[]),
    ("Toggle POV", &[0x21], &[]),
    ("Zoom Out", &[], &[WHEEL_DOWN]),
    ("Zoom In", &[], &[WHEEL_UP]),
    ("Jump", &[0x39], &[]),
    ("Sprint", &[0x38], &[]),
    ("Shout", &[0x2c], &[]),
    ("Sneak", &[0x1d], &[]),
    ("Run", &[0x2a], &[]),
    ("Toggle Always Run", &[0x3a], &[]),
    ("Auto-Move", &[0x2e], &[]),
    ("Favorites", &[0x10], &[]),
    ("Hotkey1", &[0x02, 0x4f], &[]),
    ("Hotkey2", &[0x03, 0x50], &[]),
    ("Hotkey3", &[0x04, 0x51], &[]),
    ("Hotkey4", &[0x05, 0x4b], &[]),
    ("Hotkey5", &[0x06, 0x4c], &[]),
    ("Hotkey6", &[0x07, 0x4d], &[]),
    ("Hotkey7", &[0x08, 0x47], &[]),
    ("Hotkey8", &[0x09, 0x48], &[]),
    ("Quicksave", &[0x3f], &[]),
    ("Quickload", &[0x43], &[]),
    ("Wait", &[0x14], &[]),
    ("Journal", &[0x24], &[]),
    ("Pause", &[0x01], &[]),
    ("Quick Inventory", &[0x17], &[]),
    ("Quick Magic", &[0x19], &[]),
    ("Quick Stats", &[0x35], &[]),
    ("Quick Map", &[0x32], &[]),
];

/// What the menus take: Accept is Activate's key, Cancel the tween menu's
/// and pause's, the directions the movement keys'.
const DEFAULT_MENU: &[Default_] = &[
    ("Accept", &[0x12], &[]),
    ("Cancel", &[0x0f, 0x01], &[]),
    ("Up", &[0x11], &[]),
    ("Down", &[0x1f], &[]),
    ("Left", &[0x1e], &[]),
    ("Right", &[0x20], &[]),
];
const DEFAULT_ITEM_MENU: &[Default_] = &[
    ("LeftEquip", &[], &[MOUSE_RIGHT]),
    ("RightEquip", &[], &[MOUSE_LEFT]),
    ("XButton", &[0x13], &[]),
    ("YButton", &[0x21], &[]),
];
const DEFAULT_FAVORITES_MENU: &[Default_] = &[
    ("Up", &[0x11], &[]),
    ("Down", &[0x1f], &[]),
    ("Accept", &[0x12], &[]),
    ("Cancel", &[0x10, 0x0f, 0x01], &[]),
];
const DEFAULT_BOOK: &[Default_] = &[
    ("PrevPage", &[0xcb, 0x1e], &[MOUSE_LEFT, WHEEL_DOWN]),
    ("NextPage", &[0xcd, 0x20], &[MOUSE_RIGHT, WHEEL_UP]),
];
const DEFAULT_LOCKPICKING: &[Default_] = &[
    (
        "RotateLock",
        &[0x11, 0x1f, 0x1e, 0x20],
        // The same references in the mouse column find no mouse codes.
        &[],
    ),
    ("Cancel", &[0x0f, 0x01], &[]),
];

impl Default for ControlMap {
    fn default() -> ControlMap {
        let mut contexts = vec![Vec::new(); LOCKPICKING + 1];
        for (index, table) in [
            (GAMEPLAY, DEFAULT_GAMEPLAY),
            (MENU_MODE, DEFAULT_MENU),
            (ITEM_MENU, DEFAULT_ITEM_MENU),
            (FAVORITES_MENU, DEFAULT_FAVORITES_MENU),
            (BOOK, DEFAULT_BOOK),
            (LOCKPICKING, DEFAULT_LOCKPICKING),
        ] {
            let chords = |codes: &[u16]| codes.iter().map(|&c| vec![c]).collect();
            contexts[index] = table
                .iter()
                .map(|&(event, keyboard, mouse)| Binding {
                    event: event.to_owned(),
                    keyboard: chords(keyboard),
                    mouse: chords(mouse),
                    ..Binding::default()
                })
                .collect();
        }
        ControlMap { contexts }
    }
}

/// The character a key press typed, of the system's `text` for it. `base`
/// is what the key types alone, and `accent` a dead key that opened or shut
/// the console and has composed with nothing since: it types nothing, so it
/// is taken off again, whether the system left it before the character or
/// made one of the two.
pub fn typed_char(text: &str, base: Option<char>, accent: Option<char>) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    let Some(accent) = accent else {
        return Some(first);
    };
    if first == accent {
        return Some(chars.next().unwrap_or(first));
    }
    match base {
        Some(b) if !first.is_ascii() && b.is_ascii_alphabetic() => Some(if first.is_uppercase() {
            b.to_ascii_uppercase()
        } else {
            b
        }),
        _ => Some(first),
    }
}

/// The DirectInput scan code (`DIK_*`, Microsoft's `dinput.h`) of a key.
pub fn scan_code(key: KeyCode) -> Option<u16> {
    use KeyCode as K;
    Some(match key {
        K::Escape => 0x01,
        K::Digit1 => 0x02,
        K::Digit2 => 0x03,
        K::Digit3 => 0x04,
        K::Digit4 => 0x05,
        K::Digit5 => 0x06,
        K::Digit6 => 0x07,
        K::Digit7 => 0x08,
        K::Digit8 => 0x09,
        K::Digit9 => 0x0a,
        K::Digit0 => 0x0b,
        K::Minus => 0x0c,
        K::Equal => 0x0d,
        K::Backspace => 0x0e,
        K::Tab => 0x0f,
        K::KeyQ => 0x10,
        K::KeyW => 0x11,
        K::KeyE => 0x12,
        K::KeyR => 0x13,
        K::KeyT => 0x14,
        K::KeyY => 0x15,
        K::KeyU => 0x16,
        K::KeyI => 0x17,
        K::KeyO => 0x18,
        K::KeyP => 0x19,
        K::BracketLeft => 0x1a,
        K::BracketRight => 0x1b,
        K::Enter => 0x1c,
        K::ControlLeft => 0x1d,
        K::KeyA => 0x1e,
        K::KeyS => 0x1f,
        K::KeyD => 0x20,
        K::KeyF => 0x21,
        K::KeyG => 0x22,
        K::KeyH => 0x23,
        K::KeyJ => 0x24,
        K::KeyK => 0x25,
        K::KeyL => 0x26,
        K::Semicolon => 0x27,
        K::Quote => 0x28,
        K::Backquote => 0x29,
        K::ShiftLeft => 0x2a,
        K::Backslash => 0x2b,
        K::KeyZ => 0x2c,
        K::KeyX => 0x2d,
        K::KeyC => 0x2e,
        K::KeyV => 0x2f,
        K::KeyB => 0x30,
        K::KeyN => 0x31,
        K::KeyM => 0x32,
        K::Comma => 0x33,
        K::Period => 0x34,
        K::Slash => 0x35,
        K::ShiftRight => 0x36,
        K::NumpadMultiply => 0x37,
        K::AltLeft => 0x38,
        K::Space => 0x39,
        K::CapsLock => 0x3a,
        K::F1 => 0x3b,
        K::F2 => 0x3c,
        K::F3 => 0x3d,
        K::F4 => 0x3e,
        K::F5 => 0x3f,
        K::F6 => 0x40,
        K::F7 => 0x41,
        K::F8 => 0x42,
        K::F9 => 0x43,
        K::F10 => 0x44,
        K::NumLock => 0x45,
        K::ScrollLock => 0x46,
        K::Numpad7 => 0x47,
        K::Numpad8 => 0x48,
        K::Numpad9 => 0x49,
        K::NumpadSubtract => 0x4a,
        K::Numpad4 => 0x4b,
        K::Numpad5 => 0x4c,
        K::Numpad6 => 0x4d,
        K::NumpadAdd => 0x4e,
        K::Numpad1 => 0x4f,
        K::Numpad2 => 0x50,
        K::Numpad3 => 0x51,
        K::Numpad0 => 0x52,
        K::NumpadDecimal => 0x53,
        K::IntlBackslash => 0x56,
        K::F11 => 0x57,
        K::F12 => 0x58,
        K::NumpadEnter => 0x9c,
        K::ControlRight => 0x9d,
        K::NumpadDivide => 0xb5,
        K::PrintScreen => 0xb7,
        K::AltRight => 0xb8,
        K::Pause => 0xc5,
        K::Home => 0xc7,
        K::ArrowUp => 0xc8,
        K::PageUp => 0xc9,
        K::ArrowLeft => 0xcb,
        K::ArrowRight => 0xcd,
        K::End => 0xcf,
        K::ArrowDown => 0xd0,
        K::PageDown => 0xd1,
        K::Insert => 0xd2,
        K::Delete => 0xd3,
        K::SuperLeft => 0xdb,
        K::SuperRight => 0xdc,
        K::ContextMenu => 0xdd,
        _ => return None,
    })
}

/// `fMouseHeadingSensitivity` of a new install.
const DEFAULT_SENSITIVITY: f32 = 0.0125;

/// Radians a mouse count turns the view at that sensitivity.
/// TODO(unverified): the original's own factor is not published.
const TURN_PER_COUNT: f32 = 0.003;

/// The `[Controls]` settings read from the ini files.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlSettings {
    /// `fMouseHeadingSensitivity`.
    pub sensitivity: f32,
    /// `bInvertYValues`.
    pub invert_y: bool,
    /// `bAlwaysRunByDefault`.
    pub always_run: bool,
    /// `fInitialPowerAttackDelay`: seconds an attack button is held for a
    /// power attack (default 0.3: the STEP INI guide's).
    pub power_attack_delay: f32,
}

impl Default for ControlSettings {
    fn default() -> ControlSettings {
        ControlSettings {
            sensitivity: DEFAULT_SENSITIVITY,
            invert_y: false,
            always_run: true,
            power_attack_delay: 0.3,
        }
    }
}

impl ControlSettings {
    /// The `[Controls]` section of an ini's text; what it does not give,
    /// or gives out of reason, stays the default.
    pub fn from_ini(text: &str) -> ControlSettings {
        let mut s = ControlSettings::default();
        let mut controls = false;
        for line in text.lines() {
            let line = line.split(';').next().unwrap_or_default().trim();
            if let Some(section) = line.strip_prefix('[') {
                controls = section
                    .trim_end_matches(']')
                    .eq_ignore_ascii_case("Controls");
                continue;
            }
            let Some((key, value)) = line.split_once('=').filter(|_| controls) else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let number = value.parse::<f32>().ok().filter(|v| v.is_finite());
            let flag = number.map(|v| v != 0.0);
            if key.eq_ignore_ascii_case("fMouseHeadingSensitivity") {
                if let Some(v) = number.filter(|v| *v > 0.0 && *v <= 1.0) {
                    s.sensitivity = v;
                }
            } else if key.eq_ignore_ascii_case("bInvertYValues") {
                s.invert_y = flag.unwrap_or(s.invert_y);
            } else if key.eq_ignore_ascii_case("bAlwaysRunByDefault") {
                s.always_run = flag.unwrap_or(s.always_run);
            } else if key.eq_ignore_ascii_case("fInitialPowerAttackDelay")
                && let Some(v) = number.filter(|v| (0.0..=10.0).contains(v))
            {
                s.power_attack_delay = v;
            }
        }
        s
    }

    /// The radians a mouse motion turns the view, as yaw and pitch counts.
    pub fn turn(&self, dx: f32, dy: f32) -> (f32, f32, f32) {
        let dy = if self.invert_y { -dy } else { dy };
        (
            dx,
            dy,
            TURN_PER_COUNT * self.sensitivity / DEFAULT_SENSITIVITY,
        )
    }
}

/// Whether the window should hold the pointer: while it has the focus, a
/// game is played and no menu has the input. Lockpicking keeps the mouse
/// for the pick.
pub fn wants_pointer(focused: bool, playing: bool, menu: bool, lockpicking: bool) -> bool {
    focused && playing && (!menu || lockpicking)
}

/// The window's hold of the pointer.
#[derive(Debug, Default)]
pub struct PointerGrab {
    held: bool,
    /// The next motion is dropped: it may carry what the mouse did before
    /// the pointer was taken.
    skip: bool,
    has_failed: bool,
}

impl PointerGrab {
    pub fn held(&self) -> bool {
        self.held
    }

    /// What to do for `want`: take (true) or give back (false) the
    /// pointer, or nothing. The caller reports a grab that failed with
    /// [`PointerGrab::failed`].
    pub fn update(&mut self, want: bool) -> Option<bool> {
        if want == self.held {
            return None;
        }
        self.held = want;
        self.skip = want;
        Some(want)
    }

    /// The window could not take the pointer: asked again later. Returns
    /// whether it is the first time (worth a line in the log).
    pub fn failed(&mut self) -> bool {
        self.held = false;
        !std::mem::replace(&mut self.has_failed, true)
    }

    /// Whether a mouse motion reaches the frame: the mesh viewer takes
    /// all, a game (loading included) only with the pointer held.
    pub fn motion_counts(&mut self, mesh_viewer: bool) -> bool {
        mesh_viewer || self.takes_motion()
    }

    /// Whether a mouse motion moves the view.
    pub fn takes_motion(&mut self) -> bool {
        self.held && !std::mem::take(&mut self.skip)
    }
}

#[cfg(test)]
mod typed_tests {
    use super::typed_char;

    #[test]
    fn the_console_keys_dead_accent_is_taken_off_the_next_character() {
        let grave = Some('`');
        assert_eq!(typed_char("h", Some('h'), grave), Some('h'));
        assert_eq!(typed_char("`h", Some('h'), grave), Some('h'));
        assert_eq!(typed_char("è", Some('e'), grave), Some('e'));
        assert_eq!(typed_char("È", Some('e'), grave), Some('E'));
        assert_eq!(typed_char("è", Some('e'), None), Some('è'));
        assert_eq!(typed_char("é", Some(';'), grave), Some('é'));
        assert_eq!(typed_char("", None, grave), None);
    }
}
