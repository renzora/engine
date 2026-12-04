# The Companion

The editor starts a second, smaller process beside itself: the **companion**. It is where you profile your game, and where work that does not need to happen inside the editor runs, so the editor's frames go to the game you are making.

## Opening it

The companion starts with the editor and stays hidden until you want it:

- **Click the spanner** in the top bar, just right of the Settings gear, to open its window and bring it to the front. If the companion had stopped, the spanner starts it again.
- Closing its window only hides it. The companion runs as long as the editor does, and ends when the editor ends, including when the editor crashes.
- The Console shows its log lines under the `Companion` category, and `Companion ready (round trip … ms)` each time it connects.

Its window has six screens on the left: **Profiler**, **Render**, **Debug**, **Jobs**, **Cache** and **Games**.

## Profiling a game

1. Open the **Games** screen. It lists everything that can be profiled: the editor itself, a game started with **Play**, and games exported with profiling allowed (see below) running anywhere on your network.
2. Press **Connect** on one. Recording starts at once and the Profiler screen opens.

### The Profiler screen

- **Frames** at the top: one bar per frame, newest on the right, with a line at 16.6 ms (60 fps). Amber bars went over it. Click a bar to inspect that frame; its CPU and GPU time, span count, entities and threads show at the right of the header.
- **Timeline** below: one lane per thread, every system as a bar, nested work stacked under the system it ran in.
  - **Mouse wheel** zooms around the pointer, down to microseconds.
  - **Shift + wheel** or **dragging** pans.
  - **Wheel over the thread names**, **Ctrl + wheel**, or dragging up and down scrolls through the threads, a lane at a time. The timeline says how many threads are above and below.
  - **Fit frame** frames the selected frame; **3 frames** shows it with its neighbours.
  - The **GPU** lane shows each render pass's GPU time, laid end to end: the GPU reports how long a pass took, not when it started. A pass that runs once per camera (the viewport's scene camera and its gizmo overlay both run most of them) shows its total across the cameras for that frame.
  - Lanes run main thread first, then the render thread, then the task pools. The ruler counts from the start of the frame in view.
  - Spans that wrap the whole frame (the app update, `schedule: Main`, the render sub-app) are left out of the lanes, so each lane starts at the work; the frame markers show where frames begin and end.
  - **Colours that mean something:** red bars are sync points (`apply_deferred`, where commands are applied and every other system of the schedule waits), orange bars are exclusive systems (`&mut World`, nothing else in the schedule runs beside them), and grey bars are the executor itself, starting systems and checking their run conditions. A system that recently took under 10 µs is not started as a task of its own: the executor gathers such systems into batches of about 40 µs of work, hands full batches to the thread pool as one task each, and runs the last one itself, so those systems appear inside a grey bar or one after another on a pool thread. Time inside a grey bar spent running systems counts as work, not scheduling. Two environment variables tune this when the editor or a game starts: `BEVY_EXECUTOR_INLINE_US` sets the 10 µs limit (`0` turns batching off), and `BEVY_EXECUTOR_BATCH_US` sets the batch size (a very large value keeps every cheap system on the thread that found it). Other bars are coloured roughly by area (rendering, physics, UI, scripts).
  - Under each thread's name: how busy it was in the focused frame, and how long it sat idle.
  - Spans outlined in yellow are on a **critical path**: see below. **Hide path** in the breakdown panel turns the outline off.
- **Frame breakdown**, on the right, lays out how the focused frame ran:
  - **Threads**: a bar per thread split into work (systems), scheduling (the executor, run conditions included) and idle (no span at all: waiting). Hover one for the times.
  - **Schedules**, longest first: each one's wall time, how many systems ran and how parallel they ran, its sync points and exclusive systems, and its critical path. Click a schedule's name to zoom the timeline onto it.
  - The **critical path** is the chain of spans that decided when a schedule finished, found by walking back from its end: each step is whatever finished last before the next one started. Its work plus its waiting is exactly the schedule's wall time, so a schedule whose path is mostly waiting is slow because of scheduling, sync points or systems held back for conflicting data access, not because of any one system.
  - **waits** says why each step of the path started when it did, relative to the step before it, with the waiting time each reason accounts for: **ordered** (declared to run after it with `.after`, `.chain` or a set's order, counted through sets and through systems whose run condition skipped them), **conflict** (the two touch the same data with no order between them, so the executor never runs them together), **exclusive** (one of them runs alone), **sync** (a sync point on either side), or **free** (nothing held it back: the time before it was the executor's). A path that is mostly ordered steps is a chain somebody declared; mostly conflict steps, systems competing for the same data; mostly free, the executor's own overhead. `chain_weak` orderings count as ordered even where Bevy dropped them for not conflicting.
  - A schedule marked `~` is approximate: the game sent no list of its systems (the render world never does), so every span inside its time counted, including another world's work on the same threads.
