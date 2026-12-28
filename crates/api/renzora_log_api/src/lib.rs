//! Global console logging, accessible from any crate.
//!
//! Messages are pushed into a lock-free shared buffer and drained each frame
//! by the editor console panel (or any other consumer).
//!
//! Plugins and Rust scripts reach this at `renzora::console_log`, the path it
//! had when it lived in the contract's bottom crate; engine crates depend on
//! this layer directly, so an edit elsewhere in the contract does not rebuild
//! the crates that only log.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Default cap on retained log entries. Kept deliberately small: the editor
/// console panel spawns one UI row per entry, so a large backlog adds per-frame
/// layout/render work and drops frames. Users can raise it in
/// Settings → Developer → Console Log Limit.
pub const DEFAULT_MAX_LOG_ENTRIES: usize = 100;

/// Live cap, seeded to [`DEFAULT_MAX_LOG_ENTRIES`] and overridable at runtime
/// from the editor setting (see [`set_max_log_entries`]). Atomic because
/// [`SharedLogBuffer::push`] is called from any thread and must read the cap
/// without taking a lock.
static MAX_LOG_ENTRIES: AtomicUsize = AtomicUsize::new(DEFAULT_MAX_LOG_ENTRIES);

/// The current retained-entry cap.
pub fn max_log_entries() -> usize {
    MAX_LOG_ENTRIES.load(Ordering::Relaxed)
}

/// Set the retained-entry cap (floored at 1). Called by the editor when the
/// Console Log Limit setting loads or changes; the smaller buffer takes effect
/// on the next push (existing entries above the new cap trim as fresh logs
/// arrive).
pub fn set_max_log_entries(limit: usize) {
    MAX_LOG_ENTRIES.store(limit.max(1), Ordering::Relaxed);
}

/// Log level for console messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl LogLevel {
    pub fn icon(&self) -> &'static str {
        match self {
            LogLevel::Info => "\u{f129}",
            LogLevel::Success => "\u{f00c}",
            LogLevel::Warning => "\u{f071}",
            LogLevel::Error => "\u{f00d}",
        }
    }

    pub fn color(&self) -> [u8; 3] {
        match self {
            LogLevel::Info => [140, 180, 220],
            LogLevel::Success => [100, 200, 120],
            LogLevel::Warning => [230, 180, 80],
            LogLevel::Error => [220, 80, 80],
        }
    }
}

/// A single log entry.
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub level: LogLevel,
    pub message: String,
    pub timestamp: f64,
    pub frame: u64,
    pub category: String,
    /// How many consecutive identical entries this represents. Repeated lines
    /// (same level/category/message) collapse into a single entry with this
    /// bumped (as Chrome's devtools do), so a per-frame log can't flood the
    /// buffer or stall the frame. `timestamp`/`frame` track the latest hit.
    pub count: u32,
}

/// Thread-safe shared log buffer.
#[derive(Clone, Default)]
pub struct SharedLogBuffer(pub Arc<Mutex<VecDeque<LogEntry>>>);

impl SharedLogBuffer {
    pub fn push(&self, entry: LogEntry) {
        if let Ok(mut buffer) = self.0.lock() {
            // Coalesce a run of identical lines into one entry with a count,
            // so repeated/per-frame logs increment a badge instead of growing
            // the buffer (and the panel) unboundedly.
            if let Some(last) = buffer.back_mut() {
                if last.level == entry.level
                    && last.category == entry.category
                    && last.message == entry.message
                {
                    last.count = last.count.saturating_add(1);
                    last.timestamp = entry.timestamp;
                    last.frame = entry.frame;
                    return;
                }
            }
            buffer.push_back(entry);
            let cap = max_log_entries();
            while buffer.len() > cap {
                buffer.pop_front();
            }
        }
    }
}

/// Global log buffer singleton.
///
/// A **handoff queue**, not the log. The Console panel drains it empty every
/// frame (`ConsoleState::drain_shared_buffer`), so anything that reads it
/// outside that drain sees nothing, always. Read [`log_history`] instead.
static GLOBAL_LOG_BUFFER: OnceLock<SharedLogBuffer> = OnceLock::new();

/// Initialize the global log buffer (called once at startup).
pub fn init_global_log_buffer() -> SharedLogBuffer {
    let buffer = SharedLogBuffer::default();
    let _ = GLOBAL_LOG_BUFFER.set(buffer.clone());
    buffer
}

