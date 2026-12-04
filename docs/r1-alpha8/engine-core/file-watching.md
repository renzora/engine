# File Watching

The editor watches the project folder once, and publishes every change as a `ProjectFileChanged` message. Features that react to files on disk (scene reload, script compilation, material and template reload, the asset browser) read that message instead of polling or running their own watchers, so the cost of watching is paid once however many features care.

The watcher is `crates/renzora_project_watch`, an **Editor**-scoped plugin. A shipped game does not watch files.

## The message

`ProjectFileChanged` is a Bevy `Message`, defined in `renzora_project_api` (`renzora::ProjectFileChanged` for plugins):

| Field | Type | Meaning |
|---|---|---|
| `change` | `FileChange` | `Added`, `Modified`, `Removed`, or `Renamed { from }` |
| `path` | `PathBuf` | Absolute path |
| `root` | `PathBuf` | The watched directory the change came from |
| `relative` | `String` | Path relative to `root`, with forward slashes |
| `kind` | `AssetKind` | Classified by extension |
| `is_dir` | `bool` | A directory; best effort for removals, where the entry no longer exists to ask |

Helpers: `has_extension("bsn")` (no dot, case-insensitive), `is_live()` (anything but `Removed`), `still_missing()` (the path does not exist now, for confirming a removal that may have been part of a save).

```rust
use bevy::prelude::*;
use renzora::{FileChange, ProjectFileChanged};

fn reload_levels(mut changes: MessageReader<ProjectFileChanged>) {
    for change in changes.read() {
        if change.has_extension("level") && change.is_live() {
            info!("{} changed", change.relative);
        }
    }
}

// in build():
app.add_message::<ProjectFileChanged>()
    .add_systems(Update, reload_levels);
```

Call `add_message` in your own plugin as well, even though the watcher registers it. The watcher is Editor-scoped; a Runtime plugin that reads the message in a game, where no watcher exists, would otherwise fail on a missing resource. Registration is idempotent.

`AssetKind` has twelve variants: `Model`, `Texture`, `Material`, `Scene`, `Audio`, `Video`, `Script`, `Shader`, `Particle`, `Animation`, `UiTemplate` and `Other`. `AssetKind::from_path` is the same classification.

## How changes are collected

- One file system watcher per root, built on Bevy's own `FileWatcher` (notify). The project folder is always the first root.
- Events are debounced for 100 ms, shorter than Bevy's default, so a save shows up quickly.
- `drain` runs in `PreUpdate` and empties the channel each frame, so readers in `Update` see this frame's changes.
- Changes under the project root are also forwarded to Bevy's `AssetServer` through `AssetReloadSink`, which is what makes asset hot reload work without a second watcher.
- On the web nothing is watched.

Pass `--watch-log` (or set `RENZORA_WATCH_LOG=1`) to print every published change.

## What is filtered out

| Dropped | Rule |
|---|---|
| Ignored folders | `target`, `.git`, `.renzora`, `node_modules`, `dist`, `.svn`, `.hg`, and any path component starting with a dot |
| Scratch files | Names containing `.tmp.`, ending in `.tmp`, `.temp`, `~`, `.swp`, `.swo`, `.swx`, `.crswap`, `.part`, `.crdownload`, or of the form `#name#` |
| Bevy `.meta` events | Always |

The rules live in `renzora_companion_proto::project_files` (`is_ignored`, `is_transient`, `IGNORED_DIRS`), re-exported by `renzora_project_api`, so the watcher, the project index and the companion process agree on them.

### Atomic saves

Many editors save by writing a scratch file and renaming it over the real one. A rename is classified by which side of the filter each name is on:

| From | To | Published as |
|---|---|---|
| visible | visible | `Renamed { from }` |
| visible | hidden or scratch | `Removed` (old path) |
| hidden or scratch | visible | `Added` (new path) |

So an atomic save of `level.bsn` arrives as `Removed` and then `Added` on the real file, not as `Modified`. A reader that reloads on change should treat `Added` like `Modified`; one that reacts to removals should confirm with `still_missing()` before acting. The asset server is told `Modified` for the same save.

## Ignoring your own writes

When the editor writes a file, the watcher reports it like any other change. `SelfWrites` (a resource in `renzora_project_api`) lets a feature recognise its own write and not reload over itself:

```rust
// When writing:
self_writes.record(&path, &bytes);
std::fs::write(&path, &bytes)?;

// When the change arrives:
if self_writes.matches(&change.path, &bytes_now_on_disk) {
    continue; // ours
}
```

It stores a hash of the bytes per path, so a later external edit with different contents is still seen. `forget(path)` drops the record.

## Watching folders outside the project

Add a directory to `ExtraWatchRoots` while building:

```rust
use renzora::ExtraWatchRoots;

app.world_mut()
    .get_resource_or_insert_with(ExtraWatchRoots::default)
    .add(dir);
```

Its changes carry `root == dir` and are not forwarded to the asset server. A root that cannot be watched is kept in the list but not retried. Language packs outside the project are watched this way.

## The project index

`ProjectIndex` (in `renzora_platform_api`) is a sorted list of every file in the project (`IndexedFile { path, size, modified }`), built by one walk when a project opens (in the companion process when one is connected, otherwise on a background thread) and then kept current from `ProjectFileChanged` alone. Changes that arrive during the walk are replayed onto its result. Use it instead of walking the disk:

```rust
fn list_levels(index: Res<renzora_platform_api::ProjectIndex>) {
    if !index.ready() {
        return;
    }
    for file in index.with_extensions(&["level"]) {
        info!("{}", file.path);
    }
}
```

`revision()` changes on every update, which makes a cheap "did anything change" check. Plugins reach it as `renzora::core::ProjectIndex`.

## Who listens

| Feature | Reacts to |
|---|---|
| Project index | Everything under the project root |
| Scene tabs (`renzora_scene`) | `.bsn` edited outside the editor; not during Play or Simulate, not its own saves, and a prompt when the tab has unsaved edits |
| Missing assets (`renzora_scene`) | Deleted models and materials still referenced by a scene |
| Rust scripts | `.rs` files that declare a script: recompile |
| Inspector script list | Script files appearing and disappearing |
| Material editor | `.material` files: its file index, and reloading materials edited outside the editor |
| Game UI templates | `.html` edited outside the editor |
| Asset browser | Listing and thumbnail invalidation |
| Themes | Files of the active theme folder |
| Localization | Language pack `.toml` files, in the project and in extra roots |
| Virtual geometry | A `.glb` added or changed: queue its `.rvg` build |

Two features deliberately do not use it. The shader editor keeps its own watcher for shader files. Particle effects reload through the asset server's own hot reload (`AssetEvent::Modified`), which the watcher feeds.
