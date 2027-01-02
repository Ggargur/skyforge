//! Counting what the VM logged.

use std::collections::BTreeMap;

use sky_papyrus::{LogEntry, Severity};

/// Error and warning counts of a VM log, with unbound natives by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogSummary {
    pub errors: usize,
    pub warnings: usize,
    /// `Class.Function` of each unbound native called, with call counts.
    pub unbound_natives: BTreeMap<String, usize>,
    /// Error messages with digits masked, with counts (for triage).
    pub by_message: BTreeMap<String, usize>,
}

/// `Class.Function` from a native frame line
/// (`<object>.Class.Function() - "<native>" Line ?`).
fn native_name(frame: &str) -> Option<String> {
    let head = frame.split("() - \"<native>\"").next()?;
    let mut parts = head.rsplitn(3, '.');
    let f = parts.next()?;
    let c = parts.next()?;
    Some(format!("{c}.{f}"))
}

fn mask_digits(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect()
}

pub fn summarize_log(entries: &[LogEntry]) -> LogSummary {
    let mut s = LogSummary::default();
    for e in entries {
        match e.severity {
            Severity::Error => s.errors += 1,
            Severity::Warning => s.warnings += 1,
            Severity::Info => continue,
        }
        if e.severity != Severity::Error {
            continue;
        }
        if e.message.starts_with("Unbound native function")
            && let Some(n) = e.stack.first().and_then(|f| native_name(f))
        {
            *s.unbound_natives.entry(n).or_default() += 1;
            continue;
        }
        *s.by_message.entry(mask_digits(&e.message)).or_default() += 1;
    }
    s
}