/// Get the global log buffer.
pub fn get_global_log_buffer() -> Option<&'static SharedLogBuffer> {
    GLOBAL_LOG_BUFFER.get()
}

/// What the Console panel is actually showing, readable from anywhere.
///
/// [`GLOBAL_LOG_BUFFER`] cannot answer that question and never could: it is a
/// queue the Console empties on every frame, so by the time any other reader
/// looks it holds nothing. The MCP `read_console` tool read it and reported an
/// empty console for the whole life of the editor, which turned a compile error
/// that *was* being logged, loudly, into a silent one and cost an hour of
/// looking in the wrong place for it.
///
/// So this is the mirror the Console keeps as it ingests: same coalescing and
/// same cap as the panel, populated from the single point every entry passes
/// through, and drained by nobody.
static GLOBAL_LOG_HISTORY: OnceLock<SharedLogBuffer> = OnceLock::new();

/// The console history, created on first use.
///
/// No init call, deliberately. An `init_*` that some builds forget to run is
/// how the buffer above ended up ambiguous, and a reader has no way to tell
/// "nothing was logged" from "nobody initialized me".
pub fn log_history() -> &'static SharedLogBuffer {
    GLOBAL_LOG_HISTORY.get_or_init(SharedLogBuffer::default)
}

/// Mirror an entry into the history. Called by the Console as it ingests.
pub fn record_history(entry: LogEntry) {
    log_history().push(entry);
}

/// Forget the history, when the Console panel is cleared.
pub fn clear_log_history() {
    if let Ok(mut buffer) = log_history().0.lock() {
        buffer.clear();
    }
}

/// The crate names of the Rust scripts loaded in this process, which is also
/// the log target their `info!`/`warn!`/`error!` lines carry (a script's crate
/// is named after its file: `scripts/city_build.rs` logs as `city_build`).
///
/// The Console shows `console_*` lines only, never the engine's own `tracing`
/// output, which would bury it. A script's log line is different: it is the
/// author talking to themselves, and the scripting docs write `info!` in every
/// example. A script running in the editor (a preview script, or one run in
/// edit mode) printed to the terminal and never showed up anywhere the author
/// was looking. The log capture forwards lines whose target is one of these.
static SCRIPT_LOG_TARGETS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

/// Note that a script with this crate name is loaded, so its log lines reach
/// the Console. Called by the script loader; idempotent.
pub fn register_script_log_target(crate_name: &str) {
    let targets = SCRIPT_LOG_TARGETS.get_or_init(Default::default);
    if let Ok(mut t) = targets.lock() {
        if !t.iter().any(|n| n == crate_name) {
            t.push(crate_name.to_string());
        }
    }
}

/// The script a log target belongs to, if it belongs to one: the target's
/// first path segment (`city_build` or `city_build::helpers`) is a loaded
/// script's crate name.
pub fn script_for_log_target(target: &str) -> Option<String> {
    let first = target.split("::").next()?;
    let targets = SCRIPT_LOG_TARGETS.get()?.lock().ok()?;
    targets.iter().find(|n| n.as_str() == first).cloned()
}

/// Set (to anything but `0`) in a process the editor started, so its Console
/// lines reach the editor's Console. See [`encode_echo`].
pub const CONSOLE_ECHO_ENV: &str = "RENZORA_CONSOLE_ECHO";

/// Starts an echoed Console line on stdout. A control character, so no
/// ordinary log line can be mistaken for one.
pub const CONSOLE_ECHO_MARKER: &str = "\u{1e}renzora-console";

static ECHO: OnceLock<bool> = OnceLock::new();

/// Echo this process's Console lines to stdout, for a game the editor cannot
/// hand an environment variable: Android starts an app, not the editor. Call it
/// before anything logs; the answer is settled by the first line.
pub fn enable_console_echo() {
    let _ = ECHO.set(true);
}

/// Whether this process echoes its Console lines to stdout, read once.
fn echo_enabled() -> bool {
    *ECHO.get_or_init(|| std::env::var_os(CONSOLE_ECHO_ENV).is_some_and(|v| v != "0"))
}