- **Slowest in view**, under the timeline, totals the time each system spent inside what the timeline shows, so zooming in on a spike tells you what caused it.

The header controls recording:

- **Record** starts and stops recording.
- **Live view** pauses the screens while recording carries on. Use it for precise measurements: a companion that is not redrawing costs the machine almost nothing.
- **Save capture** writes everything recorded to `~/.renzora/captures/<game>-<time>.rzprof`. Saved captures are listed on the Games screen to open later.

The companion runs at a lower priority than the editor and the game, so its own jobs give way to whatever you are measuring.

### Your own code in the profiler

Every system is timed on its own and named after its function, so your systems appear without any work. To time part of a system, wrap it in a span:

```rust
fn rebuild_navmesh(/* ... */) {
    let _span = info_span!("navmesh: bake tiles").entered();
    // ... the slow part
}
```

The span appears inside the system's bar in the timeline.

### Following the newest frame

While recording, the timeline follows the newest frame, stepping to it twice a second so there is time to read it. Zoom with the wheel or the + and - buttons to choose how much of the frame to watch; following keeps that zoom. Dragging, panning or clicking a frame stops following, and **Follow** resumes it.

### Asking from an AI assistant

With the MCP Server plugin installed, an assistant connected to the editor can profile it: `profiler_record` starts a recording (of the editor, or of any game the Games screen lists), `profiler_summary` reports frame times and the slowest systems and GPU passes, `profiler_spikes` explains the slowest frames by what took longer than usual in each, and `profiler_frame` lays out one frame the way the breakdown panel does: each thread's work, scheduling and idle time, and each schedule's sync points, exclusive systems and critical path, with why each step waited and whose orderings the path is made of (pass `schedule`, e.g. `Update`, for that schedule's whole path step by step). For a slow project load, `project_load` reports how long each stage of opening the project took (see [How long a project took to open](./scenes#how-long-a-project-took-to-open)).

### The Render screen

The render graph's passes as nodes, numbered in the order they ran in the selected frame, each coloured by its time: GPU time where the GPU measured the pass, CPU time otherwise. The graph reads top to bottom: each row is a group of passes that ran at the same time, and the wires join each group's longest pass to the next row, so they trace the frame's critical path. It opens at the top, centred on the graph; scroll down to follow the frame, and sideways when a row is wider than the window. Click a node to see its times under the header. A scene with several cameras runs the graph once per camera; **Next camera** steps between them.

A pass's system runs on whichever worker thread is free, so the screen finds a camera's passes by time: a system that, over the last two seconds, only ever ran inside that camera's render schedule. Recording for a second or two before looking gives it enough frames to tell them from the game's own systems.

## The Debug screen

The editor's debug readouts live here, not in the editor's window: Performance, System, Render Stats, Memory, ECS Stats, Camera Debug, Culling, Material Diag, Scripting Diag, Scene Diagnostics, UI Reactivity, UI Layout and Render Toggles. Tick the ones you want in the list on the left; each shows as a card, in as many columns as the window has room for, each card under the shortest column so they pack without gaps, scrolling down, updated a few times a second, and the switches and buttons on a card (Render Toggles, camera selection, culling distances) act on the editor or game you are connected to.

They moved because a panel that changes every frame makes the editor lay out its whole window again every frame: with the old Debug workspace open, that alone took 30 ms a frame. A readout is gathered only while its card is showing, so one you have not ticked costs nothing. The ones you tick are remembered, in `~/.renzora/companion_window.json`, for the next time the companion's window opens.

Plugins add their own; see [Debug Probes](../extending/probes).

### Profiling a game on a phone or headset

Turn on **Allow profiling** in the export dialog's Output options. The exported game then announces itself on your network and appears on the Games screen wherever it runs: a phone, a Quest, a Steam Deck.

Only your editor's companion can connect. The export carries your editor's pairing key, kept in `~/.renzora/profiling_key`; delete that file to make a new key, and builds made before stop being able to pair. Leave **Allow profiling** off for builds you ship: a game without it never announces itself or opens a port.

## Jobs

The **Jobs** screen shows work the companion is doing for the editor: what is running with its progress, what is waiting and why, and what finished. Any job can be cancelled.

These run in the companion while it is connected:

| Job | What it does |
|---|---|
| Exports | The whole export: packing assets, compressing the archive, and for a lean build compiling the engine. The Export window looks and works the same, with its log and progress following the companion, and **Cancel** stops it there |
| Model imports | Converts the model, bakes its textures and optimizes its meshes; the import window's progress bar follows it |
| Models installed in place | Converts a model the marketplace installed (or a plugin asked to import) into the project; only writing its `.material` files happens in the editor |
| Model files | Builds the `.rvg` an accepted import is stored as |
| Models to RVG | Each model "Convert Models to RVG" (command palette) turns from `.glb` into `.rvg` |
| Model thumbnails | Renders a model's thumbnail for the Assets panel, with the editor's own capture, into the same cache |
| Material thumbnails | Compiles a `.material` and renders its sphere (or sprite) for the Assets panel, with the material editor's own capture, into the same cache |
| Texture thumbnails | Decodes and shrinks an image (PNG, JPEG, BMP, TGA, WebP, HDR or SVG) for the Assets panel. The editor does not load the image itself at all: its tile shows the file's icon until the thumbnail is written |
| Shape thumbnails | Renders the Shape Library's pictures of the built-in shapes, once per machine, into `~/.renzora/cache/thumbnails/shapes` |
| Rust scripts | Compiles a `.rs` script after you save it |
| Virtual geometry | Builds the `.rvg` beside a `.glb` added to the project some other way |
| Terrain textures | Bakes the default terrain textures a landscape material needs into the project |
| Marketplace installs | Downloads an asset, unpacks it into the project, and for a plugin compiles it; the install window's bar follows it. Installs from the Library tab and the launcher's plugin list go the same way |
| Marketplace images | Downloads each store image once, shrinks it and keeps it in `~/.renzora/cache/hub`, with the blurred copy behind cards; later sessions read the small file |
| Marketplace uploads | Sends a publish to renzora.com |

If the companion is not connected, the editor does the same work itself, as it always has; a material the companion cannot render is rendered by the editor too, and so is a shape a plugin added, which the companion does not have. While the companion is still starting, the Shape Library waits for it (up to 30 seconds) rather than rendering in the editor while a project loads.

The companion runs at a lower priority than the editor, so an export or a plugin compile there takes a little longer when the editor is busy, and the editor stays responsive while it runs.

### Jobs never run while you profile

While a recording runs, every job waits, so the profile measures only the game: an import or a compile would otherwise compete with it for the machine. Jobs that render (model, material and shape thumbnails) also wait while **Play** runs. The Jobs screen says what each job is waiting for, and **Run anyway** starts one now. Frames recorded while a job runs are greyed in the frame graph with a strip across the top, and `profiler_summary` counts them, so a hitch the companion caused is never mistaken for one in your game.

### Where a frame goes that no system explains

`profiler_summary` lists systems, which leaves out time no system reports: a system a run condition skips still costs its check and its scheduling, and a frame can also wait outside the main world on the window or the render thread. So the summary also gives each schedule's whole wall time (`schedules`), the frame time spent outside the main world (`outside_main_app_ms`), and `systems: <schedule>` counters with how many systems each schedule holds. A schedule much longer than the systems listed inside it is paying for the ones that did not run.

Four counters say how much UI the renderer draws: `UI nodes drawn`, `UI glyphs drawn`, and of those, `UI nodes clipped out` and `UI glyphs clipped out`, which are cut away entirely by a scroll view or panel edge. The UI renderer rebuilds its vertices for every drawn node and glyph each frame, changed or not, so `bevy_ui_render::prepare_uinodes` follows these counts; clipped-out ones are prepared and then drawn as nothing.

Command buffers are named for the pass that recorded them: `finish_command_buffer: bevy_pbr::cluster::gpu::cluster_on_gpu` rather than one `finish_command_buffer` line for every encoder of the frame.

A parallel query (`par_iter`) is named for what it iterates: `par_for_each: &Aabb where With<Mesh3d>`. Its work runs on worker threads, outside the span of the system that started it, so the query is what tells one apart from another; without it every parallel query in the frame summed into one `par_for_each` line.

Bevy gives a schedule its span when the schedule is created, and `PostUpdate`, `Last` and `RunFixedMainLoop` are made before the profiler's recorder is installed, so their own spans never record. The profiler runs each of them from inside a wrapper schedule of its own, which records under the same name (`schedule: PostUpdate`), so they appear in `schedules` like any other. `main_app_not_in_a_recorded_schedule_ms` gives whatever main-world time no recorded schedule covers after that, which should now be close to nothing. `system_runs_by_crate` counts how many systems each crate starts per frame and what they cost: a crate that starts many systems on an idle frame, each doing nothing, is where run conditions save the most. To see which systems those are, ask for a large `limit` (up to 5000, enough for every system): the list is sorted by time, so the idle ones are at the bottom.

## The Cache screen

The companion watches the open project and keeps its caches in step with it:

- Once a project has opened, every model and material without a current thumbnail gets one. The project opens straight away and they fill in afterwards.
- A model or material added to the project, or changed, gets its thumbnail rendered straight away, so the Assets panel already has it when you open the folder.
- A model or material you delete takes its thumbnail with it.
- The screen shows the project's files and the thumbnail cache's size, with **Render missing thumbnails** to fill it and **Clear thumbnail cache** to empty it.

Thumbnails rendered this way are rendering jobs like any other: they wait while a game plays or a profile records. They also go one at a time and only while nothing else is queued, so the thumbnails of a folder you open in the Assets panel are rendered first.

The companion also lists the project for the editor when it opens, so panels that need the project's files (the Animation workspace's model list, for one) read one list kept current by the file watcher instead of each searching the disk.

