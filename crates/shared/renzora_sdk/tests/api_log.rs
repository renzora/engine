//! Every path and example on docs/r1-alpha9/api/log.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::{clog_error, clog_info, clog_success, clog_warn};
use renzora::console_log::{
    clear_log_history, console_error, console_info, console_log, console_success, console_warn,
    get_global_log_buffer, init_global_log_buffer, log_history, max_log_entries, record_history,
    register_script_log_target, script_for_log_target, set_max_log_entries, LogEntry, LogLevel,
    SharedLogBuffer, DEFAULT_MAX_LOG_ENTRIES, CONSOLE_ECHO_ENV, CONSOLE_ECHO_MARKER, encode_echo,
    decode_echo, enable_console_echo,
};
use renzora::core::console_log as core_console_log;

fn report(coins: u32) {
    clog_info!("Shop", "player has {} coins", coins);
    if coins == 0 {
        clog_warn!("Shop", "nothing left to spend");
    }
    console_error("Shop", "price table is missing");
    console_log(LogLevel::Success, "Shop", format!("sold {} items", 3));
}

fn errors_so_far() -> usize {
    let history = log_history();
    let Ok(entries) = history.0.lock() else { return 0 };
    entries
        .iter()
        .filter(|e| e.level == renzora::console_log::LogLevel::Error)
        .count()
}

fn examples() {
    clog_success!("Shop", "{}", 1);
    clog_error!("Shop", "{}", 2);
    let _: [u8; 3] = LogLevel::Info.color();
    let _: &str = LogLevel::Info.icon();
    let entry = LogEntry {
        level: LogLevel::Info,
        message: String::new(),
        timestamp: 0.0,
        frame: 0,
        category: String::new(),
        count: 1,
    };
    SharedLogBuffer::default().push(entry.clone());
    let _: Option<&'static SharedLogBuffer> = get_global_log_buffer();
    let _: usize = max_log_entries();
    set_max_log_entries(DEFAULT_MAX_LOG_ENTRIES);
    record_history(entry);
    clear_log_history();
    register_script_log_target("city_build");
    let _: Option<String> = script_for_log_target("city_build::helpers");
    let _ = init_global_log_buffer;
    let _: &str = CONSOLE_ECHO_ENV;
    let _: &str = CONSOLE_ECHO_MARKER;
    let line: String = encode_echo(LogLevel::Info, "Shop", "hello");
    let _: Option<(LogLevel, String, String)> = decode_echo(&line);
}

#[test]
fn every_documented_path_resolves() {}
