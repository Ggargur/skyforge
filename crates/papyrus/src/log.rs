//! Log sink for VM errors and warnings.
//!
//! Entries render in the shape of the original's `Papyrus.0.log` (minus the
//! timestamp, which would break determinism; stack lines start with a tab):
//!
//! ```text
//! error: Cannot call Foo() on a None object, aborting function call
//! stack:
//!     [Actor < (00000014)>].MyScript.MyFunc() - "MyScript.psc" Line 12
//! ```

use std::sync::{Arc, Mutex};

/// Severity of a log entry, printed like the original's prefixes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// One log entry: a message and the script call stack (innermost first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub severity: Severity,
    pub message: String,
    pub stack: Vec<String>,
}

impl LogEntry {
    /// Papyrus.0.log-style text (no timestamp).
    pub fn render(&self) -> String {
        let prefix = match self.severity {
            Severity::Info => "",
            Severity::Warning => "warning: ",
            Severity::Error => "error: ",
        };
        let mut s = format!("{prefix}{}", self.message);
        if !self.stack.is_empty() {
            s.push_str("\nstack:");
            for f in &self.stack {
                s.push_str("\n\t");
                s.push_str(f);
            }
        }
        s
    }
}

/// Where the VM writes its log.
pub trait VmLog: Send {
    fn log(&mut self, entry: LogEntry);
}

/// Discards everything.
#[derive(Clone, Copy, Debug, Default)]
pub struct NullLog;

impl VmLog for NullLog {
    fn log(&mut self, _entry: LogEntry) {}
}

/// In-memory log; clones share the same buffer.
#[derive(Clone, Debug, Default)]
pub struct MemoryLog(Arc<Mutex<Vec<LogEntry>>>);

impl MemoryLog {
    pub fn entries(&self) -> Vec<LogEntry> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// All entries rendered, one after another.
    pub fn text(&self) -> String {
        self.entries()
            .iter()
            .map(LogEntry::render)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl VmLog for MemoryLog {
    fn log(&mut self, entry: LogEntry) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_like_papyrus_log_lines() {
        let mut log = MemoryLog::default();
        log.log(LogEntry {
            severity: Severity::Warning,
            message: "w".into(),
            stack: vec![],
        });
        log.log(LogEntry {
            severity: Severity::Error,
            message: "e".into(),
            stack: vec!["a".into(), "b".into()],
        });
        assert_eq!(log.text(), "warning: w\nerror: e\nstack:\n\ta\n\tb");
        assert_eq!(log.entries().len(), 2);
    }
}