/// A Console line as one line of stdout, for the editor to read back with
/// [`decode_echo`].
///
/// A game Play starts is a separate process with no Console of its own: its
/// `console_*` lines went into a buffer nothing there reads, while its
/// `tracing` lines reached the editor through the piped stdout. So a script's
/// `clog_info!` showed in Simulate and vanished in Play. Echoing them over the
/// same pipe, marked, keeps each line's own category and level, which a plain
/// `tracing` line would lose (every one arrives labelled `Runtime`).
///
/// Newlines in the message become U+001F so the entry stays one line, and the
/// fields are tab separated; a tab inside the message survives because the
/// message is the last field.
pub fn encode_echo(level: LogLevel, category: &str, message: &str) -> String {
    let level = match level {
        LogLevel::Info => 'I',
        LogLevel::Success => 'S',
        LogLevel::Warning => 'W',
        LogLevel::Error => 'E',
    };
    let category = category.replace(['\t', '\n', '\r'], " ");
    let message = message.replace("\r\n", "\n").replace('\n', "\u{1f}");
    format!("{CONSOLE_ECHO_MARKER}\t{level}\t{category}\t{message}")
}

/// Read back a line [`encode_echo`] wrote: its level, category and message.
pub fn decode_echo(line: &str) -> Option<(LogLevel, String, String)> {
    let rest = line.strip_prefix(CONSOLE_ECHO_MARKER)?.strip_prefix('\t')?;
    let mut fields = rest.splitn(3, '\t');
    let level = match fields.next()? {
        "I" => LogLevel::Info,
        "S" => LogLevel::Success,
        "W" => LogLevel::Warning,
        "E" => LogLevel::Error,
        _ => return None,
    };
    let category = fields.next()?.to_string();
    let message = fields.next().unwrap_or_default().replace('\u{1f}', "\n");
    Some((level, category, message))
}

/// Log a message to the global console (can be called from anywhere).
pub fn console_log(level: LogLevel, category: &str, message: impl Into<String>) {
    let message = message.into();
    if echo_enabled() {
        println!("{}", encode_echo(level, category, &message));
    }
    if let Some(buffer) = get_global_log_buffer() {
        buffer.push(LogEntry {
            level,
            message,
            timestamp: 0.0,
            frame: 0,
            category: category.to_string(),
            count: 1,
        });
    }
}

/// Convenience: log info.
pub fn console_info(category: &str, message: impl Into<String>) {
    console_log(LogLevel::Info, category, message);
}

/// Convenience: log success.
pub fn console_success(category: &str, message: impl Into<String>) {
    console_log(LogLevel::Success, category, message);
}

/// Convenience: log warning.
pub fn console_warn(category: &str, message: impl Into<String>) {
    console_log(LogLevel::Warning, category, message);
}

/// Convenience: log error.
pub fn console_error(category: &str, message: impl Into<String>) {
    console_log(LogLevel::Error, category, message);
}

// ── Macros ──────────────────────────────────────────────────────────────────

#[macro_export]
macro_rules! clog_info {
    ($cat:expr, $($arg:tt)*) => {
        $crate::console_info($cat, format!($($arg)*))
    };
}

#[macro_export]
macro_rules! clog_success {
    ($cat:expr, $($arg:tt)*) => {
        $crate::console_success($cat, format!($($arg)*))
    };
}

#[macro_export]
macro_rules! clog_warn {
    ($cat:expr, $($arg:tt)*) => {
        $crate::console_warn($cat, format!($($arg)*))
    };
}

#[macro_export]
macro_rules! clog_error {
    ($cat:expr, $($arg:tt)*) => {
        $crate::console_error($cat, format!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_script_owns_its_log_target_and_its_modules() {
        register_script_log_target("city_build");
        assert_eq!(script_for_log_target("city_build").as_deref(), Some("city_build"));
        assert_eq!(script_for_log_target("city_build::helpers").as_deref(), Some("city_build"));
        assert_eq!(script_for_log_target("city_builder"), None);
        assert_eq!(script_for_log_target("renzora_physics"), None);
    }

    /// An echoed line comes back with its level, category and message intact,
    /// newlines and tabs included.
    #[test]
    fn an_echoed_line_round_trips() {
        let line = encode_echo(LogLevel::Success, "Script", "two\nlines\twith a tab");
        assert!(!line.contains('\n'));
        let (level, category, message) = decode_echo(&line).unwrap();
        assert_eq!(level, LogLevel::Success);
        assert_eq!(category, "Script");
        assert_eq!(message, "two\nlines\twith a tab");
    }

    #[test]
    fn an_ordinary_line_is_not_an_echo() {
        assert!(decode_echo("2026-12-15T10:00:00Z  INFO renzora: hello").is_none());
    }
}
