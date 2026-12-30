//! `report <folder>`: a playtest report of the game read as text
//! (docs/testing.md, "Playtest reports"). No game is needed. The folder is
//! a file from outside like any other: what is read is bounded, and no
//! control character of it reaches the terminal.

use std::io::{Read, Write};
use std::path::Path;

use anyhow::{Context, Result};

/// The most read of one of its files.
const MAX_READ: u64 = 8 << 20;
/// Seconds before the report printed line by line.
const LAST: f64 = 60.0;
/// The most lines of stages and activations printed, the last ones.
const DONE: usize = 200;

/// `file` of `folder`, empty where there is none.
fn read(folder: &Path, file: &str) -> Result<String> {
    let path = folder.join(file);
    // A pipe or a device in the folder is not waited for.
    if !std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
        return Ok(String::new());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|f| f.take(MAX_READ).read_to_end(&mut bytes))
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes)
        .chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .collect())
}

/// A line of the trace: its seconds before the report, and the rest.
fn timed(line: &str) -> Option<(f64, &str)> {
    let (time, what) = line.split_once(' ')?;
    Some((time.parse().ok().filter(|t: &f64| t.is_finite())?, what))
}

pub fn report(folder: &Path, out: &mut dyn Write) -> Result<()> {
    let trace = read(folder, "trace.txt")?;
    anyhow::ensure!(
        !trace.is_empty(),
        "{} holds no report (no trace.txt)",
        folder.display()
    );
    let size: u64 = std::fs::read_dir(folder)?
        .filter_map(|f| f.ok()?.metadata().ok())
        .fold(0, |sum, m| sum.saturating_add(m.len()));
    let lines: Vec<(f64, &str)> = trace.lines().filter_map(timed).collect();
    let (slow, lines): (Vec<_>, Vec<_>) =
        (lines.into_iter()).partition(|(_, what)| what.starts_with("slow "));
    let words = read(folder, "words.txt")?;
    writeln!(out, "size: {:.1} MiB", size as f64 / f64::from(1 << 20))?;
    match words.trim() {
        "" => writeln!(out, "words: none")?,
        words => writeln!(out, "words: {words}")?,
    }
    for start in ["report made in ", "at "] {
        if let Some((_, what)) = lines.iter().rev().find(|l| l.1.starts_with(start)) {
            writeln!(out, "{what}")?;
        }
    }
    let kept = lines.first().map_or(0.0, |l| -l.0);
    writeln!(out, "kept: {kept:.0} s of play")?;
    writeln!(out, "\nthe last {LAST:.0} s:")?;
    for (time, what) in lines.iter().filter(|l| l.0 >= -LAST) {
        writeln!(out, "{time:7.1} {what}")?;
    }
    writeln!(out, "\nslowest frames:")?;
    for (time, what) in slow {
        writeln!(out, "{time:7.1} {what}")?;
    }
    writeln!(out, "\nstages and activations:")?;
    let done: Vec<_> = lines
        .iter()
        .filter(|l| l.1.starts_with("stage ") || l.1.starts_with("activate "))
        .collect();
    for (time, what) in done.iter().skip(done.len().saturating_sub(DONE)) {
        writeln!(out, "{time:7.1} {what}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_told_in_text_and_a_hostile_one_does_no_harm() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut said = Vec::new();
        assert!(report(dir.path(), &mut said).is_err(), "no trace");
        let trace = "-200.0 stage MQ101 10\n-90.0 at 0 0 0\n-3.0 activate 1: a door\n\
                     NaN at 1\nnonsense\n-2.0 message \u{1b}[2J\n0.0 at 5 6 7\n-1.0 slow 90.0 ms\n";
        std::fs::write(dir.path().join("trace.txt"), trace).expect("trace");
        std::fs::write(dir.path().join("words.txt"), "the door stuck").expect("words");
        report(dir.path(), &mut said).expect("a report");
        let said = String::from_utf8(said).expect("text");
        assert!(said.contains("words: the door stuck"), "{said}");
        assert!(said.contains("at 5 6 7\nkept: 200 s"), "{said}");
        let (_, last) = said.split_once("the last 60 s:").expect("last");
        let (last, slow) = last.split_once("slowest frames:").expect("slow");
        assert!(last.contains("-3.0 activate 1: a door"), "{said}");
        assert!(
            !last.contains("MQ101") && !said.contains('\u{1b}'),
            "{said}"
        );
        assert!(slow.contains("-1.0 slow 90.0 ms"), "{said}");
        assert!(slow.contains("-200.0 stage MQ101 10"), "{said}");
    }
}
