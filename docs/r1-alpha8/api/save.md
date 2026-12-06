# Saved Games API

Saved games are named values a game keeps between sessions (`"level"`, `"coins"`, `"has_key"`), written to named slots. A Rust script or plugin calls these functions directly; Lua scripts reach the same store through the `save_*` script functions. For the full workflow, see [Saving and Loading](/docs/r1-alpha8/gameplay/saving).

**Crate:** `renzora_save_api` · **Plugins and scripts:** `renzora::save`

A save holds only what the game puts in it, never a snapshot of the scene. That keeps saves small and keeps them loading after the levels are edited. Each value is a `renzora::ScriptValue` (`Float`, `Int`, `Bool`, `String`, `Entity`, `Vec2`, `Vec3`, `Color`; see the [Scripting API](/docs/r1-alpha8/api/scripting)).

The store is process-wide, so every script and every language sees the same values, and no `World` is needed to call it.

## The working set

`set` and `get` act on values in memory. Nothing reaches disk until `write` copies them into a slot, so a value that was never written is gone when the game quits.

| Name | Kind | What it is |
|---|---|---|
| `renzora::save::set` | fn | `set(key, value)`: store a value, replacing any earlier one |
| `renzora::save::get` | fn | `get(key) -> Option<ScriptValue>`: a copy of a value |
| `renzora::save::remove` | fn | `remove(key) -> bool`: forget a value; `true` if it was there |
| `renzora::save::clear` | fn | Empty the working set, as for a new game. Slots already written are untouched |
| `renzora::save::keys` | fn | `keys() -> Vec<String>`: every key in the working set, sorted |

## Slots

A slot name is 1 to 64 letters, digits, `-` or `_` (`"slot1"`, `"quick_save"`). Anything else is refused with `SaveError::InvalidSlot`, because the name becomes a file name.

| Name | Kind | What it is |
|---|---|---|
| `renzora::save::write` | fn | `write(slot) -> Result<(), SaveError>`: copy the working set into a slot, replacing what was there. Written to a temporary file and renamed into place, so a crash or full disk midway leaves the previous save intact |
| `renzora::save::load` | fn | `load(slot) -> Result<(), SaveError>`: **replace** the working set with the slot's values (keys not in the save are gone). All or nothing: a slot that cannot be read leaves the game in progress untouched |
| `renzora::save::exists` | fn | `exists(slot) -> bool`. An invalid name, or a backend that cannot be reached, answers `false` |
| `renzora::save::delete` | fn | `delete(slot) -> Result<(), SaveError>`. Deleting a slot that does not exist is not an error |
| `renzora::save::list` | fn | `list() -> Vec<SlotInfo>`: every slot, most recently saved first. A damaged file is left out rather than failing the whole list |
| `renzora::save::SlotInfo` | struct | `name: String` and `saved_at: u64` (seconds since the Unix epoch, for "saved 2 hours ago"; 0 on the web) |
| `renzora::save::MAX_SLOT_NAME` | const `usize` | 64, the longest slot name accepted |
| `renzora::save::SAVE_FORMAT_VERSION` | const `u32` | The layout version written into every save (currently 1). A save with a higher version is refused, never half-read |

```rust
use renzora::save;
use renzora::ScriptValue;

fn checkpoint(coins: i32) {
    save::set("coins", ScriptValue::Int(coins));
    save::set("level", ScriptValue::String("forest".into()));
    if let Err(e) = save::write("slot1") {
        renzora::clog_error!("Save", "could not save: {e}");
    }
}

fn continue_game() -> i32 {
    if save::load("slot1").is_err() {
        return 0;
    }
    match save::get("coins") {
        Some(ScriptValue::Int(c)) => c,
        _ => 0,
    }
}

fn load_menu() {
    for slot in save::list() {
        renzora::clog_info!("Save", "{} saved at {}", slot.name, slot.saved_at);
    }
}
```

## Errors

| Name | Kind | What it is |
|---|---|---|
| `renzora::save::SaveError` | enum | Why a slot call failed. Its `Display` is a sentence you can show a player |

Variants:

