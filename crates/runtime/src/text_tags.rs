//! Text tags: `<Global=Name>`, `<Alias=Name>` and the others that vanilla's
//! dialogue, topic prompts and quest texts hold.
//!
//! The tags are the ones the masters use (counted over every response,
//! prompt and topic text of the five masters): `<Global=...>` (127),
//! `<Alias=...>` (80), `<Alias.ShortName=...>` (99), `<BribeCost>` (55),
//! `<CrimeGold>` (6), `<Alias.Cap=...>` and `<Alias.PronounObj=...>` (one
//! each). The page lists more pronouns than the masters use, and `Cap` on
//! the end of any alias subtag. Tag names are not case sensitive (`<bribecost>`,
//! `<Alias.Shortname=...>` are in the data). The sources are the CK wiki's
//! "Text Replacement" page for the alias and global tags and the data
//! itself for the rest; what the page does not say is marked
//! TODO(unverified) where it is decided.
//!
//! This module only finds the tags and cuts the text; what a tag stands
//! for is the caller's ([`expand`]): a tag it does not know stays in the
//! text as written (the masters also have stage directions in angle
//! brackets, `<Giggling>`, which are not replaced by anything).

/// One tag of a text: its name (the part before `=`, lowercase) and its
/// argument (the part after, as written).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag<'a> {
    pub name: String,
    pub arg: Option<&'a str>,
}

/// Longest tag looked at; a longer `<...>` is text.
const MAX_TAG: usize = 96;
/// Tags replaced in one text at most.
const MAX_TAGS: usize = 64;