## How it works

The companion is `renzora-companion`, a small program that ships beside the editor. It does not contain the engine, so it holds a few megabytes and no graphics card at all while it waits. Because it comes from the same build as the editor they always agree with each other; there is nothing to install or keep in step.

- It never renders your scene. The editor keeps the viewport and the scene.
- Model, material and shape thumbnails need the engine's renderer, which the companion does not have. When there is one to render it starts a **render worker**: the engine, with no window, rendering one model or material at a time with the editor's own capture code. The worker holds the engine's memory and a graphics device while it runs, and stops after 30 seconds with nothing to render. On a long backlog it is replaced by a fresh one every 50 thumbnails, so its memory stays bounded however many models and materials a project has. With **Render Thumbnails** off in the editor's settings, the worker is stopped and no thumbnail is rendered. The Jobs screen says whether it is running.
- Its window is a program of its own, started by the spanner: closing it frees all of the window's memory, so the companion holds only a few megabytes while you are not looking at it.
- While it records a profile it keeps the recording, which for a busy game (the editor itself is one) is about 10 to 15 MB a second, up to two minutes. Its window keeps the last six seconds of that to draw from.
- It talks to the editor over a local connection only the editor's own companion can join.
- If it stops unexpectedly, the editor starts it again, up to three times per session.

Its code ships only with the editor. An exported game carries none of it; a game exported with profiling allowed carries only the small part that sends data.

### Work still done by the editor

Model imports, marketplace installs, images and uploads, and exports are not in this companion yet: the editor does them itself, as it did before there was a companion. Of the table above, the companion runs texture, model, material and shape thumbnails, Rust scripts, virtual geometry and the project's file list.

The earlier companion, a second copy of the engine, still runs all of those. Set the environment variable `RENZORA_COMPANION_SERVER=0` before starting the editor to use it instead; it holds about a gigabyte of memory and a graphics device the whole time.

## Turning it off

Set the environment variable `RENZORA_NO_COMPANION=1` before starting the editor to run it without the companion.

## Related

- [Play Mode](./play-mode)
- [Exporting](../exporting/overview)
