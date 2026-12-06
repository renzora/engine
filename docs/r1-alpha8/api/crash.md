# Recoverable Panics API

When the engine calls code that might panic and it intends to carry on afterwards (a Rust script, a plugin's constructor, an audio or HTTP backend), it runs that code through `catch`. The difference from plain `std::panic::catch_unwind` is that the crash reporter is told first, so a caught panic becomes a Console line saying what failed and where, instead of the "The application has crashed" dialog. Plugin authors use it for the same job: running code they do not trust without letting a panic look like a crash.

**Crate:** `renzora_crash_api` · **Plugins and scripts:** `renzora::recoverable` (also `renzora::core::recoverable`)

## Catching a panic

| Name | Kind | What it is |
|---|---|---|
| `renzora::recoverable::catch` | fn | `catch(f) -> Result<R, CaughtPanic>`: runs `f`. If it returns, you get `Ok` with its value; if it panics, you get `Err` with the message and location, and the crash reporter does not treat it as a crash |
| `renzora::recoverable::CaughtPanic` | struct | The panic that was caught. `message: String` is the panic text (`"unknown panic"` when the payload was not text); `location: Option<String>` is `file:line:column` when known. Its `Display` prints `message (at location)` |

Calls may nest: a script guarded by `catch` can call an audio function that guards its own backend with `catch`, and both work. A panic that is **not** inside any `catch` is still reported as a crash.

Use it wherever you recover from a panic on purpose. Plain `catch_unwind` still recovers, but the crash dialog appears first.

```rust
use renzora::recoverable::{catch, CaughtPanic};

fn run_user_callback(callback: impl FnOnce() -> u32) -> u32 {
    match catch(callback) {
        Ok(value) => value,
        Err(panic) => {
            renzora::clog_error!("MyPlugin", "callback failed: {}", panic);
            0
        }
    }
}
```

## For the crash reporter

These two exist so the engine's panic hook can cooperate with `catch`. A plugin that installs its own panic hook can use them the same way; otherwise ignore them.

| Name | Kind | What it is |
|---|---|---|
| `renzora::recoverable::panic_will_be_caught` | fn | `true` while the current thread is inside `catch`. A panic hook asks this to decide between "crash" and "recoverable" |
| `renzora::recoverable::record_location` | fn | `record_location(location)`: the panic hook stores where the panic happened, and `catch` returns it in `CaughtPanic::location` |

## For engine crates

Depend on the layer directly, `renzora_crash_api = { path = "../api/renzora_crash_api" }`, and write `renzora_crash_api::catch(...)`.
