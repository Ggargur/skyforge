//! `replay`: a playtest report played again in the viewer
//! (docs/testing.md, "Playtest reports").

use std::path::Path;

/// The viewer's flags that say what game it is, with how many words follow
/// each. The rest of a report's (paths cut to a file's name, gifts and acts
/// the base save already holds) are left out.
const CARRIED: [(&str, usize); 12] = [
    ("--cell", 1),
    ("--worldspace", 1),
    ("--at", 2),
    ("--time-scale", 1),
    ("--grids-to-load", 1),
    ("--no-ui", 0),
    ("--no-modded-menus", 0),
    ("--no-grass", 0),
    ("--no-lod", 0),
    ("--no-image-space", 0),
    ("--linear-lighting", 0),
    ("--fly", 0),
];

/// The flags of `options.txt` the viewer is started with again, then the
/// `given` ones, which take the place of a recorded one of the same name.
pub(crate) fn flags(options: &str, given: &[String]) -> Vec<String> {
    let recorded = options.lines().find_map(|l| l.strip_prefix("flags "));
    let mut words = recorded.unwrap_or("").split_whitespace();
    let named = |flag: &str| {
        given
            .iter()
            .any(|g| g.split('=').next().is_some_and(|g| g == flag))
    };
    let mut out = Vec::new();
    while let Some(word) = words.next() {
        let (flag, joined) = match word.split_once('=') {
            Some((f, v)) => (f, Some(v)),
            None => (word, None),
        };
        let Some(&(_, count)) = CARRIED.iter().find(|c| c.0 == flag) else {
            continue;
        };
        let count = count.saturating_sub(usize::from(joined.is_some()));
        let values: Vec<&str> = words.by_ref().take(count).collect();
        if !named(flag) {
            out.push(word.to_owned());
            out.extend(values.into_iter().map(str::to_owned));
        }
    }
    out.extend_from_slice(given);
    out
}

/// The viewer's flags for the replay of the report in `folder`.
pub(crate) fn viewer_flags(
    folder: &Path,
    correct: bool,
    given: &[String],
) -> anyhow::Result<Vec<String>> {
    use anyhow::Context as _;
    let folder = std::path::absolute(folder)?;
    let options = folder.join("options.txt");
    let options = std::fs::read_to_string(&options)
        .with_context(|| format!("reading {}", options.display()))?;
    let mut out = flags(&options, given);
    out.push("--replay".into());
    out.push(
        folder
            .to_str()
            .context("the folder's name is not text")?
            .into(),
    );
    if correct {
        out.push("--replay-correct".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flags_of_the_game_are_carried_and_given_ones_take_their_place() {
        let options = "flags --data Data --cell WhiterunBanneredMare --give f:1 \
                       --at 4 -5 --no-lod --save-dir=saves --worldspace=Tamriel\nskyforge 0\n";
        let given = |g: &[&str]| g.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            flags(options, &given(&["--data", "/d"])),
            given(&[
                "--cell",
                "WhiterunBanneredMare",
                "--at",
                "4",
                "-5",
                "--no-lod",
                "--worldspace=Tamriel",
                "--data",
                "/d",
            ])
        );
        assert_eq!(
            flags("flags --cell A --worldspace B", &given(&["--cell=C"])),
            given(&["--worldspace", "B", "--cell=C"])
        );
        assert_eq!(flags("", &[]), Vec::<String>::new());
    }
}
