# Reactivity

How ember keeps UI in step with the world without rebuilding it: bindings, keyed lists, dependency tracking, and the rules that keep them correct and cheap.

The code is `crates/renzora_ember/src/reactive/` (`mod.rs` for the drivers, `rx.rs` for the tracker, `tracked.rs` for the constructors) and `crates/renzora_ember/src/virtual_scroll.rs`.

## The model

A panel's `build` runs once per activation: it lays out nodes and declares how each changing part is computed. After that, two exclusive systems in `Update` keep the UI current:

- `run_reactions` runs **bindings**: a closure that computes a value from the world, and an apply step that writes it to one entity.
- `run_keyed_lists` runs **keyed lists**: a closure that describes a list of rows, diffed against the rows already built.

In SolidJS terms, ECS components and resources are the signals, a binding is an effect, and the apply step is the fine-grained DOM write. Two filters decide how much work a frame does:

1. **The dependency gate.** A binding records which components and resources its closure read. On a later frame, if none of them changed (by Bevy's change ticks), the closure is not run at all.
2. **The value diff.** When the closure does run, the result is compared with the last one, and the target is written only if it differs.

The value diff matters even with the gate in front of it. Bevy's change detection is per component, not per field, so "the component was touched" and "the value I read changed" are different questions. And writing a UI component with an unchanged value still marks it changed, which makes `ui_layout_system` lay the node out again.

## Bindings

Import the constructors from `renzora_ember::reactive::tracked`. Each takes the target entity and a closure over `&Rx`:

| Constructor | Closure returns | Writes |
|---|---|---|
| `bind_text(commands, e, f)` | `String` | the entity's `Text` |
| `bind_text_color(commands, e, f)` | `Color` | its `TextColor` |
| `bind_bg(commands, e, f)` | `Color` | its `BackgroundColor` |
| `bind_display(commands, e, f)` | `bool` | `Node::display` (`Flex` or `None`) |
| `bind_with(commands, e, f, apply)` | any `PartialEq` value | whatever `apply(&mut World, Entity, &V)` writes |
| `bind_2way(commands, e, get, set)` | `T` | the widget's `Bound<T>`, and state through `set` on a user edit |

```rust
use renzora_ember::reactive::tracked::{bind_display, bind_text};

bind_text(commands, label, |rx| {
    let stats = rx.resource::<MyStats>();
    format!("{} items", stats.count)
});
bind_display(commands, warning_row, |rx| rx.resource::<MyStats>().over_budget);
```

`bind_2way` reads the widget's own `Bound<T>` through the tracker as well as the state, so a user edit (a write to `Bound<T>`) dirties the binding and reaches `set`. When state changes from outside, state wins; when the widget changes and state did not, the edit is written back.

Bindings are registered through `commands` and installed when the commands apply. A binding is dropped when its target entity despawns.

The same constructors exist untracked in `renzora_ember::reactive` (closures over `&World`). They work, and they run every frame. Nothing in the workspace uses them for bindings any more; reach for `tracked`.

### `Rx`: the tracking accessor

`Rx<'w>` wraps `&World` and records each read:

| Method | Records |
|---|---|
| `get_resource::<R>()`, `resource::<R>()`, `contains_resource::<R>()` | the resource |
| `get::<C>(entity)` | component `C` on that entity |
| `contains_entity(entity)` | (existence only) |
| `track_resource_id(id)`, `track_component_id(entity, id)` | a dependency named at runtime by `ComponentId` |
| `manually_tracked()` | nothing: returns `&World` after you declared the reads yourself |
| `untracked()` | marks the binding always-dirty and returns `&World` |

`Rx` deliberately does not implement `Deref<Target = World>`. A read that fell through to `World` would record nothing, and the binding would go stale silently; a compile error is worth more.

**An empty dependency set means dirty.** A closure that recorded nothing (or called `untracked()`) runs every frame, exactly as an untracked binding does. That is what made it safe to migrate the codebase file by file: tracking can only remove work, never add staleness.

**Wide readers bail out.** Past `DepSet::MAX_DEPS` (32) distinct reads, a closure gives up tracking and every later read takes a fast path straight to the world. A closure that reads hundreds of slots will see one of them change almost every frame anyway, and recording each read cost more than the work it gated: the first version made keyed-list snapshots quadratic in their row count. The lesson for any change here: benchmark against a snapshot-shaped closure, not only a `bind_text`-shaped one.

### Declaring reads you cannot name

Some reads go through a function pointer the tracker cannot see into. The inspector is the main case: every field is a contract `fn(&World, Entity)`, and the contract crate cannot take an `&Rx` without depending on ember. The inspector declares what such a call reads, then calls it on the plain world:

```rust
// crates/renzora_inspector/src/panel/spec.rs (simplified)
match reads {
    Some(ids) => {
        for &id in ids.iter() {
            rx.track_component_id(entity, id);
        }
        f(rx.manually_tracked())
    }
    None => f(rx.untracked()),
}
```

`manually_tracked` is the one place where being wrong causes staleness rather than wasted work, so keep the `track_*` call directly above the read it justifies. When in doubt, use `untracked`.

### The one hazard: partial recording

A closure that reads a tracked resource **and** something the ECS cannot tick (an `Instant`, an atomic, an `Arc<Mutex<..>>`, the filesystem) records a non-empty set, so the gate engages, but the untracked source can change with no dependency moving. That binding is stale, and it is the only way to get one. A closure reading only untickable state is safe, because it records nothing. If a closure mixes the two, call `rx.untracked()`.

### Writes must go through change detection

The gate reads change ticks, so a write that bypasses them is invisible to every binding:

- **`bypass_change_detection`** on a resource a binding reads freezes that binding. A live readout once sat on its initial zeros this way. For data the UI shows, the per-frame dirty is the correct outcome.
- **Interior mutability** has the same effect. `EditorSelection` is written through `&self` (an `RwLock`), so its change tick never moved and selection highlights stopped updating. It now bumps a `version` counter, and `sync_selection_change_tick` in `renzora_editor_framework` turns a changed version into `set_changed()` once a frame. Any resource mutated through `&self` that the UI reads needs the same.

## Keyed lists

A keyed list (`<For>` in Solid) owns the children of one container. Its snapshot returns one `(key, content hash)` per row in display order, plus a builder for row `i`:

```rust
use renzora_ember::reactive::tracked::keyed_list;
use renzora_ember::reactive::KeyedSnapshot;

keyed_list(commands, list, |rx| {
    let names: Vec<String> = rx.resource::<MyItems>().names.clone();
    let items = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            name.hash(&mut h);
            (i as u64, h.finish())
        })
        .collect();
    KeyedSnapshot {
        items,
        build: Box::new(move |c, fonts, i| {
            c.spawn((Text::new(names[i].clone()), renzora_ember::font::ui_font(&fonts.ui, 12.0)))
                .id()
        }),
    }
});
```

Only rows whose key is new or whose hash changed are rebuilt; removed rows are despawned and the rest reordered. **Never hash a live value into a row's identity.** The status bar once hashed its FPS text into each segment, so every new number respawned the segment, and the full layout walk that a spawn causes was an 8 to 10 ms spike several times a second. Hash what the row's structure depends on, and bind the live value inside the row.

`keyed_list_tokened(commands, container, token, snapshot)` adds a cheap `Fn(&Rx) -> u64` run before the snapshot; when the token is unchanged the snapshot is skipped. The dependency gate already covers most of what a token was for. Keep a token for a signal that is not an ECS read, or for a resource rewritten every frame with unchanged contents (dirty by the gate, clean by the token).

A `keyed_list` registered from inside a row builder works: registrations are staged in a separate resource and installed at the start of the next pass, one frame later. (`run_keyed_lists` holds the registry in a `resource_scope` while it builds rows, so a direct insert would be lost.)

### Virtualized lists

A keyed list builds every row it is given. For a list longer than the screen, use `renzora_ember::virtual_scroll::virtual_scroll(commands, container, overscan, snapshot)` with the same full-list snapshot. Only rows in (or `overscan` rows beyond) the viewport are built, and two spacers stand in for the rest so the scroll height stays right. It measures row height and column count from the laid-out children each frame, so it adapts to zoom, wrapping and DPI with no per-panel constants. The Hierarchy and the asset browser use it.

`virtual_scroll_versioned(commands, container, overscan, version, snapshot)` also skips the snapshot on frames where `version` and the scroll window are unchanged. Choose a version that changes when the rendered row content changes and no more often: the material picker hashes each row's path and selection state but not its thumbnail handle, since thumbnails stream in and would invalidate the list nearly every frame of a load.

## Lifetimes and parking

`run_reactions` handles each binding in this order, and the order is load-bearing:

1. **Target alive?** If not, drop the binding.
2. **Behind a collapsed ancestor?** Park it.
3. **Dependencies clean?** Skip it, keep it.
4. Otherwise run it.

Liveness goes first because only the closure itself can report a dead target, and steps 2 and 3 keep a binding without calling it. Checked later, a binding whose target was despawned while its dependencies were clean would never be examined again. That is the common case, not a corner: the dock despawns every inactive pane, so every tab switch kills bindings. Two tests pin the order: `a_despawned_target_drops_even_when_its_dependencies_are_clean` and `repeated_panel_cycles_do_not_grow_the_registry`.

**Collapsed subtrees are parked, not dropped.** A collapsed section is `Display::None`, not despawned, and nothing rebuilds it when it reopens, so the registry holds the only copy of its bindings. `run_reactions` moves such a binding into `ReactionRegistry::parked`, filed under the ancestor whose `Display::None` hid it. Noticing a reopen then costs one `Node` lookup per collapsed root, not an ancestor walk per binding. A reopened binding keeps its old `last_run`, so the gate finds it dirty and it catches up. Parked bindings whose target died are swept once a second. A binding that hides its own target (as `bind_display` does) is never parked, since only ancestors count.

**Change ticks are clamped.** Bevy's `u32` tick wraps, and Bevy periodically clamps old ticks on components, resources and systems, but it cannot see the `last_run` ticks in ember's registries. Left alone, a long-lived binding on a quiet dependency would eventually compare as clean forever. An observer on `CheckChangeTicks` clamps ember's stored ticks at the same moment.

### Raw reactions

`renzora_ember::reactive::react(commands, f)` runs an `FnMut(&mut World) -> bool` every frame until it returns `false`. It has no target, so it is never parked and its cost is reported against no name. `react_anchored(commands, anchor, f)` ties it to an entity: it is dropped when the anchor despawns and parked when the anchor is collapsed. Use the anchored form for anything that belongs to a widget (text inputs and colour pickers do). Do not anchor work that must keep running while its panel is hidden, such as export progress.

## Layout churn

Bindings can be perfectly quiet while the editor still loses most of a frame to layout. Bevy lays a node out again when one of its inputs changes (its `Node`, its measured text, `ScrollPosition`, `UiTransform`, its children), and each change dirties the path to the root; any spawn, despawn or reparent makes layout walk the whole tree. Three rules follow, each from a real frame drop:

- **Never assign a UI component unconditionally in a per-frame system.** Writing through `Mut` marks it changed even with the same value; use `set_if_neq`. An axis gizmo that rewrote 13 nodes a frame cost 6 ms of layout with the camera still.
- **Do not hash a live value into a keyed row's identity.** Bind it instead (see above).
- **Do not animate what is hidden.** A hidden subtree is not laid out again, but writing to it still dirties layout.

### Finding it: `RENZORA_UI_CHURN`

Start the editor with `RENZORA_UI_CHURN=1` and once a second the Console (category `UI`) lists each kind of change that made layout run, per panel, with a rate and an example node:

```text
[ui-churn]   inspector: Node written, 42.0/frame, e.g. 4093v0 "Coverage"
[ui-churn]   chrome: text re-measured, 0.1/frame, e.g. 812v0 "54 FPS (18.4ms)"
```

`chrome` is everything outside a dock panel. An idle editor should show only the status bar's text a few times a second; anything at one change a frame or more while nothing moves is a bug of the kinds above. The probe only reads change ticks, so it adds no changes of its own, and it costs nothing when the variable is unset (`crates/renzora_ember/src/ui_churn.rs`).

The same variable prints `[ui-bindings]` lines: how many bindings were walked, skipped by the gate, run, changed and parked; what closures and keyed lists cost; why the bindings that ran were not skipped (untracked, nothing recorded, or the first dependency that changed); and the most expensive and most frequently changing bindings. A tracked binding that runs every frame without changing a value usually reads a resource some system takes as `ResMut` and writes through every frame.

### Diagnostics

`ReactivePlugin` also publishes its counters to Bevy's diagnostics store every frame, so anything that reads diagnostics can plot them:

| Path | Meaning |
|---|---|
| `ui/bindings_total` | bindings walked this frame (parked excluded) |
| `ui/bindings_parked` | bindings parked behind collapsed subtrees |
| `ui/bindings_skipped` | bindings the dependency gate skipped |
| `ui/bindings_changed` | bindings whose value changed |
| `ui/reactions_us` | binding time this frame, in microseconds |
| `ui/lists_us` | keyed-list time this frame, in microseconds |
| `ui/rows_rebuilt` | list rows built or rebuilt this frame |

A large `bindings_total` with a near-equal `bindings_skipped` means the gate is working and what remains is the per-binding walk itself, which scales with row count.

### Fill cost: `RENZORA_UI_OVERDRAW`

The GPU's `ui` pass shades every pixel of every quad it is given, covered or not. A background, a border and a box shadow are each a quad over the node's whole rectangle (Bevy's border quad discards its inside, but still shades it), so stacked panel layers multiply the pass's fragment count. The profiler's GPU passes show that count; divide by the window's pixels for the layers per pixel.

Start the editor (or a bench run) with `RENZORA_UI_OVERDRAW=<file>` and every two seconds that file is rewritten with the total layers per pixel, split by kind, and the 40 nodes painting the most, each with its size and the names of its nearest named ancestors. It counts backgrounds, borders, shadows, images and gradients, clipped to the window and to their clip rects; text and `MaterialNode`s are not counted, and a shadow counts only its node's area, so the totals are a lower bound.

## Measure before migrating

Measured in release, the dependency gate skips about 98% of bindings and saves about 91% of their cost. But 900 typical bindings cost about 0.23 ms a frame to begin with, so the bindings layer is rarely what makes the editor slow. Check `RENZORA_UI_CHURN` and the profiler first: layout churn and rebuild spikes (a panel that respawns its whole content) are far more often the cause. Always measure this in release; a debug build exaggerates the closures and hides the gate's own cost.

```sh
cargo test --profile dist -p renzora_ember --lib reactive::bench -- --nocapture --ignored
```
