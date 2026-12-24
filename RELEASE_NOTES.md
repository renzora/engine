<!-- r1-alpha8 -->

## Highlights

- **Our own physics engine**: Renzora Physics runs both the 3D and 2D worlds,
  with joints, continuous collision, collision layers, sleeping bodies and large
  piles solved across several threads. A **Vehicle** component turns a model
  into a drivable car, and a plugin can register a different physics engine.
- **Virtual geometry**: models are drawn as GPU-culled clusters with
  per-cluster level of detail, streamed within a memory budget. It covers
  skinned characters, foliage, glass, node-graph materials and terrain.
- **Solari ray tracing is built in**, with quality presets, its own denoiser for
  any ray-tracing GPU, ray-traced glass, and DLSS on NVIDIA cards. DLSS also
  works as an ordinary anti-aliasing method without Solari.
- **Sky and light**: volumetric clouds, a moon with real phases that lights the
  night, sun glare, fog volumes with light shafts, soft shadows, screen-space
  bounce light and planar mirrors.
- **Terrain, rebuilt**: node-graph landscape materials, terrain graphs with
  their own workspace, brushes that really erode, streaming chunks, and a New
  Environment starter with a sculpted landscape.
- **A new particle system**: node-graph `.vfx` effects for 2D and 3D that run on
  the GPU or CPU, with ribbons, mesh particles, collisions, sub-emitters, lights
  and project materials.
- **An animation workspace**: generate a skeleton for a model that has none,
  paint skin weights, sculpt blend shapes, build a face rig with lip sync, and
  animate with IK, onion skinning, a curve editor, blend trees, layers, root
  motion and retargeting.
- **Game UI lives in the scene**: UI elements are entities you select, move and
  edit in the viewport, and can still open as HTML. They gain shapes, gradients,
  shadows, filters, animations, design tokens and the editor's own widgets.
- **2D grows up**: vector shapes with fills, strokes and glow, isometric and
  hexagonal grids, tile palettes from a folder of images, camera follow,
  parallax, one-way platforms, and draw order that follows the Hierarchy.
- **Multiplayer**: a new UDP transport with replicated entities, late joiners,
  responsive owner-moved players, a player spawner and RPCs. Play can start a
  server and extra client windows for you.
- **Rust is the main scripting language**: scripts reach physics, particles,
  networking, HTTP, saves, input rebinding and every game setting, and the
  editor offers to install Rust when it is missing.
- **Plugins can live in your project**, made from a template with File > New
  Plugin and shipped with the game. The editor asks before running a project's
  plugins you have not trusted, and Marketplace plugins can install as signed
  prebuilt binaries instead of compiling.
- **Play runs the real game**, in its own window or inside the Game panel,
  exactly as an exported game runs.
- **A companion app** does thumbnails, script builds and other heavy work
  outside the editor, and holds a full profiler with a timeline, call stacks,
  GPU timings and the causes of slow frames.
- **Video playback** on sprites, 3D screens and game UI, with sound through the
  mixer. Windows only for now.
- **A redesigned launcher and themes**: a picture of each project's main scene,
  new Dark and Light themes, and ten new languages for 30 in all.
- **Export**: a redesigned window, smaller lean builds that leave out what a
  game does not use, signed macOS games, and clear messages on unsupported
  Linux systems.
- **Built on Bevy 0.20** and Rust 1.100, with shaders written in WESL. Shaders
  written for earlier versions keep working.

## Security

- **Zip archives are read with a patched library.** The old one could be tricked
  into overwriting files by a disguised archive, which mattered for plugins,
  updates, imports and exports.
- **The TLS library is updated** past its published advisories.

## Breaking

- **C-ABI plugins no longer load.** Every plugin is now a Rust plugin with full
  access to the engine, compiled for the exact engine build it runs in.
  Reinstall Marketplace plugins, and port your own.
- **Avian is removed.** Projects that used it run on Renzora Physics. Plugins
  use `renzora::physics` in place of `renzora::avian3d` and `renzora::avian2d`.
- **The old Hanabi particle system is removed.** `.particle` files still play,
  converted as they load, and can be saved as `.vfx`.
- **Blueprints visual scripting is removed**, along with `.blueprint` files.
- **Lumen and screen-space GI are removed**; Solari is the engine's global
  illumination. Delete any installed `plugins/solari` copy.
- **Gaussian splatting is removed**, ahead of a rewrite as a Marketplace plugin.
  Scenes keep their splat data.
- **The old game widget kit is removed**, with its `ui_set_*` script actions.
  The `hui_spawn`, `hui_despawn`, `hui_show` and `hui_hide` actions are now
  `ui_spawn`, `ui_despawn`, `ui_show` and `ui_hide`.
- **VR Headset play is removed** from the Play menu.
- **2D draw order follows the Hierarchy.** Transform Z no longer layers 2D
  objects, so check the order in existing 2D scenes.
- **The post-process plugin API is replaced.** `#[post_process]` and
  `PostProcessPlugin<T>` are gone; an effect is one `.wesl` file on a Post
  Process component.
- **Separate TAA, FXAA and SMAA components are replaced** by one Anti-Aliasing
  component on the camera.
- **Plugins import the UI framework as `renzora::ui`**; the `renzora_ember` name
  is gone.

## Contributors

- **Lucas Mundim** ([#100](https://github.com/renzora/engine/pull/100),
  [#114](https://github.com/renzora/engine/pull/114),
  [#118](https://github.com/renzora/engine/pull/118)): plugins built for another
  engine refused before they load, and a window name desktops can match
- **AidenKim923** ([#121](https://github.com/renzora/engine/pull/121)): Korean
  and other IME input in text fields, game UI and the code editor
- **bourdeau** ([#131](https://github.com/renzora/engine/pull/131),
  [#133](https://github.com/renzora/engine/pull/133)): camera and gizmo fixes on
  Wayland
- **Drima-code** ([#112](https://github.com/renzora/engine/pull/112),
  [#113](https://github.com/renzora/engine/pull/113)): Duplicate copies every
  component, and colliders fit rotated shapes on load
- **paddor** ([#122](https://github.com/renzora/engine/pull/122)): faster model
  and web archive loading
- **SuperSuperPepper** ([#109](https://github.com/renzora/engine/pull/109)):
  copying project-relative paths from the Assets panel
- **AdamNeverwas** ([#134](https://github.com/renzora/engine/pull/134)): a Rust
  script compiling fix
- **user0224666** ([#120](https://github.com/renzora/engine/pull/120)): a
  correction to the contributing guide

Thank you to everyone who tested nightlies and reported problems.