/// `text` with every tag `replace` knows (it returns `None` for the
/// others) replaced by what it returns. At most `MAX_TAGS` tags are
/// looked at in a text and a tag is at most `MAX_TAG` bytes: past them
/// the text is kept as written.
pub fn expand(text: &str, replace: &mut dyn FnMut(&Tag<'_>) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut seen = 0;
    while let Some(at) = rest.find('<') {
        let tail = &rest[at + 1..];
        let end = tail
            .find(['>', '<'])
            .filter(|&e| tail.as_bytes()[e] == b'>' && e <= MAX_TAG)
            // A tag starts with its name: `1 < 2 and 3 > 2` is text.
            .filter(|_| tail.starts_with(|c: char| c.is_ascii_alphabetic()));
        let Some(end) = end.filter(|_| seen < MAX_TAGS) else {
            // Not a tag: the bracket is text.
            out.push_str(&rest[..=at]);
            rest = tail;
            continue;
        };
        seen += 1;
        let body = &tail[..end];
        let (name, arg) = match body.split_once('=') {
            Some((n, a)) => (n, Some(a.trim())),
            None => (body, None),
        };
        let tag = Tag {
            name: name.trim().to_ascii_lowercase(),
            arg,
        };
        out.push_str(&rest[..at]);
        match replace(&tag) {
            Some(s) => out.push_str(&s),
            None => out.push_str(&rest[at..at + end + 2]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The openings of Survival Mode's own text: the name the string tables of
/// eight languages write, and the Chinese ones'.
const SURVIVAL: [&str; 2] = ["[SURV=", "[生存模式="];

/// `text` with every `[SURV=words]` (`[生存模式=words]` in Chinese) made
/// `words` while Survival Mode runs and nothing while it does not. The data
/// wraps in it the whole description of seven Survival magic effects (ids in
/// Update.esm, text in its string tables and in ccqdrsse001's), and of no
/// other; Skyrim VR, which has no Survival Mode, is reported to show the tag
/// raw
/// (nexusmods.com/skyrimspecialedition/mods/177398, a web search's
/// excerpt: the site refuses the fetch). TODO(unverified): the rule itself,
/// which no public source states.
///
/// Brackets inside pair up; a tag nothing closes stays as written.
pub fn survival(text: &str, running: bool) -> String {
    if !text.contains('[') {
        return text.to_owned();
    }
    // The tags' opening and closing brackets, by their place.
    let mut open = Vec::new();
    let mut tags = Vec::new();
    for (i, b) in text.bytes().enumerate() {
        if b == b'[' {
            let head = SURVIVAL.iter().find(|name| {
                let at = text.as_bytes().get(i..i + name.len());
                at.is_some_and(|h| h.eq_ignore_ascii_case(name.as_bytes()))
            });
            open.push((i, head.map(|name| name.len())));
        } else if b == b']'
            && let Some((start, Some(head))) = open.pop()
        {
            tags.push((start, head, i + 1));
        }
    }
    // What goes: each tag whole, or only what wraps its words.
    let mut cuts = Vec::new();
    for (start, head, end) in tags {
        if running {
            cuts.extend([(start, start + head), (end - 1, end)]);
        } else {
            cuts.push((start, end));
        }
    }
    cuts.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in cuts {
        // A tag inside one that is gone went with it.
        if start < at {
            continue;
        }
        out.push_str(&text[at..start]);
        at = end;
        // No double space where words went.
        if !running && (out.is_empty() || out.ends_with(' ')) && text[at..].starts_with(' ') {
            at += 1;
        }
    }
    out.push_str(&text[at..]);
    if !running && at == text.len() {
        out.truncate(out.trim_end().len());
    }
    out
}

/// A pronoun form of an actor: `<Alias.PronounObj=...>` and its siblings
/// (CK wiki "Text Replacement").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pronoun {
    /// he, she, it.
    Subject,
    /// him, her, it.
    Object,
    /// his, hers, its.
    Possessive,
    /// his, her, its.
    PossessiveObject,
    /// himself, herself, itself: reflexive and intensive.
    SelfForm,
}

impl Pronoun {
    /// The form named by the tag's name after `alias.`, if it is one.
    pub fn of_tag(part: &str) -> Option<Pronoun> {
        Some(match part {
            "pronoun" => Pronoun::Subject,
            "pronounobj" => Pronoun::Object,
            "pronounpos" => Pronoun::Possessive,
            "pronounposobj" => Pronoun::PossessiveObject,
            "pronounref" | "pronounint" => Pronoun::SelfForm,
            _ => return None,
        })
    }

    /// The word for a male, female or neuter referent (`None`: not a
    /// person).
    pub fn word(self, female: Option<bool>) -> &'static str {
        match (self, female) {
            (Pronoun::Subject, Some(false)) => "he",
            (Pronoun::Subject, Some(true)) => "she",
            (Pronoun::Object, Some(false)) => "him",
            (Pronoun::Object | Pronoun::PossessiveObject, Some(true)) => "her",
            (Pronoun::Possessive, Some(true)) => "hers",
            (Pronoun::Possessive | Pronoun::PossessiveObject, Some(false)) => "his",
            (Pronoun::SelfForm, Some(false)) => "himself",
            (Pronoun::SelfForm, Some(true)) => "herself",
            (Pronoun::Subject | Pronoun::Object, None) => "it",
            (Pronoun::Possessive | Pronoun::PossessiveObject, None) => "its",
            (Pronoun::SelfForm, None) => "itself",
        }
    }
}

/// `s` with its first letter in capitals (`<Alias.Cap=...>`, or `Cap` on
/// the end of another subtag: CK wiki "Text Replacement").
pub fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str) -> String {
        expand(text, &mut |t| {
            Some(format!("[{}|{}]", t.name, t.arg.unwrap_or("-")))
        })
    }

    #[test]
    fn survival_text_shows_only_while_the_mode_runs() {
        // The shape of Alto Wine's card: a plain effect, then the mode's.
        let text = "Restores <mag>. [SURV=Restore <2> points of Hunger.]";
        assert_eq!(
            survival(text, true),
            "Restores <mag>. Restore <2> points of Hunger."
        );
        assert_eq!(survival(text, false), "Restores <mag>.");
        assert_eq!(survival("[SURV=x]", false), "");
        assert_eq!(survival("a [SURV=x] b", false), "a b");
        assert_eq!(survival("[surv=x] b", false), "b");
        assert_eq!(survival("[SURV=a [HIDDEN] b] c", true), "a [HIDDEN] b c");
        assert_eq!(survival("[SURV=a [SURV=b] c] d", false), "d");
        assert_eq!(survival("[SURV=a [SURV=b] c] d", true), "a b c d");
        // The Chinese tables' name of the tag.
        assert_eq!(survival("一。[生存模式=二]", true), "一。二");
        assert_eq!(survival("一。[生存模式=二]", false), "一。");
        for plain in ["[HIDDEN]", "] [SURV= é", "[SURV", "[pagebreak]", "é[é"] {
            assert_eq!(survival(plain, false), plain);
        }
        // Many unclosed tags: one pass, kept as written.
        let many = "[SURV=".repeat(100_000);
        assert_eq!(survival(&many, false), many);
    }

    #[test]
    fn tags_are_found_with_their_names_lowercased_and_their_arguments_kept() {
        assert_eq!(all("a <Global=X> b"), "a [global|X] b");
        assert_eq!(all("<Alias.ShortName=Jarl>'s"), "[alias.shortname|Jarl]'s");
        assert_eq!(all("<BribeCost> gold"), "[bribecost|-] gold");
        assert_eq!(all("<Alias.Shortname= Jarl >"), "[alias.shortname|Jarl]");
    }

    #[test]
    fn a_tag_the_caller_does_not_know_stays_as_written() {
        let t = expand("<Giggling> hello <Global=Nope>", &mut |t| {
            (t.name == "global").then(|| "7".to_owned())
        });
        assert_eq!(t, "<Giggling> hello 7");
    }

    #[test]
    fn brackets_that_are_not_tags_are_text() {
        assert_eq!(all("1 < 2 and 3 > 2"), "1 < 2 and 3 > 2");
        assert_eq!(all("a < <Global=X>"), "a < [global|X]");
        assert_eq!(all("open <Global=X"), "open <Global=X");
        assert_eq!(all(""), "");
        // A tag too long to be one is text.
        let long = format!("<{}>", "a".repeat(MAX_TAG + 5));
        assert_eq!(all(&long), long);
    }

    #[test]
    fn a_text_of_many_tags_is_expanded_up_to_the_limit() {
        let text = "<Global=X>".repeat(MAX_TAGS + 3);
        let out = all(&text);
        assert_eq!(out.matches("[global|X]").count(), MAX_TAGS);
        assert_eq!(out.matches("<Global=X>").count(), 3);
    }

    #[test]
    fn multibyte_text_around_tags_is_kept() {
        assert_eq!(all("é<Global=X>ü"), "é[global|X]ü");
    }

    #[test]
    fn pronouns_follow_the_referent() {
        use Pronoun::*;
        assert_eq!(Object.word(Some(false)), "him");
        assert_eq!(Object.word(Some(true)), "her");
        assert_eq!(Object.word(None), "it");
        assert_eq!(Subject.word(Some(true)), "she");
        assert_eq!(Possessive.word(None), "its");
        assert_eq!(Possessive.word(Some(true)), "hers");
        assert_eq!(PossessiveObject.word(Some(true)), "her");
        assert_eq!(SelfForm.word(None), "itself");
        assert_eq!(Pronoun::of_tag("pronounobj"), Some(Object));
        assert_eq!(Pronoun::of_tag("cap"), None);
    }

    #[test]
    fn capitalising_handles_empty_and_unicode() {
        assert_eq!(capitalise("the hold"), "The hold");
        assert_eq!(capitalise(""), "");
        assert_eq!(capitalise("élan"), "Élan");
    }
}
