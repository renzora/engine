# Debug Probes

A **probe** is a debug readout a plugin offers: a figure, a history, a list of what is loaded, a warning when something is wrong, a switch that turns a feature off. It shows on the [companion's](/docs/r1-alpha8/editor-dev/companion) **Debug** screen, beside the engine's own probes (Scene Diagnostics is one).

A probe has no UI code. You write a function that builds a report from the `World`, and the companion draws it. That is why probes are cheap: a probe is built only while the companion shows it, at most about three times a second (`PROBE_INTERVAL`, 330 ms), and the editor's own window never lays anything out for it.

## A probe

```rust
use bevy::prelude::*;
use renzora::probes::{ProbeDef, ProbeItem, ProbeLevel, ProbeReport, RegisterProbe};

fn build(world: &mut World) -> ProbeReport {
    let enemies = world.query::<&Enemy>().iter(world).count();
    let mut report = ProbeReport::default();
    report
        .section("Enemies")
        .item(ProbeItem::figure("Alive", enemies.to_string(), "enemies", ProbeLevel::Normal));
    if enemies > 500 {
        report.item(ProbeItem::note("Over the 500 the AI budget assumes.", ProbeLevel::Warn));
    }
    report
}

app.register_probe(ProbeDef {
    id: "my_game.enemies",
    title: "Enemies",
    icon: "skull",
    category: "Gameplay",
    build,
    act: None,
});
```

The companion sorts probes by `category`, then `title`. `icon` is a Phosphor icon name. Registering the same `id` twice keeps one.

## What a report can hold

A report is a list of sections, each a title and a list of items. `section(title)` starts one; `item(item)` adds to the current one.

| Item | Shows |
|---|---|
| `ProbeItem::figure(label, value, unit, level)` | a headline number, drawn large |
| `ProbeItem::stat(label, value)` / `stat_at(label, value, level)` | a labelled value on one line |
| `ProbeItem::series(label, values, unit)` | a history as a sparkline, oldest first |
| `ProbeItem::bar(label, fraction, value, level)` | a bar filled from 0 to 1, with its value in words |
| `ProbeItem::table(&[columns], rows)` | rows under column headings; the card shows the first 40 |
| `ProbeItem::note(text, level)` | a sentence: a warning, an explanation, an empty state |
| `ProbeItem::toggle(id, label, on)` | an on/off control |
| `ProbeItem::button(id, label)` | a push button |

`ProbeLevel` colours a value: `Normal`, `Good`, `Warn`, `Bad` or `Muted`.

## Controls

A toggle or button calls the probe's `act` with the item's `id`, and for a toggle its new value:

```rust
fn act(world: &mut World, item: &str, value: Option<bool>) {
    if item == "spawning" {
        world.resource_mut::<SpawnSettings>().enabled = value.unwrap_or(true);
    }
}
```

The next report shows the change. To act on one of many things, encode it in the id (`"select:42"`) and parse it in `act`.

## Gathering only while watched

When a probe needs data a system must keep current every frame (a rolling history, a walk over every mesh), gate that system so it runs only while the probe is on screen:

```rust
use renzora::probes::probe_watched;

app.add_systems(Update, track_enemy_history.run_if(probe_watched("my_game.enemies")));
```

The watched set is the `WatchedProbes` resource. A probe nobody is watching then costs nothing at all.

## Where probes run

Probes run in the process the companion is connected to: the editor, or a game started with **Play** or exported with **Allow profiling** on. A probe registered by an editor-only plugin exists only in the editor; register it from a runtime plugin (or the runtime half of one) to see it in a game too.

## See also

- [The Companion](/docs/r1-alpha8/editor-dev/companion)
- [Editor Panels](/docs/r1-alpha8/extending/editor-panels): when a readout belongs inside the editor instead