- `InvalidSlot(name)`: the name is empty, too long, or has a character other than a letter, digit, `-` or `_`.
- `NoLocation`: there is nowhere to save yet (the project has not loaded, or the platform has no per-user data folder).
- `NotFound(name)`: no save in that slot.
- `Io(message)`: the file system or backend failed.
- `Corrupt(message)`: the slot exists but is not a readable save.
- `TooNew { found }`: written by a newer version of the game, in a layout this one does not know.

## Where slots are kept

The engine points the store at the right folder once the project is known; a game does not need to call anything here. Each slot is one `<slot>.json` file.

| Name | Kind | What it is |
|---|---|---|
| `renzora::save::default_directory` | fn | `default_directory(game) -> Option<PathBuf>`: where a game's saves go on this platform (table below). `None` on the web |
| `renzora::save::directory` | fn | The folder slots are written to now, if one is set |
| `renzora::save::set_directory` | fn | `set_directory(Some(path))` points the store at a folder; `None` forgets it, after which writes fail with `NoLocation` |
| `renzora::save::use_memory_slots` | fn | Keep slots in memory instead of on disk, for tests. On the web this is always the case, and slots last until the tab closes |

| Platform | Folder |
|---|---|
| Windows | `%APPDATA%\<game>\saves` |
| macOS, iOS | `~/Library/Application Support/<game>/saves` |
| Linux | `$XDG_DATA_HOME/<game>/saves`, else `~/.local/share/<game>/saves` |
| Android | the app's internal data folder, `/saves` |
| Web | none (kept in memory) |

## Save backends

A plugin can send every slot somewhere other than the folder (a database, a cloud store) by installing a `SaveBackend`. Game scripts do not change: `write("slot1")` is the same call wherever the slot lands. The backend stores **text**; the version check, the "too new" refusal and the corruption checks still happen here, so every backend agrees on what a valid save is.

| Name | Kind | What it is |
|---|---|---|
| `renzora::save::SaveBackend` | trait | Where slots are kept. Methods: `name()` (for logs), `write(slot, text)`, `read(slot) -> Option<String>`, `delete(slot)`, `slots() -> Vec<String>`, and `exists(slot)` (defaults to reading the slot; override if you can answer more cheaply). Every method returns `Result<_, SaveError>` |
| `renzora::save::set_backend` | fn | `set_backend(Some(Box::new(backend)))` sends every slot call to it; `set_backend(None)` goes back to the folder. The working set is untouched either way |
| `renzora::save::backend_name` | fn | The installed backend's name, or `None` while slots go to the folder |

Rules for a backend:

- Slot names arrive already checked, so you can use them as keys as they are.
- Calls are synchronous: a script loads a slot and reads its values in the same frame. Bound your own waits (connect and read timeouts) rather than holding the game.
- `write` should be all or nothing: a failure must leave the previous save readable.
- `delete` of a missing slot is not an error.

```rust
use std::collections::BTreeMap;
use std::sync::Mutex;
use renzora::save::{self, SaveBackend, SaveError};

#[derive(Default)]
struct MemoryBackend(Mutex<BTreeMap<String, String>>);

impl SaveBackend for MemoryBackend {
    fn name(&self) -> &str { "Memory" }
    fn write(&self, slot: &str, text: &str) -> Result<(), SaveError> {
        self.0.lock().map_err(|e| SaveError::Io(e.to_string()))?.insert(slot.into(), text.into());
        Ok(())
    }
    fn read(&self, slot: &str) -> Result<Option<String>, SaveError> {
        Ok(self.0.lock().map_err(|e| SaveError::Io(e.to_string()))?.get(slot).cloned())
    }
    fn delete(&self, slot: &str) -> Result<(), SaveError> {
        self.0.lock().map_err(|e| SaveError::Io(e.to_string()))?.remove(slot);
        Ok(())
    }
    fn slots(&self) -> Result<Vec<String>, SaveError> {
        Ok(self.0.lock().map_err(|e| SaveError::Io(e.to_string()))?.keys().cloned().collect())
    }
}

fn install() {
    save::set_backend(Some(Box::new(MemoryBackend::default())));
}
```

## For engine crates

Depend on the layer directly, `renzora_save_api = { path = "../api/renzora_save_api" }`, and write `renzora_save_api::write("slot1")`.
