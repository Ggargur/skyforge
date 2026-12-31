//! The command layer of the console (issue #607): a line of text in, text
//! out, over a [`Session`](crate::session::Session). No menu of its own:
//! whoever shows one calls [`Session::console`](crate::session::Session::console).
//!
//! Names and arguments are the original console's (UESP "Skyrim:Console";
//! CK wiki "Category:Console Commands"); `state`, `near`, `frames`, `ai`,
//! `lookat`, `cam`, `slowdisk`, `report` and `strike` are ours. This module reads
//! the line, `session/console.rs` carries it out.

/// Longest line taken.
pub const MAX_LINE: usize = 512;

/// The commands done: names (the first is the one `help` shows), the
/// arguments and one line of help.
pub const COMMANDS: &[(&[&str], &str, &str)] = &[
    (&["help"], "", "the commands"),
    (
        &["state"],
        "",
        "frame, place, player, menu, weather and time",
    ),
    (
        &["near"],
        "[radius] [kind]",
        "references round the player, nearest first",
    ),
    (
        &["report"],
        "[words]",
        "keeps the last minutes of play in a report, with the words",
    ),
    (
        &["frames"],
        "[n|parts [on|off]]",
        "what the last frames cost, by part; parts: the slow ones",
    ),
    (
        &["tgm", "togglegodmode"],
        "",
        "the player takes no harm and spends nothing",
    ),
    (
        &["tcl", "togglecollision"],
        "",
        "the player goes through walls and the air",
    ),
    (
        &["slowdisk"],
        "<seconds>",
        "holds back each exterior cell load, to 60 s; 0 ends it",
    ),
    (
        &["prid", "pickrefbyid"],
        "<ref>",
        "picks the reference later commands act on",
    ),
    (&["getstage"], "<quest>", "the quest's stage"),
    (
        &["sqs", "showqueststages"],
        "<quest>",
        "the quest's stages and which are done",
    ),
    (
        &["sqv", "showquestvars"],
        "<quest>",
        "the variables of the quest's scripts",
    ),
    (&["getpos"], "<x|y|z>", "where the reference stands"),
    (&["getav", "getactorvalue"], "<name>", "an actor value"),
    (
        &["showinventory", "inv"],
        "",
        "what the reference carries and wears",
    ),
    (
        &["additem"],
        "<item> <count>",
        "gives the reference an item",
    ),
    (
        &["equipitem"],
        "<item>",
        "the actor wears or holds it, given one if it has none",
    ),
    (&["addspell"], "<spell>", "teaches the actor a spell"),
    (&["setstage"], "<quest> <stage>", "sets the quest's stage"),
    (
        &["coc", "centeroncell"],
        "<cell>",
        "takes the player to a cell",
    ),
    (
        &["moveto"],
        "<ref> [x y z]",
        "takes the player to a reference",
    ),
    (
        &["setav", "setactorvalue"],
        "<name> <value>",
        "sets an actor value's base",
    ),
    (&["kill", "killactor"], "", "kills the actor"),
    (&["stagger"], "", "the actor reels, as from a power attack"),
    (
        &["resurrect", "resurrectactor"],
        "",
        "brings the actor back",
    ),
    (&["unlock"], "", "unlocks the door or container"),
    (
        &["ai"],
        "<ref>",
        "what somebody is doing: package, way, scene, clips",
    ),
    (
        &["killmove"],
        "<victim> [pa_event] [path]",
        "player.killmove, or <attacker>.killmove: starts one",
    ),
    (
        &["strike"],
        "<ref> <weapon or spell>",
        "a killing blow, from the player or <attacker>.strike",
    ),
    (
        &["set"],
        "<global> to <value>",
        "sets a global: gamehour, timescale, ...",
    ),
    (
        &["setangle"],
        "<x|z> <degrees>",
        "turns the player: x up and down, z compass",
    ),
    (
        &["lookat"],
        "<ref>",
        "turns the player's crosshair to a reference",
    ),
    (
        &["activate"],
        "[activator]",
        "the reference is activated, by the player if none",
    ),
    (
        &["tfc", "toggleflycam"],
        "[1]",
        "frees the camera from the player (1: stops the world)",
    ),
    (
        &["cam"],
        "[<x y z> <yaw> <pitch> | <ref> face]",
        "puts the free camera there",
    ),
    (
        &["fw", "forceweather"],
        "<weather> [1]",
        "shows a weather at once (1: it stays)",
    ),
];

/// Commands the original has that are not done here.
pub const NOT_DONE: &[&str] = &[
    "tim",
    "tai",
    "tcai",
    "tdetect",
    "tm",
    "setpos",
    "forceav",
    "modav",
    "removeitem",
    "addperk",
    "addshout",
    "teachword",
    "placeatme",
    "enable",
    "disable",
    "lock",
    "movetoqt",
    "fasttravel",
    "getstagedone",
    "completequest",
    "resetquest",
    "startquest",
    "stopquest",
];

/// A line taken apart.
#[derive(Debug, PartialEq)]
pub struct Line {
    /// The reference before the dot: `player` or a form id.
    pub target: Option<String>,
    /// Lowercase.
    pub command: String,
    pub args: Vec<String>,
}

/// Words apart at spaces and commas; double quotes keep them together.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut word, mut quoted) = (String::new(), false);
    for c in line.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && (c.is_whitespace() || c == ',') {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// The line's parts; `None` for an empty one.
pub fn parse(line: &str) -> Option<Line> {
    let mut words = words(line).into_iter();
    let first = words.next()?;
    let (target, command) = match first.split_once('.') {
        Some((t, c)) => (Some(t.to_owned()), c),
        None => (None, first.as_str()),
    };
    Some(Line {
        target,
        command: command.to_ascii_lowercase(),
        args: words.collect(),
    })
}

/// A form id as typed: hex, the leading zeros left out or not.
pub fn form_number(word: &str) -> Option<u32> {
    let hex = !word.is_empty() && word.len() <= 8 && word.bytes().all(|b| b.is_ascii_hexdigit());
    hex.then(|| u32::from_str_radix(word, 16).ok()).flatten()
}

/// The text of `help`.
pub fn help() -> String {
    COMMANDS
        .iter()
        .map(|(names, args, text)| {
            let usage = format!("{} {args}", names.join("/"));
            format!("{:<36} {text}", usage.trim_end())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_a_target_a_command_and_arguments() {
        let l = parse("  Player.SetAV carryweight, 1000 ").expect("a line");
        assert_eq!(l.target.as_deref(), Some("Player"));
        assert_eq!(l.command, "setav");
        assert_eq!(l.args, ["carryweight", "1000"]);
        let l = parse("\"000A2C94\".getpos x").expect("a line");
        assert_eq!(l.target.as_deref(), Some("000A2C94"));
        let l = parse("help \"elven sword\"").expect("a line");
        assert_eq!((l.target, l.args), (None, vec!["elven sword".to_owned()]));
        assert_eq!(parse(" \t\"\" "), None);
    }

    #[test]
    fn form_numbers_are_hex_of_at_most_eight_digits() {
        assert_eq!(form_number("f"), Some(15));
        assert_eq!(form_number("000A2C94"), Some(0x000A_2C94));
        for bad in ["", "-1", "+1", "1ffffffff", "MQ101"] {
            assert_eq!(form_number(bad), None, "{bad}");
        }
    }
}
