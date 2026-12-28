# Console Log API

The editor's Console panel shows lines that code writes to it on purpose, not the engine's own trace output. This layer is how a plugin or script writes one of those lines, and how a tool reads back what the Console is showing. See [Console](/docs/r1-alpha9/editor/console) for the panel itself.

**Crate:** `renzora_log_api` · **Plugins and scripts:** `renzora::console_log` (the `clog_*!` macros are at the root of `renzora`)

Two rules hold for everything below:

- **The Console belongs to the editor.** The buffer these functions write to is created when the editor's Console starts. In a shipped game there is no editor, so every call here does nothing (it is safe, just silent). For output that must reach a terminal or a log file in a game, use Bevy's `info!`, `warn!` and `error!` as well. A game started with **Play** is the exception: it sends its lines back to the editor's Console, with their own category and level, so a script logs the same way in Play as in Simulate.
- **Repeated lines collapse.** A line with the same level, category and message as the line before it is not added again; the earlier entry's `count` goes up instead. A message logged every frame shows as one row with a counter, so it cannot flood the panel.

## Writing to the Console

| Name | Kind | What it is |
|---|---|---|
| `renzora::clog_info!` | macro | `clog_info!(category, "format {}", args)`: an info line, formatted like `format!` |
| `renzora::clog_success!` | macro | The same, as a success line (green tick) |
| `renzora::clog_warn!` | macro | The same, as a warning |
| `renzora::clog_error!` | macro | The same, as an error |
| `renzora::console_log::console_info` | fn | `console_info(category, message)`: an info line, no formatting |
| `renzora::console_log::console_success` | fn | A success line |
| `renzora::console_log::console_warn` | fn | A warning line |
| `renzora::console_log::console_error` | fn | An error line |
| `renzora::console_log::console_log` | fn | `console_log(level, category, message)`: any level, picked at run time |
| `renzora::console_log::LogLevel` | enum | `Info`, `Success`, `Warning`, `Error`. `icon()` gives the Console's icon glyph, `color()` its `[r, g, b]` colour |

The category is a short label shown beside the message, usually your plugin's or script's name. The message can be a `&str` or a `String`.

```rust
use renzora::{clog_info, clog_warn};
use renzora::console_log::{console_error, console_log, LogLevel};

fn report(coins: u32) {
    clog_info!("Shop", "player has {} coins", coins);
    if coins == 0 {
        clog_warn!("Shop", "nothing left to spend");
    }
    console_error("Shop", "price table is missing");
    console_log(LogLevel::Success, "Shop", format!("sold {} items", 3));
}
```

A Rust script's own `info!`, `warn!` and `error!` lines also reach the Console, under the script's name, because the script loader registers each script's crate name (see `register_script_log_target` below). You only need the functions above to pick the category or the success level yourself.

## Reading what the Console shows

For tools that need to see the Console's contents (a test harness, an automation server). Most plugins never read it.

| Name | Kind | What it is |
|---|---|---|
| `renzora::console_log::log_history` | fn | `log_history() -> &'static SharedLogBuffer`: a copy of every entry the Console has shown, with the same collapsing and the same size cap. Nobody drains it, so it is the one to read |
| `renzora::console_log::get_global_log_buffer` | fn | `Option<&'static SharedLogBuffer>`: the queue new lines go into. The Console empties it every frame, so anything else reading it sees nothing; read `log_history` instead |
| `renzora::console_log::SharedLogBuffer` | struct | A thread-safe list of entries. Its field `0` is an `Arc<Mutex<VecDeque<LogEntry>>>`; `push(entry)` adds one, collapsing repeats and trimming to the cap |
| `renzora::console_log::LogEntry` | struct | One line: `level`, `message`, `category`, `timestamp` (seconds), `frame`, and `count` (how many identical lines in a row it stands for) |

```rust
use renzora::console_log::log_history;

fn errors_so_far() -> usize {
    let history = log_history();
    let Ok(entries) = history.0.lock() else { return 0 };
    entries
        .iter()
        .filter(|e| e.level == renzora::console_log::LogLevel::Error)
        .count()
}
```

## Size of the Console

| Name | Kind | What it is |
|---|---|---|
| `renzora::console_log::DEFAULT_MAX_LOG_ENTRIES` | const `usize` | 100: how many entries the Console keeps by default. Kept small because every entry is a row of UI |
| `renzora::console_log::max_log_entries` | fn | The current cap |
| `renzora::console_log::set_max_log_entries` | fn | `set_max_log_entries(limit)`: change the cap (at least 1). The editor calls it from Settings, Developer, Console Log Limit. Older entries above a smaller cap are trimmed as new lines arrive |

## Used by the engine

These are public because more than one engine crate calls them. A plugin has no reason to.

| Name | Kind | What it is |
|---|---|---|
| `renzora::console_log::init_global_log_buffer` | fn | Creates the buffer `console_log` writes to. The Console calls it once when it starts; until then every write is dropped |
| `renzora::console_log::record_history` | fn | Copies one entry into `log_history`. The Console calls it for every line it takes in |
| `renzora::console_log::clear_log_history` | fn | Empties `log_history`, when the Console is cleared |
| `renzora::console_log::register_script_log_target` | fn | `register_script_log_target(crate_name)`: lets log lines whose target is that Rust script's crate reach the Console. Called by the script loader; calling it twice is harmless |
| `renzora::console_log::script_for_log_target` | fn | `script_for_log_target(target) -> Option<String>`: the loaded script a log target belongs to (`"city_build::helpers"` gives `"city_build"`), or `None` |
| `renzora::console_log::CONSOLE_ECHO_ENV` | const `&str` | `RENZORA_CONSOLE_ECHO`. Set (to anything but `0`) in a process's environment, it makes `console_log` also print each line to stdout. Play sets it on every game, server and client it starts |
| `renzora::console_log::enable_console_echo` | fn | `enable_console_echo()`: the same switch from code, for a process nobody can hand an environment variable (a game Play starts on an Android phone). Call it before anything logs |
| `renzora::console_log::CONSOLE_ECHO_MARKER` | const `&str` | The prefix of an echoed line, so the editor can tell one from ordinary output |
| `renzora::console_log::encode_echo` | fn | `encode_echo(level, category, message) -> String`: one Console line as one line of stdout |
| `renzora::console_log::decode_echo` | fn | `decode_echo(line) -> Option<(LogLevel, String, String)>`: the level, category and message back, or `None` for any other line. The editor reads its games' output with it |

The same module is also reachable as `renzora::core::console_log`.

## For engine crates

Depend on the layer directly, `renzora_log_api = { path = "../api/renzora_log_api" }`, and write `renzora_log_api::console_info(...)`. The macros are `renzora_log_api::clog_info!` and so on.
