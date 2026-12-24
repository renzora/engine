# Renzora Engine `r1-alpha8`

## 2026-12-24 00:08
- feat(terrain): a new terrain is sand-coloured instead of grey
- fix(terrain): a low sun no longer leaves a blown-out white strip across a new terrain

## 2026-12-23 22:37
- fix(marketplace): closing an item, or clicking anything in it, no longer closes the Marketplace too

## 2026-12-23 22:24
- fix(plugin): a plugin that uses the same macro library as the engine builds again, including JavaScript

## 2026-12-23 11:06
- fix(2d): clicking a transparent part of a sprite selects it when there is nothing else under the cursor

## 2026-12-22 06:40
- fix(runtime): a game that pauses itself on its title screen no longer keeps its scene and menu hidden

## 2026-12-22 00:43
- feat(plugin): plugins live in the project's `plugins/` folder by default, or beside the editor for all projects
- feat(plugin): opening a project asks before running plugins you have not trusted
- feat(plugin): **File > New Plugin** makes a plugin in the project from one of five templates
- feat(plugin): Settings > Editor > Plugins lists the project's plugins apart from yours and moves a plugin between the two
- feat(plugin): Settings > Editor > Plugins offers to add a scripting language's plugin to a project whose scripts need it
- feat(code-editor): **Build Plugin** compiles the open plugin, as does saving, and Play uses the new build
- feat(code-editor): errors in Rust files are marked on their lines
- feat(marketplace): **Use in all projects** chooses where a plugin is installed
- feat(export): the project's plugins ship with the game, and a note names any the project is missing

## 2026-12-21 22:02
- chore(companion): the companion window uses wgpu 31, the same version as the engine

## 2026-12-21 21:53
- fix(code-editor): Backspace in a line's indent removes a whole tab instead of one space

## 2026-12-21 21:25
- fix(companion): a Rust script build no longer waits for a free worker behind thumbnail renders

## 2026-12-21 21:13
- feat(hierarchy): rows sit closer to the left edge, and an **Indent Spacing** slider in Settings adjusts the indent

## 2026-12-21 21:09
- feat(code-editor): `Ctrl+G` jumps to a line, and the shortcut can be changed in Settings
- feat(code-editor): each open file keeps its own undo history, cursor, scroll and folds when you switch tabs
- fix(code-editor): closing a tab with unsaved changes asks before discarding them
- fix(code-editor): clicking a row in the Problems panel goes to its line, opening the file if it is closed
- fix(code-editor): clicking a file tab puts the keyboard in that file
- fix(code-editor): editing a file keeps its final line break and its Windows line endings

## 2026-12-21 12:43
- chore(bevy): updated to the latest Bevy, which brings wgpu 31
- chore(dlss): DLSS now uses NVIDIA's SDK release 310.9.16; the editor's **Install DLSS** button fetches the matching libraries

## 2026-12-21 11:44
- fix(import): a model imported inside the project, or installed from the marketplace, keeps its animations as `.anim` clips

## 2026-12-21 11:32
- fix(animation): imported characters animate again; their `.anim` clips had stopped loading

## 2026-12-16 11:19
- fix(physics): shapes a script spawns during Simulate no longer get the editor's default static collider
- fix(scripting): component names with generic arguments read whole (`MeshMaterial3d<StandardMaterial>`) in reflection and script lookups
- fix(scripts): the example spawners build around their manager, turret bolts fly and expire, toggle_light restores the lamp's brightness, and the fog scripts write the World Environment's fog

## 2026-12-16 11:00
- feat(editor): the Scene workspace docks Assets under the Hierarchy and the Timeline, Console, Mixer, Shapes, Tilemap and Sprite Anim tabs under the viewport, and the global bottom panel starts empty

## 2026-12-15 17:56
- feat(scripting): a script can recolour or fade its mesh with the `set_material_color` action
- feat(scripting): a script can shake the game camera with the `screen_shake` action
- feat(scripting): a script can change a light's brightness and colour with `set_light_intensity` and `set_light_color`
- feat(ui): a script can rewrite a UI label with the `ui_set_text` action
- fix(console): `clog_*` lines from a game started with Play now show in the editor's Console
- feat(physics): a shape spawned with `NoDefaultCollider` no longer gets the editor's default collider

## 2026-12-15 16:59
- fix(launcher): template cards crop their pictures instead of stretching them, keep the price badge readable over busy art, and cut descriptions at a word
- feat(launcher): template cards light their edge on hover, with a quieter outlined "Use this template" button
- fix(launcher): template pictures keep the card's rounded top corners
- feat(launcher): a template card shows its author on the picture, and a price only when it is not free

## 2026-12-15 14:56
- fix(ci): the test and clippy gates pass on `main` again

## 2026-12-15 12:54
- fix(scripting): a game event sent by one Rust script now reaches the other Rust scripts' `Event` hook

## 2026-12-15 00:58
- fix(animation-editor): deleting a timeline track no longer panics with an out-of-bounds index when the layout's rows haven't yet rebuilt around the shrunken clip (#132)
- fix(shell): Save & Close (and Save & Open) now save every dirty scene tab, not only the active one, so closing with a background scene dirty no longer silently abandons the exit (#130)

## 2026-12-15 00:09
- feat(companion): the Render tab's nodes carry a category strip, a prominent ms number and a cost bar showing the pass's share of a 16.67 ms frame
- feat(companion): the Render tab fits the viewport width and wraps a wide wave onto a second row instead of scrolling horizontally off-screen

## 2026-12-14 23:23
- chore(nix): the devShell uses the current nixpkgs library attribute names (libx11 and friends), so `nix develop` no longer prints xorg deprecation warnings on every entry
- chore(video): dead-code warnings on non-Windows builds are silenced, because the items are constructed only by the Windows Media Foundation decoder

## 2026-12-14 21:28
- feat(xtask): `cargo renzora shell` drops into the flake's devShell interactively on any host with Nix installed, so plain `cargo check` / `clippy` / `test` work from that shell without a `.envrc` or `direnv`

## 2026-12-14 14:45
- feat(editor): the Scripting workspace defaults to Hierarchy over Assets on the left and Shader Preview over Problems on the right, so the project tree and diagnostics are visible without opening a bottom panel

## 2026-12-14 14:22
- fix(companion): the companion window opens on Wayland/NixOS where glow's glutin context-negotiation failed to find a matching GL config

## 2026-12-14 13:05
- feat(xtask): `cargo renzora` on NixOS enters the repo's flake devShell automatically, so `git clone` and `cargo renzora` is the whole setup

## 2026-12-14 05:04
- fix(editor): a gizmo Grab tracks the cursor one-to-one in screen space, so the mesh stays under the pointer at any camera distance, and the cursor is visible on the mesh throughout the drag

## 2026-12-13 18:17
- fix(editor): a gizmo grab, rotate or scale on Wayland no longer logs a cursor-position error during the gesture
- fix(camera): a Wayland look-drag in a session with only `WAYLAND_SOCKET` no longer logs the cursor-position error

## 2026-12-13 10:23
- fix(camera): a viewport look-drag on Wayland no longer logs a cursor-position error every frame

## 2026-12-11 21:38
- fix(render): auto exposure looks as it did before the Bevy update, instead of about two stops brighter and lifting night scenes

## 2026-12-11 21:07
- chore(engine): updated to the latest Bevy
- perf(engine): moving entities in large scenes costs less, from Bevy's faster transform propagation
- feat(solari): reflections and bounced light sample textures at the right mip level, so distant detail shimmers less
- feat(solari): the reference path tracer tints sunlight through the sky's atmosphere
- fix(animation): an animation started from a script shows its first pose instead of skipping it

## 2026-12-11 20:09
- perf(video): video frames are uploaded in the decoder's compact format and turned into colour on the GPU

## 2026-12-11 19:50
- perf(video): videos taller than 1080 rows are scaled down while they decode, with a Max Height setting to change it

## 2026-12-11 19:36
- perf(video): a video's frames are moved to the GPU instead of copied, much faster for 4K video

## 2026-12-11 19:30
- feat(editor): the Video Player's Bus is a dropdown of the project's mixer buses

## 2026-12-11 19:24
- fix(video): a video on a blockout plane shows once across instead of repeating with the plane's size

## 2026-12-11 17:33
- feat(video): a video's sound plays on a mixer bus in step with its picture, with its own volume and mute

## 2026-12-11 17:20
- feat(video): a video plays on a 3D mesh, or on one named material slot of a model such as a TV's screen
- feat(editor): a Video Player inspector card, with a status line saying what is playing or why nothing is

## 2026-12-11 17:07
- fix(ui): a game UI picture or video sits inside its box's border and padding and keeps its proportions, as bevy_ui draws it

## 2026-12-11 17:01
- fix(engine): a scene with a playing video, or any image rewritten every frame, finishes loading instead of staying black

## 2026-12-11 15:59
- feat(video): a Video Player component plays video files with the platform's own decoders (Windows for now), shown on a sprite, a Shape 2D or a game UI `<video>`

## 2026-12-11 14:40
- feat(ui): `mix_blend_mode` in game UI blends a box with the UI under it, or with the game picture under it when it ends in `game`
- feat(shapes): Shape 2D has a Blend mode (add, multiply, screen, darken, lighten, overlay, difference)

## 2026-12-11 13:08
- feat(ui): `border_style="dashed"` and `"dotted"` in game UI, and dashed or dotted strokes on Shape 2D

## 2026-12-11 12:48
- feat(ui): game UI draws each corner of a four-value `border_radius` on its own, and Shape 2D rectangles take per-corner `corners`

## 2026-12-11 12:43
- feat(ui): `shadow="inset ..."` casts a shadow inside a box, and Shape 2D's shadow has an Inset toggle

## 2026-12-11 12:13
- feat(ui): `backdrop_filter="blur(16px)"` turns a box into frosted glass over the game behind it

## 2026-12-11 11:46
- feat(ui): `filter="grayscale(1) brightness(0.6)"` greys or dims a box and everything inside it

## 2026-12-11 11:41
- feat(ui): `text_outline` strokes every letter and `text_gradient` fills text with a gradient

## 2026-12-11 11:36
- feat(ui): a box with a `shape` and `overflow="clip clip"` masks its children to that shape

## 2026-12-11 11:24
- fix(ui): a `<camera_view>` shows its camera's picture instead of staying blank when that camera is not the default one

## 2026-12-11 11:16
- fix(ui): a rounded box that clips its children cuts them to its rounded corners instead of square ones

## 2026-12-11 10:59
- fix(ui): `on_press="{prop}"` inside a component sends the event its caller names

## 2026-12-11 10:56
- fix(ui): an imported component is named after its file in the hierarchy instead of the markup in its slot

## 2026-12-11 10:47
- fix(ui): a scene UI element written as a component is saved with the scene and shows in the game
- fix(ui): an icon or name written as `{prop}` inside a component takes the property's value
- fix(ui): content written inside a component's slot draws in document order, so a label is no longer covered by a shape written before it

## 2026-12-11 10:17
- fix(ui): clicks reach UI on a 3D sign in a game with viewport stretch on
- fix(ui): a box hidden by its `show` condition on a 3D sign no longer flashes its text in the corner for a frame

## 2026-12-11 10:09
- fix(ui): a `<range>` element reads `low` and `high` in its `min` and `max`, like the other number widgets

## 2026-12-11 10:07
- fix(ui): markdown `**bold**` text is drawn bold and `*italic*` text italic, not just in another colour
- fix(editor): the pivot distance label no longer floats over a panel covering the viewport

## 2026-12-11 10:04
- fix(ui): a box hidden by its `show` condition no longer flashes its text in the corner for a frame

## 2026-12-11 09:44
- fix(ui): a mesh-mode world canvas lies flat on its panel instead of leaning further out toward the bottom
- fix(editor): the viewport's pivot distance label is no longer saved into the open scene

## 2026-12-11 01:04
- fix(runtime): a 3D game with viewport stretch on renders its scene instead of a black screen

## 2026-12-11 00:50
- fix(ui): widget elements in a loaded scene no longer show their widget twice

## 2026-12-11 00:36
- feat(ui): the script actions `hui_spawn`, `hui_despawn`, `hui_hide` and `hui_show` are renamed `ui_spawn`, `ui_despawn`, `ui_hide` and `ui_show`
- feat(ui): a `ui_toggle` script action hides a named box when it shows and shows it when hidden

## 2026-12-11 00:32
- fix(ui): text written inside a widget tag, such as `<badge>New</badge>`, now shows on the widget
- fix(ui): list widgets accept their entries as `options`, like the choice widgets
- fix(ui): text on a mesh-mode world canvas no longer rebuilds its glyphs every frame
- fix(profiler): a profiler summary keeps its per-thread lists to the requested limit

## 2026-12-11 00:10
- fix(ui): UI particle effects on a mesh-mode world canvas sit on their own element instead of floating in front of the panel

## 2026-12-10 23:22
- feat(ui): UI particle effects play on a world canvas in mesh mode
- feat(ui): `renzora::ui::shape::ShapeTexturePremultiplied` draws a premultiplied texture without dark edges

## 2026-12-10 23:14
- feat(ui): a world canvas has a Lit toggle that shades it by the scene's lights
- fix(ui): text on a mesh-mode world canvas keeps its weight, letter spacing and wrapping, and a box laid over it hides it

## 2026-12-10 22:20
- feat(ui): a world canvas in mesh mode draws its UI with the same shapes as a screen canvas (corners, borders, gradients, pictures), sharp at any distance
- feat(ui): `renzora::ui::shape::ShapeIn3d` draws a 2D shape in the 3D scene

## 2026-12-10 21:50
- fix(scripting): what a Rust script draws in its `Draw` hook shows on its canvas (it was cleared every frame)

## 2026-12-10 21:41
- fix(ui): a script on a UI Canvas draws on a `<canvas>` element inside it again
- fix(ui): a `.html` template that does not load says so in the Console instead of leaving its canvas empty

## 2026-12-10 21:20
- refactor(ui): the editor no longer rewrites `.html` files when UI is edited; a live template is edited in its file, and edits aimed at its nodes say so in the Console

## 2026-12-10 21:10
- feat(2d): 2D shapes have an Arc kind (a pie slice, or a band of a ring), with Pie Slice and Arc in the Shape Library
- refactor(ui): script drawing (`on_draw`) is drawn with 2D shapes, and the old UI shape widget components are removed

## 2026-12-10 20:34
- refactor(ui): the UI framework crate `renzora_ember` is renamed `renzora_ui` (and its editor crate `renzora_ui_editor`); scenes saved with the old name still load

## 2026-12-10 20:23
- fix(ui): a world-space canvas and a template draw free polygon outlines (`shape="polygon(...)"`) instead of a rectangle

## 2026-12-10 19:49
- feat(ui): a `.html` template given to a canvas is imported as UI elements in the scene, in the editor and in a game, including templates opened with `hui_spawn`
- feat(ui): the canvas inspector's Template slot is now Import HTML, an undoable import, and the Convert to Entities button is gone

## 2026-12-10 19:31
- feat(ui): a world-space canvas shows the UI elements under it, so a canvas built in the editor can be switched to world space, and saved world canvases convert to elements on load

## 2026-12-10 18:08
- refactor(ui): the old game widget kit is removed (its widget data, style and theme components, their inspector entries and the unused `ui_set_*` script actions); game UI is built from markup
- fix(ui): dragging a UI node to a new parent in the hierarchy no longer resets its position and size
- feat(ui): UI nodes in the hierarchy show an icon for what they are (text, image, button, gauge and so on) instead of all showing a container

## 2026-12-10 16:43
- feat(ui): world-space UI canvases are drawn by the 2D shape renderer, with every shape a screen canvas has
- feat(export): a game with game UI always keeps 2D rendering, which draws its UI
- refactor(ui): the older game UI renderer is removed, along with the export's nine UI shape toggles

## 2026-12-10 15:41
- feat(ui): Bevy's editable text fields, with their selection, caret and placeholder, no longer keep a game UI canvas on the older renderer
- feat(ui): a `<viewport>` camera view no longer keeps a game UI canvas on the older renderer
- feat(ui): gauges, knobs, line charts, sparklines, waveforms, the colour picker and the curve editor are drawn by the 2D shape renderer
- fix(ui): colour emoji in 2D-drawn game UI keep their own colours instead of taking the text colour

## 2026-12-10 13:50
- feat(ui): sliced, tiled, cropped, flipped and sprite-sheet images no longer keep a game UI canvas on the older renderer
- feat(ui): the palette's shape widgets and script canvases are drawn by the 2D shape renderer
- feat(2d): `ShapeTextureRegion` draws part of a shape's texture, flipped or nine-sliced

## 2026-12-10 13:18
- fix(ui): a UI template that does not parse is reported with its line number and the line itself, as plain text in the Console
- refactor(ui): the markup loader and parser are split into modules by concern, and an unused per-widget style sheet is removed

## 2026-12-10 12:14
- refactor(ui): the HTML markup parser is part of `renzora_ember`, and the vendored `bevy_hui` crate is gone
- refactor(editor): the editor's window-state types moved from `renzora_ui` into `renzora_shell_api`, and the `renzora_ui` crate is gone

## 2026-12-10 11:48
- refactor(ui): a new UI contract, `renzora_ui_api`, holds canvases, UI elements and 2D shapes; plugins reach shapes at `renzora::ui::shape` instead of `renzora::shape`

## 2026-12-10 10:55
- feat(ui): design tokens in `ui/tokens.toml`, usable in any UI attribute as `$name`, with per-theme overrides
- feat(ui): `class="card"` and `text_style="$type.h1"` apply a named set of attributes kept in `ui/tokens.toml`
- feat(ui): a component path starting with `./` or `../` counts from the folder of the template that uses it, including when a template is converted to scene entities

## 2026-12-10 10:44
- fix(ui): a shape with a hover glow is drawn at its own size, not stretched over the room kept for the glow
- fix(ui): text written inside a component shows once, not twice, in a UI still built from its template
- fix(ui): an unknown UI tag is reported in the Console with the tag it most likely meant
- fix(ui): the Console says when a UI template cannot become scene entities, and why
- fix(ui): a component whose file cannot be loaded says so in the Console instead of leaving its box silently empty
- fix(ui): what is written inside a component is not lost when its template becomes scene entities
- fix(ui): a switch, checkbox or toggle also starts on with `checked="true"` or `value="true"`
- fix(inspector): the scene entity count includes game UI elements
- fix(ui): a style prefix the parser does not know no longer applies its value all the time

## 2026-12-09 20:57
- fix(ui): game UI shapes no longer disappear from the viewport after pressing Play or switching to the Game tab and back

## 2026-12-09 20:32
- fix(ui): a particle effect's Scale in game UI now makes its particles bigger, not only spreads them out

## 2026-12-09 19:29
- feat(ui): particle effects in game UI, by dragging a `.vfx` onto the UI or with a `particles` attribute on any element
- feat(particles): a 3D effect can be drawn flat by the 2D renderer

## 2026-12-09 18:48
- fix(ui): hovering a top-level UI group no longer outlines the full-screen root around it

## 2026-12-09 13:55
- fix(ui): hovering or clicking between a UI group's children now picks the group instead of the background behind it

## 2026-12-09 12:55
- fix(2d): a shape's halfway dots now show a resize cursor, and the Add Point tool a crosshair on the outline

## 2026-12-09 12:47
- fix(ui): the viewport toolbar's point tools start editing a UI element's outline, and none shows as active until they do
- fix(ui): undoing or cancelling a UI element's shape edit no longer leaves a stray selection frame at the 2D view's origin

## 2026-12-09 12:35
- feat(ui): a ✓ and ✕ bar above a UI element's outline while editing its points keeps or cancels the edits
- fix(ui): hover outlines no longer light up round a UI element and its children while its points are being edited

## 2026-12-09 12:27
- feat(ui): a UI element's points show only after Edit Points, with its selection box hidden until editing ends
- feat(ui): finishing a UI element's point edits fits its box to the outline

## 2026-12-09 11:42
- feat(ui): a UI element's shape is a Shape 2D card in the Inspector, and its points can be dragged, added and curved in the 2D view
- feat(ui): `shape="ellipse"` and `shape="polygon(...)"` (CSS clip-path points) for UI boxes

## 2026-12-09 11:09
- fix(2d): a shape changed late in the frame, such as a game UI box after a zoom step, now redraws that frame instead of the next

## 2026-12-09 09:23
- fix(editor): zooming the 2D view no longer flashes an oversized copy of the game UI for a frame

## 2026-12-08 22:41
- fix(ui): two-value `padding`, `margin`, `border` and `border_radius` follow CSS order (vertical, then horizontal), so the bundled templates' buttons are no longer tall and narrow
- fix(editor): moving a UI element no longer replays its entrance animation
- fix(editor): game UI text stays sharp when the 2D view is zoomed in
- fix(editor): a UI element named like its own text (`welcome` around `WELCOME`) keeps its name when imported

## 2026-12-08 22:23
- fix(ui): text in a UI template decodes HTML entities such as `&amp;` and `&lt;` instead of showing them as written
- fix(editor): two-value padding, margin and corner radius typed in the Inspector no longer flip when the UI rebuilds

## 2026-12-08 21:49
- feat(editor): a Game UI button on the viewport toolbar (`Ctrl+U`) shows or hides game UI in both the 2D and 3D views
- fix(editor): game UI in the 2D view no longer jumps for a frame when zooming

## 2026-12-08 21:26
- feat(editor): in the 2D view, game UI sits inside the game window's outline and pans and zooms with the scene

## 2026-12-08 14:58
- feat(ui): screen game UI is drawn by the 2D shape renderer, so its boxes have smooth edges, multi-colour gradients and several shadows
- feat(api): `renzora::shape` adds `ShapeTexture`, `ShapeClip`, `ShapeBuildSet` and `ShapeRenderer`
- fix(2d): parallax backgrounds follow the game camera rather than a UI overlay camera

## 2026-12-08 13:58
- feat(2d): 2D shapes have smooth edges at any zoom
- feat(2d): 2D shapes gain Star, Skew and Chamfer kinds, and a Turn for regular polygons
- feat(2d): 2D shape gradients can be conic and have several colours, and a stroke can have its own gradient
- feat(2d): a 2D shape can have several drop shadows
- feat(api): `renzora::shape` gives scripts and plugins the 2D shape component

## 2026-12-08 13:23
- fix(ui): opening a scene whose canvas has a UI template no longer shows the UI twice, side by side

## 2026-12-08 13:00
- feat(ui): game UI elements can play animations with `animate`, `hover:animate` and `pressed:animate`, from 24 built-in presets
- feat(ui): `hover:` and `pressed:` can now scale, lift, rotate, fade and glow an element, and change a text's colour
- feat(ui): game UI text takes a font family with weight, style and width, plus letter spacing, line height, case and wrapping
- feat(ui): `opacity` fades a game UI element and everything inside it
- feat(ui): gradients take colour stop positions and a `conic` kind, and `shadow` takes several shadows
- feat(ui): `<camera_view camera="...">` shows a scene camera's live picture inside the game UI
- feat(editor): the Inspector shows Typography and Effects sections for game UI elements
- fix(editor): dropping an element from the UI palette onto an empty canvas adds it

## 2026-12-08 12:35
- fix(ui): a `font="..."` on a UI text is used instead of being ignored

## 2026-12-08 12:19
- fix(ui): game UI text is no longer resized or restyled by the editor's own font settings

## 2026-12-08 11:56
- fix(ui): scene UI paints in the order it is written, so a backdrop no longer covers what follows it
- fix(ui): a widget dragged from the UI Widgets panel onto an empty canvas is added to it
- fix(ui): gradient-filled and shaped UI elements can be clicked to select them in the viewport
- fix(ui): Inspector edits to a scene UI element's text, font size and colours are kept when the scene is saved

## 2026-12-08 11:37
- feat(ui): a scene opened with UI Template canvases turns them into scene UI
- feat(ui): a `<for>` list works in scene UI, repeating its elements per group member in the game
- feat(ui): `hui_spawn` and `hui_despawn` open and close UI prefabs as well as templates
- fix(ui): converted template text that used a `<property>` is no longer named after the placeholder

## 2026-12-08 11:22
- fix(ui): UI changed while the viewport was hidden behind another tab is drawn when the viewport comes back

## 2026-12-08 10:58
- feat(ui): a canvas's scene UI opens as HTML in the code editor, and saving it updates the scene
- feat(ui): Export HTML writes a canvas's scene UI to a template file

## 2026-12-08 10:14
- feat(ui): game UI is selected, moved, resized and turned right in the Scene viewport, over the scene
- refactor(ui): the UI Editor panel and UI workspace are gone, and UI Widgets is a tab behind the Hierarchy

## 2026-12-08 09:56
- feat(2d): the Shapes panel has a 2D tab of shapes to drag into the 2D view
- fix(ui): changing a UI element's Position in the inspector is kept

## 2026-12-08 09:27
- feat(ui): game UI elements can be scene entities, saved with the scene and edited in the hierarchy and inspector
- feat(ui): Convert to Entities turns a canvas's UI template into elements in the scene
- fix(ui): moving, resizing or turning a scene UI element in the UI Editor is kept and can be undone

## 2026-12-08 08:31
- feat(ui): game UI boxes can be hexagons, diamonds, octagons, stars, polygons, cut-corner panels and slanted tabs with `shape="..."`
- feat(ui): game UI boxes take `glow`, `border_gradient`, `rotate` and `scale`, and shaped images crop to their shape
- fix(ui): `overflow`, `zindex`, `global_zindex`, `outline` and `text_shadow` in game UI templates now take effect

## 2026-12-08 07:56
- fix(editor): number fields with only a lower or upper limit drag by small steps everywhere instead of jumping by huge amounts

## 2026-12-08 07:53
- fix(2d): dragging a shape's sizes, offsets, stroke, glow, blur and tiling fields moves by small steps instead of racing to huge values

## 2026-12-08 07:01
- feat(2d): shapes get a gradient fill, stroke, glow, drop shadow, opacity and rounded corners

## 2026-12-08 06:49
- fix(2d): clicking a shape point to pick it no longer nudges it onto the grid

## 2026-12-08 06:36
- feat(2d): shape tools on the viewport toolbar: Edit, Add Point anywhere on the outline, Curve and Delete Point

## 2026-12-07 09:26
- feat(2d): shape points curve like vector paths, with Sharp, Auto, Smooth and Corner points and handles dragged in the 2D view
- feat(2d): the selected shape point's position and type are on the Shape 2D card
- fix(editor): inspector rows that apply only to some values appear and disappear as soon as that value changes

## 2026-12-07 08:46
- feat(2d): the cursor turns to a resize arrow over a shape's points and size handles, and a copy arrow over the dots that add a point
- feat(plugin): a 2D overlay holding the pointer can set the cursor through `OverlayHover2d::set_cursor`

## 2026-12-07 08:12
- fix(editor): the 2D rulers and selection outline stay on the grid and the object while the window or a panel is resized
- feat(2d): a selected shape is outlined round its own edge instead of a box

## 2026-12-07 07:43
- feat(2d): Rectangle 2D, Circle 2D and Polygon 2D shapes, filled with a colour or a repeating texture
- feat(2d): a polygon's points are dragged, added and removed in the 2D view, and its outline becomes a collider in one click
- feat(plugin): `OverlayHover2d` is kept per owner, so several 2D overlays can claim the pointer without overwriting each other

## 2026-12-06 21:16
- fix(editor): selecting many entities at once logs a short summary instead of every id
- fix(editor): Add Entity no longer lists the Environment category twice
- fix(editor): category counts in Add Entity and Add Panel follow the search
- fix(editor): clicking a category near the bottom of a picker's sidebar highlights that category

## 2026-12-06 19:43
- fix(editor): the title bar and status bar drop their least important items on a narrow window instead of drawing them over each other
- feat(editor): vector fields in the inspector move their label above the X/Y/Z boxes when the panel is narrow
- feat(plugin): a status-bar segment can set a priority for how long it stays on a narrow status bar

## 2026-12-06 19:20
- feat(editor): the Light theme is now a warm paper palette with a clay accent
- fix(editor): a selected hierarchy row's name is readable on the Light theme

## 2026-12-06 18:37
- fix(editor): text boxes on the launcher take clicks and typing again, with the caret beside the text
- fix(editor): the language picker fills all three columns
- feat(editor): the launcher lists plugins and builds one per row, and templates three across in a scrolling list
- feat(editor): the loading screen shows a larger percentage with the megabytes read beside the current step

## 2026-12-06 18:23
- fix(editor): the loading screen's progress and percentage show only the loader's real progress, with no timed creep or smoothing

## 2026-12-06 18:16
- feat(editor): the loading screen's ribbons fill with light as a project loads, under its name and the current step

## 2026-12-06 16:09
- feat(editor): the launcher's New project and Open project buttons sit centred under the project tiles
- feat(editor): the launcher has its own language picker, with larger tiles and a search box
- feat(editor): the sign-in panel takes the launcher's look when opened from the launcher
- feat(editor): Templates cards show the template's picture
- feat(editor): Plugins cards are redesigned, with the creator, price and a compact button
- feat(editor): the Updates page has titled Settings and Every build cards
- fix(editor): text boxes on the launcher no longer draw the editor's grey box inside the search pill
- fix(editor): the Dev mode switch on Updates is round when turned on
- fix(editor): scrollbars on the launcher stop short of the bottom strip

## 2026-12-06 15:51
- feat(editor): the launcher shows two rows of equal project tiles, a click opens a project, and the heading follows the tile under the cursor

## 2026-12-06 15:43
- feat(editor): the launcher's project tiles swell as the cursor nears them
- feat(editor): the launcher's Projects heading is the selected project's name, with when it was last saved and where it lives above it

## 2026-12-06 15:28
- feat(editor): the launcher's cards are frosted glass that blurs the animated sky behind them

## 2026-12-06 14:54
- feat(editor): the launcher's Plugins, Updates and Changelog lists scroll inside their section with a launcher-coloured scrollbar
- fix(editor): the launcher's changelog notes use the card's full width instead of wrapping one word to a line

## 2026-12-06 14:49
- feat(editor): launcher sections each fill the window and its links glide between them with no scrolling, and long lists turn pages with arrow buttons
- feat(editor): the launcher's top bar drops the logo and version and shows the language's name beside the globe
- feat(editor): the launcher's bottom strip drops the update note and shows the GitHub star count in brackets

## 2026-12-06 14:39
- feat(editor): the launcher is one scrolling page whose top-bar links scroll to each section, and New project sits beside Open project as its own button

## 2026-12-06 14:05
- feat(editor): the launcher shows the selected project's picture sharp and clear across the whole window, from a full-size picture saved with the scene

## 2026-12-06 13:57
- feat(editor): the launcher's projects sit in one row sized to the window, with an All projects tile, arrow-key selection and the selected project's picture behind the page

## 2026-12-06 13:48
- feat(editor): launcher project tiles wrap onto more rows instead of scrolling sideways, and the launcher's cards and text are darker violet and lavender rather than grey

## 2026-12-06 13:35
- fix(editor): the launcher's background animates on ultrawide and 4K displays unless Launcher Effects is set to Reduced
- feat(editor): the launcher's pages, top bar and bottom strip follow the new design, with real font weights, plugin filters and a redrawn Updates page
- feat(editor): launcher project tiles show a picture of the project's main scene, and colours when it has never been saved

## 2026-12-06 12:40
- feat(editor): a redesigned launcher with page tabs, a greeting, large project tiles and frosted cards over drifting ribbons of light
- feat(editor): the loading screen shares the launcher's ribbon backdrop

## 2026-12-06 10:10
- feat(editor): a redesigned project loading screen, where each texture pops into a mosaic as it decodes beside a live feed of every load step

## 2026-12-06 09:27
- docs: an API Reference section with a page for every engine API, every name under `renzora::`, and every script function
- feat(xtask): `cargo renzora api-docs` regenerates the script function reference from the staged engine

## 2026-12-06 09:11
- fix(runtime): a loading scene is no longer drawn for a frame before the loading screen; only global scenes show until it has loaded
- feat(runtime): Show Scene While Loading, a project setting scripts can also change, lets a see-through loading screen show the level arriving

## 2026-12-06 08:21
- fix(export): a lean export keeps the Bevy features a linked plugin uses, so plugins that draw gizmos (such as Parkour) compile into the game again

## 2026-12-06 07:13
- fix(physics): characters no longer fall through a large level at the start of a game, because physics waits until the level's mesh collider is built while scripts keep running

## 2026-12-06 06:07
- fix(release): a nightly is published for every platform that built, instead of being held back when one platform fails
- fix(release): macOS notarization retries when Apple's notarytool crashes while waiting
- feat(release): a failed engine build re-runs its failed jobs once automatically, uploading plugins and notifying the website only for what the first attempt missed

## 2026-12-05 14:54
- fix(sdk): Rust scripts and native plugins link again on hosts without `/lib64` or `/usr/lib64` (NixOS, trimmed containers), because the staged SDK's GNU ld linker scripts are rewritten to resolve through its own `-L native/<n>` path

## 2026-12-05 10:45
- fix(inspector): scrolling past a large section such as Terrain no longer makes the inspector jump up and down

## 2026-12-05 09:52
- fix(code-editor): clicking outside the code editor takes typing focus away from it, so WASD in the viewport no longer types into an open script
- feat(code-editor): the Minimap toggle now shows a minimap of the file, which you can click or drag to scroll
- fix(camera): the mouse pointer no longer flashes at a stray spot for a frame when you let go of a right-drag in the viewport

## 2026-12-05 06:33
- fix(runtime): a 3D game with a render scale below 1 no longer walks its whole scene for 2D draw order every frame
- feat(bench): `pack_game` packs a project into a game's rpak without the editor, for benching a shipped game

## 2026-12-05 05:55
- perf(render): cameras inactive for two seconds give back their render textures instead of keeping them all session

## 2026-12-05 05:42
- feat(bench): each step lists every camera at the end of its recording in `cameras.txt`

## 2026-12-05 05:39
- perf(marketplace): store thumbnails nothing is showing are freed after 30 seconds instead of staying on the GPU all session

## 2026-12-05 05:22
- feat(profiler): live GPU object counts (textures, buffers, views, bind groups) are recorded as counters and shown by the bench
- feat(bench): each step writes the memory breakdown at the end of its recording to `memory.txt`

## 2026-12-05 05:06
- perf(viewport): the viewport no longer paints a background under its scene image

## 2026-12-05 04:53
- perf(render): SSAO switches off on cameras drawing SSIL, whose own occlusion replaces it
- feat(ssil): occlusion defaults to 0.5, since it is now the camera's only ambient occlusion
- feat(ui): `RENZORA_UI_OVERDRAW=<file>` reports which UI nodes paint how much of the window

## 2026-12-05 04:31
- perf(render): virtual geometry no longer rebuilds its mesh list every frame when the scene's models have not changed
- perf(render): virtual geometry finds each material's pipelines without allocating every frame
- perf(terrain): grass makes its view bind group once instead of once per view every frame
- perf(clouds): the cloud sky probe no longer makes a buffer and bind group on frames it does not march

## 2026-12-05 03:42
- perf(profiler): the companion names sampled call stacks, so the game being profiled no longer loads its own symbols
- feat(bench): `cargo renzora bench` records without call-stack sampling unless `--sample` is passed

## 2026-12-05 03:22
- perf(profiler): call-stack sampling names each function once, no longer reloads symbols every second, and no longer grows the engine's memory while recording
- feat(profiler): profiles show the CPU used by threads that record no spans, including the profiler's own

## 2026-12-05 02:34
- feat(profiler): profiles sample every thread's call stack 250 times a second on Windows
- feat(profiler): profiles show what each thread waited on, including lock contention by the function that took the lock
- feat(profiler): run as administrator, profiles record exact context switches and per-thread hardware counters
- feat(profiler): profiles count frees per system and list large allocations still alive with the stack that made them
- feat(profiler): log lines written while recording travel with their frame
- feat(profiler): profiles keep a small picture of the window four times a second
- feat(companion): the Profiler screen shows the sampled functions and waits in view, the window's picture, log marks on the timeline and a source view

## 2026-12-05 01:41
- perf(profiler): recording a profile no longer allocates new event buffers every frame
- fix(profiler): a thread's time inside systems no longer counts the schedule wrappers, so the main thread is no longer reported as stalled

## 2026-12-05 00:26
- feat(profiler): profiles show how many heap allocations each system makes per frame
- feat(profiler): profiles show each thread's time on a core beside its time inside systems
- feat(profiler): profiles name the resources holding the most GPU memory
- feat(profiler): background tasks such as scene parsing, thumbnails and script builds appear in profiles
- feat(companion): the Profiler screen graphs CPU, RAM, GPU memory and allocations, and lists each frame's heaviest allocators

## 2026-12-04 23:59
- feat(profiler): profiles record CPU use by the engine and by other programs, RAM, and GPU memory
- feat(profiler): each GPU pass in a profile shows its CPU encode time and shader invocation counts

## 2026-12-04 20:00
- feat(profiler): `cargo renzora bench` profiles a project in an off-screen editor and compares the result with a saved run
- feat(plugin): `--no-plugins` starts the engine without loading any native plugin
- perf(editor): the dock layout is no longer re-saved every second when nothing about it changed
- perf(render): turning Solari off no longer leaves its ray tracing structure being rebuilt every frame
- fix(profiler): the GPU time of a frame now includes passes nested in an untimed group, such as Solari's
- fix(render): SSAO stops when the scene's World Environment is deleted or the scene is closed
- feat(profiler): `cargo renzora bench --scenario` measures a list of settings in one run, each recorded on its own
- fix(scripting): `set` works on fields of components that hold arrays, such as the World Environment's fog and SSAO settings
- perf(editor): the viewport's check for scene changes costs less each frame

## 2026-12-04 19:10
- perf(viewport): the check for whether the viewport needs to redraw skips unchanged entities much faster

## 2026-12-04 18:40
- perf(build): Bevy's crates are compiled without incremental in `dist` builds so the engine can inline across them

## 2026-12-04 13:13
- docs: the r1-alpha8 docs are rewritten as a Making Games track with editor screenshots and an Engine Development track
- fix(scripting): the new Rust script template no longer mentions Lua

## 2026-12-04 07:38
- fix(render): sky lighting is no longer wrong after opening a scene whose camera has a sky

## 2026-12-04 07:22
- fix(render): opening a scene whose camera has a sky no longer panics in the atmosphere probe while the editor loads

## 2026-12-04 06:59
- fix(render): meshes no longer build ray tracing structures while Solari is off, which leaked GPU memory on every scene reload
- perf(physics): a step shares its work across threads from smaller piles, and worlds of 100 bodies or more step on the physics pool

## 2026-12-04 06:08
- perf(physics): large piles of colliding bodies step faster, up to twice as fast on CPUs with several L3 caches

## 2026-12-04 00:43
- perf(physics): static bodies and colliders that did not change are no longer visited each frame

## 2026-12-04 00:32
- perf(editor): blockout grid projection no longer checks every primitive in the scene each frame

## 2026-12-04 00:26
- perf(render): virtual geometry no longer checks every mesh in the scene each frame

## 2026-12-04 00:19
- fix(render): sky lighting no longer comes out black when a game starts while its shaders are still compiling

## 2026-12-04 00:11
- perf(render): ordinary meshes are culled on the GPU instead of checked one by one on the CPU every frame

## 2026-12-03 23:57
- feat(profiler): parallel queries show up named for what they iterate instead of as one `par_for_each` line

## 2026-12-03 23:38
- perf(physics): bodies' script-readable physics and collision state is refreshed only for bodies whose velocity or contacts changed
- perf(physics): physics stats are counted only while the Physics Stats panel (or anything else asking for them) is showing

## 2026-12-03 23:31
- perf(physics): scenes with tens of thousands of static bodies spend far less time keeping physics in step each frame

## 2026-12-03 23:26
- perf(physics): static bodies no longer cost anything each frame when velocities are reported

## 2026-12-03 23:06
- perf(scripting): a scene whose only scripts are Rust scripts no longer slows down as it gains entities

## 2026-12-03 20:49
- perf(physics): bodies and colliders that have not moved or changed no longer cost anything each frame
- fix(physics): a body under a group entity now follows the group when the group is moved

## 2026-12-03 20:27
- fix(editor): the bottom panel keeps its tabs after stopping a game played in the Game panel

## 2026-12-03 19:55
- perf(rendering): under Solari, a sun with Volumetric Light no longer renders its shadow map when no camera draws volumetric fog
- perf(rendering): Solari traces its lighting at Quality resolution by default instead of Native

## 2026-12-03 19:36
- perf(rendering): SSIL's gather reads a prepared half-resolution depth and normal texture, so it takes less GPU time

## 2026-12-03 19:12
- perf(editor): Inspector fields update only when their component changes instead of every frame
- feat(editor): `inspector_reads` lets a plugin's Inspector section say which components its fields read
- perf(editor): the status bar redraws its readouts only when one of them changes

## 2026-12-03 18:36
- feat(editor): `RENZORA_UI_CHURN` also prints the UI's reactive binding costs to the Console

## 2026-12-03 18:13
- perf(network): networking no longer holds up the other systems each frame when there is no session

## 2026-12-03 18:11
- perf(editor): the viewport's per-frame check for scene changes takes less time

## 2026-12-03 18:00
- perf(rendering): virtual geometry no longer re-checks every converted mesh each frame, only the ones that changed

## 2026-12-03 17:50
- perf(editor): with Realtime on, the viewport's gizmo overlay no longer redraws on frames where nothing changed

## 2026-12-03 17:34
- perf(clouds): clouds are no longer marched behind buildings and terrain that hide them

## 2026-12-03 17:22
- perf(rendering): SSIL skips taps that cannot add light and keeps its history at half resolution
- feat(profiler): SSIL's gather, blur, composite and history steps are timed separately

## 2026-12-03 17:16
- perf(clouds): the clouds' sky-lighting probe no longer re-renders every frame while the sky lighting is settled

## 2026-12-03 17:11
- fix(profiler): GPU passes that run once per camera, such as SSIL and shadows, now report their real cost instead of almost nothing

## 2026-12-03 16:54
- perf(rendering): virtual geometry no longer rebuilds its instance list on frames where nothing in the scene changed
- perf(editor): the editor window no longer renders into an unused multisampled buffer

## 2026-12-03 15:08
- fix(rendering): SSR no longer washes out rough surfaces such as foliage and stone or makes them look metallic

## 2026-12-03 14:16
- perf(inspector): flipping a section's switch or changing an enum rebuilds only that section, so the inspector no longer jumps its scroll

## 2026-12-03 14:06
- fix(rendering): SSR and SSIL can no longer be switched on in a forward project, where SSR blacked out or flickered the picture

## 2026-12-03 12:57
- perf(clouds): clouds are marched at half resolution, so looking up at a cloudy sky no longer halves the frame rate

## 2026-12-03 12:33
- perf(ui): the UI draw order is only rebuilt on frames where a node, its parent or its z-index changed

## 2026-12-03 12:24
- perf(engine): 2D draw order is no longer worked out in scenes with no 2D content
- perf(virtual-geometry): meshes that are not from an `.rvg` model are no longer looked up again every frame

## 2026-12-03 12:21
- perf(editor): about 500 editor and engine systems no longer run on frames where they have nothing to do
- fix(viewport): the 2D eyedropper no longer marks the viewport settings changed every frame

## 2026-12-03 10:39
- perf(ui): nested UI clips against one merged rect instead of one per clipping ancestor, so the UI takes less render time each frame

## 2026-12-03 10:06
- feat(companion): the profiler counts the UI nodes and text glyphs drawn each frame, and how many of them are clipped away

## 2026-12-03 09:56
- feat(companion): the profiler says which render pass each command buffer was recorded for

## 2026-12-03 09:44
- perf(editor): the memory breakdown measures meshes, images and materials only when it is read, instead of twice a second

## 2026-12-03 09:29
- fix(editor): a large scene no longer makes the editor hitch every two seconds while idle

## 2026-12-03 09:15
- perf(editor): the timeline, viewport toolbar and dock layout saving no longer redo work every frame while idle

## 2026-12-03 07:53
- perf(ecs): systems that take only a few microseconds run in batches spread over the thread pool, and the scheduler only re-checks systems whose blockers changed
- perf(editor): button click handlers are skipped on frames where nothing was hovered, pressed or typed

## 2026-12-03 07:24
- perf(ecs): systems that take only a few microseconds run directly in the scheduler instead of as separate tasks

## 2026-12-03 06:49
- feat(companion): each step of a critical path says why it waited: ordering, conflicting data access, an exclusive system, a sync point, or the executor

## 2026-12-03 06:14
- feat(companion): the profiler marks sync points, exclusive systems and the executor in the timeline and shows how busy each thread was
- feat(companion): a frame breakdown panel shows each thread's work, scheduling and idle time and each schedule's critical path
- feat(companion): `profiler_frame` lays out how one frame ran for an AI assistant, critical paths included

## 2026-12-03 05:12
- perf(editor): the editor's widgets skip their per-frame work while they are not on screen or nothing is being pressed
- perf(editor): the export dialog and the animation, tilemap and particle editors stop running their systems while they are closed or idle
- fix(marketplace): the Library keeps fetching and installing while its tab is hidden
- feat(companion): `profiler_summary` can list every system instead of stopping at 100

## 2026-12-02 22:53
- fix(sdk): `renzora::grid` resolves again in plugins, holding both the ground grid and the 2D tile grid

## 2026-12-02 22:48
- perf(models): `.rvg` models load about twice as fast and save about five times as fast, and web games read `.rpak` archives faster

## 2026-12-02 20:43
- feat(marketplace): creating a project from a template shows a progress bar with how much has downloaded
- fix(marketplace): the editor downloads marketplace files up to 2 GB instead of stopping at 256 MB

## 2026-12-02 20:38
- fix(marketplace): Use this template works for a template made of several files instead of failing with "Invalid zip archive"

## 2026-12-02 20:14
- fix(editor): the crash report stays inside the window when the error is long, with the error scrolling on its own

## 2026-12-02 20:09
- fix(particles): putting a material on a group that holds a particle effect no longer crashes the editor when that material is next edited

## 2026-12-02 16:27
- fix(animation): seeking right after a crossfade starts the new clip at that time instead of from the beginning

## 2026-12-02 16:08
- fix(physics): a character landing from a fall, or running into a wall at an angle, no longer gains speed along the surface it hit

## 2026-12-02 07:53
- fix(physics): a character touching one part of an imported level's mesh collider no longer walks through, or gets stuck in, the rest of it
- fix(physics): a shape resting against a surface can move away from or along it instead of being blocked in every direction

## 2026-12-02 05:19
- refactor(parkour): the traversal controller is now the Parkour plugin on the Marketplace instead of being built into the engine
- feat(plugin): plugins can call the engine's collide-and-slide as `renzora::slide::collide_and_slide`
- refactor(export): the Android debug signing certificate is written by the engine itself, dropping seven dependencies

## 2026-12-02 04:56
- perf(physics): Renzora Physics skips solver passes and thread waits that have nothing to do, and places colliders once a step on every thread

## 2026-12-02 04:44
- perf(physics): Renzora Physics writes contacts and syncs the scene each frame with far less work, about 1 ms less a frame in a 4000-body scene

## 2026-12-02 04:01
- perf(physics): Renzora Physics builds contacts straight into its four-wide solver, remembers which face two boxes last met on, and skips island work on steps where nothing can sleep

## 2026-12-02 03:44
- perf(physics): Renzora Physics finds new contacts on every thread and keeps its broad-phase tree up to date far more cheaply

## 2026-12-02 03:30
- perf(physics): Renzora Physics solves contacts four at a time with SSE on x86-64, about twice as fast in dense piles

## 2026-12-02 03:09
- feat(physics): Renzora Physics applies friction once per contact at its centre and resists twisting, so bodies spun flat on the floor slow to a stop

## 2026-12-02 02:37
- perf(physics): Renzora Physics keeps each contact's solver colour between steps and prepares and stores contacts on every thread

## 2026-12-01 20:52
- perf(physics): sleeping bodies cost Renzora Physics far less each step, so a mostly sleeping heap steps about twice as fast

## 2026-12-01 20:27
- perf(physics): Renzora Physics keeps its contacts in one array updated in place on every thread, about 40% faster on a dense 4000-body pile
- perf(physics): contacts that barely moved are carried over instead of rebuilt, so settling heaps stop jittering and fall asleep

## 2026-12-01 19:04
- perf(build): the engine uses Bevy's own `ron` and `base64` instead of compiling two older copies of each

## 2026-12-01 18:42
- fix(import): PLY files with double-precision texture coordinates import their UVs, and faces pointing at missing vertices are skipped with a warning
- perf(build): the engine compiles about 37 fewer third-party crates

## 2026-12-01 18:16
- refactor(2d): 2D lighting is now the 2D Lighting plugin on the Marketplace instead of being built into the engine
- feat(plugin): native plugins can use Bevy's own `bytemuck` and `indexmap` through `renzora::bytemuck` and `renzora::indexmap`
- refactor(rendering): the gaussian splatting renderer is removed, ahead of a rewrite as a Marketplace plugin; scenes keep their splat data
- refactor(editor): the Getting Started tutorial is removed

## 2026-12-01 18:03
- refactor(cloth): cloth simulation is now the Cloth plugin on the Marketplace instead of being built into the engine
- refactor(ragdoll): ragdolls are now the Ragdoll plugin on the Marketplace instead of being built into the engine
- feat(animation): plugins can play, pause and crossfade a skeleton's animations through `renzora::AnimationCommandQueue`

## 2026-12-01 17:59
- feat(physics): new colliders start with a little rolling resistance, so piles with balls in them come to rest and sleep
- fix(physics): rolling resistance also slows a body twisting in place on its contact, which kept settled heaps of balls awake
- perf(scripting): a scene with no scripts no longer pays for the script runner on every physics step

## 2026-12-01 17:29
- perf(physics): large physics scenes step 20 to 40% faster, and a scene where every body is asleep costs nothing to step

## 2026-12-01 15:44
- feat(physics): bodies have dominance, top speeds, a never-sleep option and custom centre of mass and inertia
- feat(physics): colliders have a density, and friction and bounce combine rules (average, geometric mean, min, multiply, max)
- feat(physics): forces and impulses can be applied at a point, and bodies can be put to sleep or woken on command
- refactor(physics): physics is one crate, `renzora_physics`, with Renzora Physics inside it
- fix(editor): Physics Body edits in the inspector can be undone
- fix(engine): moving primitives no longer recompute their blockout grid every frame, which made physics scenes with many bodies slow

## 2026-12-01 14:25
- feat(physics): Renzora Physics is the engine's physics engine for both 3D and 2D; Avian is removed, and projects that picked it run on Renzora Physics

## 2026-12-01 12:28
- feat(editor): a Physics Stats panel shows bodies, sleep, contacts and step time for whichever physics engine runs each world
- feat(physics): colliders have a Rolling Resistance setting, so balls come to rest on Renzora Physics
- fix(physics): switching physics engines no longer leaves the old engine's components on every entity
- fix(physics): a tall stack of boxes stands and sleeps on Renzora Physics instead of buckling
- fix(physics): freely spinning bodies keep their angular momentum on Renzora Physics, so they wobble and tumble like real ones
- feat(physics): physics benchmarks have a stress mode with piles of up to 20,000 bodies
- refactor(physics): Renzora Physics is one crate, `renzora_physics_engine`
- fix(physics): a rigid body resting on the ground reads `grounded` as true, on any physics engine
- fix(physics): bodies loaded from a saved scene report their contacts and fire collision events again
- fix(editor): the Physics Stats panel counts a body touching static ground as a touching pair

## 2026-12-01 11:46
- feat(physics): Renzora Physics simulates joints (fixed, ball, hinge, slider, rope) with limits, and continuous collision for bodies marked CCD
- feat(physics): Renzora Physics finds pairs and answers queries through a bounding-volume tree, solves large scenes on several threads, and gives identical results run to run
- feat(physics): Renzora Physics smooths mesh seams, and its core adds cones, endless floors, 2D lines, rolling resistance, joint motors, contact hooks and snapshots
- fix(physics): bodies nested under other bodies keep their joints together on Renzora Physics

## 2026-12-01 10:58
- feat(physics): the viewport's Gizmos menu (and the 2D Overlays menu) can draw contacts, velocities, colliders as simulated, sleeping bodies and ray/shape queries, on any physics engine

## 2026-12-01 10:35
- feat(physics): Renzora Physics, the engine's own physics engine with its own collision and solver, can be picked for the 3D and 2D worlds in Project Settings > Physics
- feat(editor): Simulate in the Play menu runs physics on the scene being edited, and Stop restores the scene

## 2026-12-01 07:59
- fix(editor): while a panel beside a viewport is resized, the 3D view zooms to fill its panel instead of shrinking with gaps at the sides, the 2D view resizes live, and the 2D selection frame stays on the object
- fix(2d): clicking an object with snap on selects it without moving it; it only moves once dragged
- fix(2d): the toolbar's Select button leaves a tile tool's Paint or Erase mode instead of staying lit beside it
- fix(tilemap): the eraser highlights and removes the tile whose picture is under the cursor, so a wall drawn high above its cell can be erased by pointing at it, and nothing where no pixel is drawn

## 2026-12-01 07:34
- feat(2d): `G` grabs the selection in the 2D view, with snapping and `X` / `Y` axis locks; click places it, `Esc` or right-click cancels
- fix(2d): no screen-aligned group frame round a multi-selection on an isometric grid, and the rotate button is a white icon on an orange disc

## 2026-12-01 07:21
- feat(2d): on an isometric grid a selected pixel-art object is framed by an isometric cube fitted to its picture, with scale handles on its outer corners

## 2026-12-01 07:11
- fix(2d): a selected pixel-art sprite is framed by a box round its picture with a corner handle each side, and the rotate icon is larger and lights up under the cursor
- fix(2d): undoing a resize of a sprite sized by its image puts its size back
- fix(2d): Shift-dragging an already selected sprite moves it along one grid axis

## 2026-12-01 07:01
- feat(2d): `X` and `Y` hold a drag to one grid axis (the diamond's axes on an isometric grid), and `Shift` to the nearer one
- feat(2d): smart snap lines objects up along an isometric grid's axes by their visible picture
- fix(2d): pixel-art handles sit on the picture's own edge, the rotate handle is an icon button, and the selection outline is thicker
- fix(2d): the y-sort line shows only while dragging

## 2026-12-01 06:04
- fix(2d): a selected sprite's outline follows the outer edge of its picture instead of bridging its dips
- feat(2d): pixel-art sprites scale evenly from four corner handles to whole-pixel sizes, and their top-centre circle is the rotate handle
- fix(2d): the 3D rotate gizmo's blue ring no longer flickers round the selection in the 2D view
- feat(tilemap): the eraser outlines the picture of the tile it will remove

## 2026-12-01 05:29
- fix(tilemap): an isometric folder dropped on the Tilemap panel sits its floors and walls on the grid by itself, read from the images

## 2026-12-01 03:54
- fix(tilemap): a folder palette fits as many thumbnails per row as the panel is wide, on tiles one shade lighter than the panel

## 2026-12-01 03:40
- feat(2d): the 2D view's grid can be pointy- or flat-topped hexagons, picked from a grid shape dropdown, and moves and drops snap to them
- feat(tilemap): tilemaps can paint hexagons, with hex fill, outlines, sorting and colliders
- fix(tilemap): a folder dropped on the Tilemap panel takes its tile size from its images and its layout from the view's grid

## 2026-12-01 03:24
- fix(2d): a sprite given its image after it was added draws at the image's size instead of 100x100

## 2026-11-30 16:04
- feat(tilemap): images in a folder palette can each have their own offset, set for one image or a whole family
- fix(viewport): an image dropped on an isometric grid sorts by its base, so furniture next to furniture draws in the right order
- fix(2d): Y Sort works on top-level entities, not only on children of a group
- fix(2d): a sprite's image loads when its image path is edited in place, not only when the component is added
- feat(tilemap): a paint layer can stack its tiles several tiers tall, for walls taller than one block
- feat(2d): a selected sprite's outline traces its picture instead of its bounding rectangle
- feat(2d): on an isometric grid the rotate handle turns an object to its next drawn facing, or mirrors it
- feat(2d): the rulers hide while the grid is isometric

## 2026-11-30 15:46
- fix(tilemap): the layer arrows move a paint layer past the Base tiles, and the list shows Base where it really draws

## 2026-11-30 14:23
- fix(tilemap): the mouse wheel scrolls a folder palette, and its thumbnails fit the panel
- fix(tilemap): the brush ghost follows a paint layer that has been moved, so it previews where the tile will land
- fix(tilemap): Fill in Erase mode clears the connected tiles instead of painting them
- fix(scene): children reopen in the order they were saved in, so 2D layers and tilemap paint layers keep their stacking

## 2026-11-30 11:06
- fix(physics): a collider stripped and given its shape back (a terrain chunk streaming back in) collides again
- feat(physics): a shared conformance suite and benchmark scenes that every physics backend runs

## 2026-11-30 10:29
- feat(tilemap): tilemaps can be isometric, painting diamonds with every tool, with tiles sorted front to back
- feat(tilemap): a folder of tile images can be a tilemap's palette, for packs that ship every tile as its own file
- feat(editor): the 2D view's grid and translate snap can be isometric
- feat(scripting): `renzora::core::grid::TileGrid` turns positions into square or isometric cells and back
- fix(editor): an image dropped into the 2D view lands on the snap grid, is selected, and can be undone
- fix(editor): the Assets panel shows files copied into the project root while it is open
- fix(tilemap): Randomise moves tiles on a paint layer, not only the tilemap's own

## 2026-11-30 02:55
- feat(plugin): a native plugin can accept files dragged from the Assets panel

## 2026-11-30 01:33
- fix(update): updating the engine keeps the plugins you installed

## 2026-11-30 01:25
- fix(editor): a right-click in the viewport no longer turns the camera on Windows, macOS and X11

## 2026-11-29 21:50
- chore(bevy): updated to the latest Bevy main, with text subpixel positioning, SVG images, UI blur and Solari world cache improvements
- feat(rendering): the Ray Tracing panel times ReSTIR's temporal reuse as its own pass

## 2026-11-29 11:52
- fix(build): builds with DLSS compile again

## 2026-11-29 11:41
- fix(editor): renaming in the Hierarchy starts with the name selected, so typing replaces it

## 2026-11-29 11:32
- fix(editor): a duplicate goes directly above its original, so it draws in front and is what a click grabs
- fix(editor): selecting a Hierarchy row with hundreds of children no longer opens it
- style(editor): the Hierarchy footer shows plain icons, a little larger, without button frames
- fix(2d): a press inside a small sprite moves it instead of grabbing a resize handle

## 2026-11-29 11:18
- fix(2d): with the lasso on, dragging something already selected moves it
- fix(editor): duplicating, pasting or grouping leaves measure, eyedropper, tile painting and collider editing so the result can be dragged
- fix(tilemap): selecting something that is not part of a tilemap drops the paint brush

## 2026-11-29 11:12
- fix(editor): a 2D scene opens in the 2D view

## 2026-11-29 10:51
- feat(2d): draw order follows the Hierarchy, top in front, with groups as layers and Y Sort within a group; Transform Z no longer layers 2D
- feat(editor): the Hierarchy has a footer with New Group, New Tile Layer, Duplicate and Delete, and new entities go above the selection
- feat(tilemap): selecting a layer or a tile in the Hierarchy picks the paint layer, and the status bar shows where strokes go
- feat(viewport): right-click the view to rename, duplicate, group or delete the selection
- fix(2d): a multi-selection shows one frame round all of it, with no handles that resize just one member
- fix(2d): snapped drags put the sprite on the grid even when it started off it
- fix(viewport): the 2D rulers follow the view when a window resize wraps the toolbar
- fix(editor): leaving a rename unchanged no longer rewrites the name

## 2026-11-29 09:59
- feat(tilemap): solid tiles can be a half or a slope, and one-way for platforms you jump up through
- feat(physics): a 2D collider can be one-way, stood on from above and passed through from below

## 2026-11-29 09:39
- feat(tilemap): terrains paint with autotiling, picking each cell's edge, corner or fill from its neighbours
- feat(2d): Parallax 2D scrolls a background layer at its own rate, with auto-scroll and endless repeat

## 2026-11-29 07:41
- feat(editor): play the open scene, or any scene from the scene switcher, without making it the boot scene
- fix(editor): the update button matches Play and Marketplace, and the three are evenly spaced

## 2026-11-29 07:06
- feat(2d): Camera Follow 2D makes a camera follow an entity, with smoothing, a dead zone, an offset and level limits you drag in the view
- fix(tilemap): undoing a stroke over a stamped object brings back its Y Sort and its collider
- feat(tilemap): a Select tool to copy, cut, paste and delete a box of cells

## 2026-11-29 04:45
- feat(2d): Alt+right-click lists everything under the cursor to select from
- feat(2d): a measure tool reads out the length, spans, angle and cells of a drag
- feat(2d): guides dragged out of the rulers, saved with the project
- feat(2d): smart snap lines moved sprites up with guides and with other objects' edges and centres
- feat(physics): a Polygon collision shape, solid and concave-capable, edited point by point in the 2D view
- fix(physics): every edit in the Collision Shape card can be undone, the shape switch included
- fix(physics): switching a collision shape away from Polygon drops its outline instead of saving it
- fix(2d): the selection box no longer jumps for a frame when the view zooms
- fix(physics): a polygon collider with an offset or turn no longer fails to build in 2D
- fix(tilemap): Randomise can be undone when the tiles are on a paint layer
- fix(tilemap): paint layer show, lock, reorder and add, solid-cell marking, the palette collider box and tileset drops can all be undone
- fix(viewport): every drop onto the viewport can be undone, from materials and images to models, scenes and effects
- fix(hierarchy): Duplicate, Ctrl+D and every right-click menu action in the Hierarchy can be undone
- fix(inspector): assigning, clearing and tinting a material, and attaching, removing and editing scripts, can be undone
- fix(editor): switching a sprite sheet, Create Clip and dragging 3D collider handles can be undone
- feat(tilemap): the paint tools, Erase and the brush turn and flips are on the viewport toolbar, with B and I for Brush and Picker
- feat(viewport): a Delete button on the viewport toolbar while something is selected
- feat(2d): a colour picker in the 2D toolbar gives the on-screen colour to the selection's Tint or Color
- fix(viewport): the toolbar reads in order: Select first, then the paint and 2D tools, with Delete beside Undo and Redo
- fix(viewport): the tools open the viewport toolbar again, and the bar lines up with the panel tabs above
- fix(2d): ruler labels no longer spill past the view onto the panels beside it
- fix(dock): dragging a tab to the front of a tab list inserts it there instead of docking it to the side
- fix(dock): the blue insert line shows at the start and end of a tab list while dragging a tab
- fix(inspector): edits in the Animator, Audio Player, Particle System, text, camera preset and game UI cards can be undone

## 2026-11-28 17:40
- fix(shader): putting a hand-written .wesl shader on a mesh no longer crashes the editor
- feat(inspector): a .wesl or .wgsl shader can be dropped on the Material slot, and its Edit button opens the Shader Editor
- fix(shader): a hand-written shader that does not fit the mesh it is put on is refused with the reason in Problems instead of crashing the editor
- feat(2d): a hand-written .wesl shader that imports bevy_sprite_render can be put on a sprite
- fix(inspector): a Material slot holding a shader no longer shows texture channels or asks for a material thumbnail
- fix(2d): a material or shader dropped on a sprite sized by its image lands on that sprite, not the tile behind it
- fix(inspector): clearing a sprite's material no longer gives it a 3D material, and clearing a mesh's shader removes it
- feat(2d): the grid has its own toolbar button with its cell size beside it, and is on by default
- feat(2d): the grid is fainter, with softer section lines
- feat(2d): a lasso tool in the toolbar selects by drawing a freehand outline, starting anywhere, tiles included
- fix(2d): locked entities and the children of a locked parent can no longer be clicked, box-selected or dropped onto in the 2D view
- fix(2d): the selection box stays on the selection while the view pans instead of trailing a frame behind
- fix(2d): a sprite's Flip X and Flip Y are saved with the scene
- feat(2d): sprites have a Tint and a Draw Mode of stretch, nine-slice or tile
- feat(2d): a Text 2D entity preset for world-space text
- feat(2d): a Zoom menu frames the selection or game area or zooms to 25% to 800%, and F frames the selection
- feat(2d): pixel snap lands moved sprites on whole pixels
- feat(tilemap): Line, Rectangle, Fill and Picker tools in the Tilemap panel
- feat(tilemap): the brush can be rotated (Z) and flipped before painting
- fix(tilemap): painting on a paint layer can be undone
- fix(inspector): Slice Border and Tile Scale appear as soon as the sprite's Draw Mode changes

## 2026-11-28 16:11
- fix(play): the game never starts before its scripts have finished compiling and loading
- feat(editor): scripts and plugins compiling show in place of "Ready" at the far left of the status bar

## 2026-11-28 15:53
- feat(assets): scripts can load assets in named load groups they start, pause, stop, extend and unload, with progress
- feat(assets): a scene can be preloaded with progress and switched to when ready or on request
- feat(assets): a Load Zone component loads its assets when the player comes near and unloads them once they leave

## 2026-11-28 15:24
- feat(play): a game in the Game panel gets a play bar with Restart, Stop and the companion button in place of the editor's top bar
- feat(play): the editor window fits itself to the game's shape during Play, so the game shows no black strips
- fix(play): the Game panel no longer flashes a white rectangle before the game's first frame

## 2026-11-28 15:07
- feat(play): a game played in the Game panel gets the whole workspace, and the layout comes back when it stops
- fix(play): a game in the Game panel that resizes its own window is kept fitted to the panel

## 2026-11-28 14:33
- fix(play): a game played from the editor runs as smoothly as an export, with nothing of it mirrored into the editor
- feat(play): the Game panel is back, showing the running game's own window inside the editor (Embed Game in Editor)
- refactor(play): the Keep changes button is removed, and the scene can be saved while the game runs

## 2026-11-28 13:55
- fix(2d): y-sorted sprites take their new draw order in the same frame they move

## 2026-11-28 13:29
- fix(physics): moving a 2D physics body by setting its position from a script teleports it again instead of being ignored
- fix(editor): Sprite Image, sprite size and atlas region components can be added from Add Component and over MCP

## 2026-11-28 11:43
- fix(export): a game whose UI is built in a Rust script keeps the UI layer in a lean export
- fix(export): a lean export without blend shapes no longer fails to compile the animation crate
- fix(export): a 2D-only lean export no longer fails to compile the particle system
- fix(export): a lean export without game UI markup no longer fails to compile the UI's IME support

## 2026-11-28 11:26
- fix(2d): a y-sorted physics body that moves is no longer dragged back toward where it was last drawn

## 2026-11-28 11:09
- fix(physics): moving 2D bodies are drawn smoothly between physics steps instead of stuttering at the physics rate
- fix(editor): `SpriteSheet` and `PhysicsBodyData` can be added from Add Component and over MCP

## 2026-11-28 10:10
- fix(rendering): a camera moved onto another render image re-measures it, so the editor no longer crashes on a depth and colour size mismatch
- feat(rendering): post-process effect shaders work on 2D cameras and in the 2D editor view
- fix(editor): duplicating a prefab instance copies its contents
- fix(prefab): prefabs no longer save a particle effect's hidden renderer children

## 2026-11-28 09:33
- fix(viewport): dropping an image near the origin of a 2D scene places a sprite instead of silently retargeting the hidden Sprite Material preview
- fix(viewport): clicks and box selection in the 2D view no longer pick the editor's hidden preview sprites
- fix(tilemap): repainting a tile that shows another image puts the tileset back on it
- fix(animation): sprite and property animations no longer fill the Console with per-frame log lines during Play

## 2026-11-28 08:50
- feat(scripting): Rust scripts and plugins can spawn and drive particle effects through `renzora::particles`
- feat(editor): the Sprite Image card has Width and Height fields and a Fit to Frame button
- fix(viewport): dropping an image onto a painted tilemap places a new sprite instead of replacing a floor tile's image
- fix(editor): the Sprite preset no longer tints the image assigned to it light blue

## 2026-11-28 08:08
- feat(plugin): a plugin can create a new project with `renzora::create_project`, the same one the launcher's New Project makes

## 2026-11-28 06:53
- fix(camera): right-drag look, pan and orbit work in the viewport with a mouse that reports absolute positions, such as in a virtual machine
- fix(companion): on Wayland the companion no longer opens a blank window at launch

## 2026-11-28 06:35
- fix(ui): clicking outside a game UI `<input>` unfocuses it, so typing meant for another field no longer reaches it too

## 2026-11-28 14:30
- feat(editor): the code editor accepts Korean and other IME input
- fix(editor): the code editor's caret and selection line up after Korean and other wide characters

## 2026-11-28 14:06
- feat(ui): a game UI's `<input>` accepts Korean and other IME input

## 2026-11-28 09:59
- feat(editor): text fields accept Korean and other IME input, with the syllable being composed shown at the caret

## 2026-11-28 06:12
- feat(play): the live link can move and click the mouse, type text and send IME composition in the running game

## 2026-11-27 22:00
- fix(ui): a script's `on_ui` gets `press_play`, not ` press_play`, from a button event that lists several names

## 2026-11-27 21:40
- feat(ui): a UI button can fire an animator trigger or set a parameter without a script, with `on_press="anim:hero.cheer"`

## 2026-11-27 20:53
- change(editor): the hierarchy's eye hides an object only while editing, unless the new project setting Hidden Objects Stay Hidden in Game is on
- fix(editor): a hidden UI canvas stays hidden after undo, saving or reopening the scene

## 2026-11-27 18:20
- fix(scripting): installing Rust from the editor works again instead of failing with "unknown proxy name"

## 2026-11-27 10:51
- fix(release): the Linux build's glibc audit checks every binary instead of failing silently at the first one that does not use C++

## 2026-11-27 09:48
- fix(linux): the Linux editor and games start again instead of failing with "undefined symbol: NVSDK_NGX_D3D11_CreateFeature"

## 2026-11-27 09:31
- change(release): a nightly's release page lists only what changed since the previous nightly

## 2026-11-27 09:10
- fix(export): a lean single-binary game no longer crashes in the shadow pass right after its scene loads

## 2026-11-27 08:43
- fix(export): Single executable and lean macOS exports are code-signed too, with the game data beside the executable inside the `.app`
- fix(export): the dedicated-server launcher finds the game binary inside a macOS `.app`

## 2026-11-27 07:19
- feat(export): macOS game exports are now code-signed so they launch, ad-hoc by default and notarized when a Developer ID is set in the environment
- change(export): new macOS export presets wrap the game in a `.app` bundle
- fix(export): a lean game export compiles when the UI capability is stripped out
- fix(export): an export reports a shared library it could not copy instead of silently shipping a game that cannot start

## 2026-11-27 05:14
- change(macos): the macOS engine now downloads as a zip of the signed app instead of a disk image, and the updater installs from it

## 2026-11-27 04:24
- fix(camera): orbiting and panning the viewport camera on macOS no longer snaps the cursor back mid-drag or leaves it frozen after you let go

## 2026-11-27 00:49
- fix(linux): ARM64 Linux builds find their libraries when started outside the AppImage

## 2026-11-27 00:11
- fix(macos): the macOS editor and exported games start again instead of failing with "Library not loaded: librenzora_dylib.dylib"
- fix(server): the dedicated server no longer crashes at startup in builds with DLSS

## 2026-11-26 18:50
- fix(server): the dedicated server (`--server`) no longer crashes at startup in the gaussian splatting plugin
- feat(release): a dev build packages a nightly without publishing it, and can be promoted to the nightly later
- feat(release): every release build is started on its own platform and fails if it does not run

## 2026-11-26 18:30
- feat(release): every release page opens by asking anyone who can't run the editor or an exported game to report it on GitHub or Discord

## 2026-11-26 18:28
- feat(export): a lean Linux export warns when it needs a newer glibc than the editor's own builds, and its AppImage checks for the glibc it really needs

## 2026-11-26 17:50
- fix(release): the Linux builds run on any distro with glibc 2.28 or newer (Ubuntu 20.04, Mint 20, Debian 10, RHEL 8) instead of requiring glibc 2.43
- feat(linux): an unsupported Linux system is told what is missing in a dialog instead of the editor or game failing to start silently

## 2026-11-26 04:21
- fix(material): a value changed in a `.material` file outside the material editor now takes effect instead of the old shader being kept

## 2026-11-26 03:57
- fix(editor): saving a scene keeps the viewport's view again, and no longer logs a warning about the orbit camera

## 2026-11-26 03:50
- fix(material): an object whose material is changed by a script or while the game runs picks up the new material

## 2026-11-26 03:28
- perf(render): a game that spawns and removes meshes or sprites no longer re-applies every camera effect and re-bakes the sky each time

## 2026-11-26 03:11
- feat(inspector): a Mesh section swaps any shape or model for another shape or another model in place
- fix(scene): a shape whose mesh is rebuilt keeps drawing with its material instead of disappearing

## 2026-11-26 02:32
- fix(play): the editor and a running game no longer send each other the world partition cells they stream in, since each streams around its own camera
- fix(scene): a scene or partition cell streaming in places parents before their children, so the game no longer logs a hierarchy warning per object
- fix(plugin): a plugin whose source changes while the editor is running is no longer marked as failed; it builds on the next start
- fix(play): the Console says when a running game is on a different scene from the one open in the editor
- fix(ui): `<text font="...">` in a UI template uses that font, and game UI text shows the Game UI Font in the editor's viewport too

## 2026-11-26 02:04
- feat(ui): `<text>` in a UI template takes `text_align`
- fix(ui): text in a UI template uses the project's Game UI Font instead of the built-in one
- fix(ui): a dropdown with a long option stays inside its slot and clips the label
- fix(scripting): saving a Rust script while it is still compiling builds the new save once the running build ends

## 2026-11-26 01:58
- fix(ui): a world-space canvas no longer also draws as a full-screen overlay, and keeps its position when its scene loads
- fix(scene): a game no longer warns about an unregistered camera marker when it loads a scene saved in the editor
- fix(scripting): a Rust script build that fails because a file is in use is tried again, so pressing Play right after a save no longer starts the game without the script

## 2026-11-26 01:47
- fix(world-partition): Build distant LODs includes shapes from the Shape Library, not only imported models
- fix(world-partition): a World Partition can be added from Add Component
- fix(physics): the Console reports newly set-up physics objects in one line a frame instead of one per object
- fix(scripting): `info!`, `warn!` and `error!` from a Rust script show in the Console, including scripts running in the editor

## 2026-11-26 01:31
- perf(scene): shapes of the same colour share one material after a load, so they draw together

## 2026-11-26 01:26
- fix(play): the editor follows a running game only while both are on the same scene, so Play with another tab open no longer replaces the game's scene

## 2026-11-26 00:04
- fix(ui): translucent colours in a theme file draw as the faint tint they are, not as solid colour

## 2026-11-25 23:55
- fix(ui): fonts in folders under `fonts/` appear in every font picker, and a font added to the project shows up in an open Settings page
- fix(settings): the Game UI Font setting saves a project font's path, so exported games load it

## 2026-11-25 23:43
- fix(editor): switching scene tabs no longer overwrites changes made to `project.toml` outside the editor
- fix(settings): the Game UI Theme picker lists themes added to the project while the editor is open

## 2026-11-25 22:24
- feat(audio): a game can play through an output device other than the system default
- fix(audio): audio devices are listed by their full names, so two devices called "Speakers" can be told apart

## 2026-11-25 21:33
- fix(plugins): Windows builds get prebuilt marketplace plugins again

## 2026-11-25 21:30
- feat(marketplace): download buttons on renzora.com open the listing in the editor when it is installed (Windows and Linux)

## 2026-11-25 21:24
- fix(update): updating no longer fails with "could not move ... aside" when the editor was started by double-clicking it

## 2026-11-25 16:56
- fix(plugins): a release's prebuilt plugin binaries hold the code of the version they are labelled with, not unreleased changes

## 2026-11-25 14:42
- fix(export): a lean export no longer fails on source files the engine has since deleted or moved
- fix(export): a new export preset starts with the plugins and features the project uses ticked, instead of none
- fix(export): a lean export no longer warns about missing `[lints]` for every plugin it links in
- feat(export): plugins can add their own switches to the Export window's Plugins tab
- feat(export): plugins can pack files into the game's archive and read them back at run time, so a single-file game stays one file

## 2026-11-25 14:21
- feat(export): plugins can ship files with an exported game and name the script files that need them, with renzora::register_plugin_export
- feat(export): the Export window ticks a language plugin and keeps scripting on when the project has that language's script files

## 2026-11-25 13:46
- feat(lang): the status bar and dashboard language buttons open a searchable language overlay instead of a drop-up

## 2026-11-25 13:08
- feat(lang): every built-in language is fully translated again, covering all of the editor's current text
- feat(lang): Swedish, Danish, Norwegian, Finnish, Czech, Hungarian, Romanian, Greek, Hebrew and Malay are new built-in languages

## 2026-11-25 12:33
- chore(assets): the example scripts, UI templates, particles and themes drop their `lab_NNN_` / `Lab NN` name prefix
- fix(assets): the boids flock example stays around its manager instead of flying off

## 2026-11-25 11:46
- feat(assets): the engine's example scripts are Rust scripts now; the Lua versions are removed
- feat(scripting): Rust scripts can make HTTP requests with the `http_get` and `http_post` actions
- fix(scripting): `get_animation_length` returns the clip's length instead of always 0
- fix(assets): UI templates bind to entities by their lowercase ids, so their `{{ }}` values show again

## 2026-11-25 11:05
- chore(assets): remove the legacy `.wgsl` shaders, the unused font folder and the old blueprint checkerboard material

## 2026-11-25 10:01
- feat(import): plugins can add model formats to the importer with `renzora::register_import_format`

## 2026-11-25 09:25
- feat(plugin): plugins can build a GLB into an `.rvg` model with `renzora::build_model_file`

## 2026-11-25 09:21
- fix(asset-browser): the folder tree no longer lists a model's virtual-geometry `.rvg` beside its `.glb` as a second model that places nothing

## 2026-11-25 08:31
- ci(release): publishing a nightly or stable release now publishes the first-party plugins whose version moved, instead of each push to renzora/plugins doing it

## 2026-11-25 07:54
- feat(code-editor): a scripting plugin can register its language's syntax with `add_code_syntax`, and the code editor colours its files by it
- fix(code-editor): Python triple-quoted strings that span lines are coloured as strings
- fix(code-editor): SQL `--` comments are coloured as comments

## 2026-11-25 02:15
- fix(plugin): a native plugin with a large dependency tree now builds on Windows instead of failing with "The filename or extension is too long"

## 2026-11-25 01:41
- fix(scripting): a script's `print_log` line appears in the Console once instead of twice

## 2026-11-25 00:54
- feat(scripting): scripts hear plugin bus events in `on_event`, their `emit` reaches plugins, and `action` calls a bus service with the answer sent to a callback event

## 2026-11-25 00:28
- feat(plugin): native plugins can talk to each other through named events and services on `renzora::bus`

## 2026-11-24 23:50
- feat(scripting): Rust scripts receive game events, and a plugin's answers, as `ScriptHook::Event`
- feat(scripting): `ScriptAction::new(name, entity).arg(..).send(world)` lets a Rust script call a plugin's script functions

## 2026-11-24 22:56
- feat(editor): the Hierarchy's right-click menu is grouped into Add, Edit, Attach, Prefab, Camera and Label Color submenus
- feat(editor): Add in a row's menu puts any spawnable kind under that entity, not only an empty child
- fix(scene): a prefab's insides keep their own names when applied, instead of gaining a number each time
- fix(scene): filling in a prefab no longer logs a recursive-instance warning

## 2026-11-24 22:48
- feat(editor): Create Prefab turns any object into a prefab file and replaces it with an instance
- feat(editor): Apply to Prefab pushes one instance's edits to the file and every other instance
- feat(editor): Revert to Prefab discards an instance's edits, with undo
- feat(scripting): Rust scripts spawn prefabs with `renzora::core::prefab::spawn_prefab`
- fix(scripting): a script's `spawn_prefab` command now spawns the prefab

## 2026-11-24 22:28
- feat(network): a new UDP transport with ordered reliable messages, large-message splitting, round trip and packet loss figures, and a handshake that assigns player ids and turns away other games
- feat(network): `Networked` entities replicate to every client: spawns, despawns, registered components and smoothed transforms, with late joiners sent the whole world
- feat(network): an entity placed in the scene is the same entity on every peer instead of a second copy
- feat(network): an owner-moved avatar responds instantly for its player and is passed on to everyone else
- feat(network): a `NetworkPlayerSpawner` gives every player who joins, the host included, an avatar from a prefab, removed when they leave
- feat(network): RPCs can go to the server, everyone, everyone else or one peer, and keep the real sender's id
- feat(network): Rust scripts and plugins use multiplayer through `renzora::network`
- feat(network): `--connect [address[:port]]` joins a server at startup
- feat(editor): Play can start a listen or dedicated server and extra client windows, set by `play_mode` and `play_clients` in `[network]`
- feat(editor): inspector cards for Player Spawner and Network Owner, and a Moved By choice on Network Transform
- fix(network): `Networked` is saved with the scene instead of being stripped
- fix(scene): a prefab instance added while the game runs now loads its contents
- fix(scene): loading a prefab inside a scene no longer reports a finished scene load to scripts and loading screens

## 2026-11-24 21:59
- feat(viewport): the tools and undo / redo moved from the floating left shelf into the start of the viewport toolbar
- feat(viewport): the four shading buttons are now one shading dropdown

## 2026-11-24 22:01
- feat(save): a plugin can keep save slots somewhere other than the save folder by installing a `renzora::save::SaveBackend`

## 2026-11-24 20:52
- feat(export): a lean export without Allow profiling leaves out system timing spans and system names

## 2026-11-24 19:43
- fix(export): cancelling an export says "Export cancelled" instead of showing it as a failure

## 2026-11-24 10:55
- feat(export): each heavy UI widget and UI shape is its own Features toggle, kept only when the project uses it
- feat(export): a lean export leaves out the editor chrome's theme shaders and the primitive meshers when nothing can draw a mesh
- fix(ui): a markup tag for a widget left out of the build shows a note instead of failing

## 2026-11-24 10:02
- feat(export): a running export is a small status card with one Cancel, and Open folder, Back and Close when it ends
- feat(export): a finished export opens its folder
- feat(editor): the viewport pauses while the export dialog is open
- fix(export): a lean export with 3D and 2D rendering off builds without warnings

## 2026-11-24 09:46
- feat(export): the lean build console is on by default and opens on macOS and Linux too
- feat(export): the export dialog shows a short status instead of the full build log
- fix(export): a lean export with 3D rendering off no longer fails to compile in renzora_lighting

## 2026-11-24 09:35
- fix(export): closing the export dialog during a build no longer leaves the Export button disabled

## 2026-11-24 09:28
- fix(export): a lean export of a UI-only game no longer keeps 3D rendering, 2D sprites, post-processing or the tonemapping tables
- feat(export): a lean export drops SVG support, the HTTP request pump and the companion profiler when the game does not use them

## 2026-11-24 09:19
- feat(export): a lean build can run in its own console window, showing cargo's colours and progress bar
- fix(export): a lean build no longer warns about the generated plugin crate's lints or an unused variable

## 2026-11-24 09:04
- fix(export): a lean export no longer compiles terrain, IK, mirrors, the plugin loader, the script compiler or the live link it does not use
- feat(export): planar reflections are their own feature, kept only when a scene has a mirror
- fix(sync): an optional crate listed after a comment in a multi-line feature gets its gate in the generated plugin list

## 2026-11-24 08:51
- fix(export): a lean export builds again, without the animation, audio and networking it had switched off

## 2026-11-24 08:38
- fix(ui): text that changes while its menu is hidden shows the new value when the menu opens

## 2026-11-24 08:15
- feat(play): the editor viewport pauses while the game runs in its own window, and says so

## 2026-11-24 08:04
- fix(ui): each panel of a `<tabs>` element keeps its own layout instead of laying its contents out in one row
- fix(ui): a `{{ binding }}` inside a markup container shows its value from the start, not the raw token

## 2026-11-24 07:53
- fix(play): a script variable the game changes during Play is no longer sometimes put back by the editor

## 2026-11-24 07:40
- feat(ui): a game's UI can be drawn in any editor theme, chosen in Project Settings and switchable by the player with `<dropdown setting="ui_theme" />`
- fix(ui): a ticked row in a multi-select list shows its tick

## 2026-11-24 06:59
- feat(ui): the whole ember widget library is available as game UI markup tags, from `<badge>` and `<table>` to `<tabs>` and `<tree>`

## 2026-11-24 06:49
- feat(ui): game UI templates can declare `<dropdown>`, `<switch>`, `<checkbox>` and `<slider>` controls tied to a game setting or a script variable, and they show in the editor too
- feat(scripting): Rust scripts can read and write any game setting by path through `renzora::settings_path`

## 2026-11-24 06:22
- feat(play): Play opens the game in its own window, exactly as an exported game runs; the Game panel and the Embed Game in Editor setting are gone
- fix(play): a game's UI is no longer mirrored into the editor while it plays, so the editor can no longer disturb it

## 2026-11-24 06:04
- fix(play): a game's UI no longer flickers while it plays in the editor
- fix(play): icons in a game's UI show while it plays in the editor instead of blank boxes
- fix(scene): scenes no longer save the UI layout and text measurements Bevy recomputes every frame

## 2026-11-24 05:21
- fix(editor): a camera or UI a game script spawns during Play no longer draws over the editor's interface
- feat(editor): objects the game spawns during Play are grouped under "Spawned during Play" in the Hierarchy
- fix(scene): a camera's default-UI-camera flag is no longer saved into scenes

## 2026-11-24 04:50
- fix(runtime): lowering the render scale and raising it back no longer leaves the game drawn zoomed in until the window is resized

## 2026-11-24 04:31
- feat(ui): a game has ember's full widget toolkit, so a script can build UI from the same widgets the editor uses
- fix(ui): buttons and icons in a shipped game's UI respond and draw without the editor

## 2026-11-24 04:03
- feat(network): `net_connect` with no address or port connects to the project's `[network]` server
- fix(lang): a project's own `languages/*.toml` packs are loaded in the editor and in the game
- fix(export): an export includes the project's language packs
- feat(ui): game UI markup can show a translated string with `{{ t("key") }}`, which follows a language change while the game runs
- fix(export): the capability scan keeps audio for a script that only sets volumes, and localization for a translated UI or a non-English Game Language
- fix(runtime): turning viewport stretching off gives each camera back the MSAA it had
- fix(rendering): a sky switched back on after a Graphics Quality change no longer comes back at the old probe size

## 2026-11-24 03:24
- fix(runtime): a game running in the editor's Game panel follows a VSync change too

## 2026-11-24 03:15
- fix(runtime): a game applies its window size, mode, resizability and VSync when they change while it runs
- fix(runtime): a game uses its project's graphics backend instead of the editor user's, from its next launch
- feat(settings): Settings > Project > Rendering has a Game Graphics Backend for the exported game, separate from the editor's
- fix(runtime): changing the viewport resolution or stretch mode rebuilds the stretched view while the game runs
- fix(runtime): changing the 2D image filter updates sprites that are already on screen
- fix(server): a packed dedicated or host server uses the `[network]` settings it was exported with
- fix(lang): a shipped game starts in the project's language, or the player's system language, instead of the editor user's
- feat(settings): Settings > Project has a Game Language, the language an exported game starts in
- fix(plugin): a shipped game loads every native plugin it shipped with, ignoring the editor's disabled-plugins list
- fix(rendering): Graphics Quality is applied by one runtime system in every session and follows live changes, including from scripts
- fix(rendering): changing the Graphics Quality tier while running no longer risks a sky-lighting crash
- fix(audio): a change to the game's audio settings while the game runs is heard straight away
- fix(audio): an exported game no longer writes project.toml when its volume changes
- fix(scripting): `set_master_volume` from a script now changes the master volume, the same value the Mixer's Master fader shows
- feat(scripting): scripts can set or mute any mixer bus by key with `set_bus_volume` and `set_bus_muted`
- feat(scripting): scripts can read and change any game setting while the game runs with `set_setting` and `get_setting`
- feat(ui): game UI has a player UI-size multiplier, `GameUiScale` (`ui.scale` from scripts)
- feat(input): scripts can rebind the action map while the game runs, through `renzora::InputMap` or `set_setting("input.<action>.<slot>", ...)`
- fix(runtime): the frame-rate limit follows `[window] max_fps` live, and the separate `FrameRateLimit` resource is gone

## 2026-11-24 01:54
- fix(scene): saving while the Export dialog or any other editor popup is open no longer writes its widgets into the scene

## 2026-11-24 01:18
- feat(runtime): a Frame Rate Limit setting holds the game to a chosen rate such as 30 or 60, and scripts can change it while the game runs

## 2026-11-24 00:45
- fix(export): Rust scripts in a lean export get the whole UI system whenever the export keeps its Interface feature

## 2026-11-23 23:04
- feat(plugin): a plugin's editor code in `src/editor.rs` or `src/editor/` loads in the editor and is left out of lean game builds
- feat(plugin): `renzora::editor! { ... }` marks inline editor code that lean game builds leave out
- feat(plugin): `cargo build` in a plugin's folder stops with an explanation instead of building a second Bevy
- fix(export): a lean export leaves editor-only plugins out of the build instead of failing to compile them
- feat(export): a lean export stops before compiling when a plugin has editor code outside its editor folder, naming the file and line
- fix(export): a lean export builds a plugin against the engine's own Bevy and SDK however its manifest names them

## 2026-11-23 22:22
- fix(export): a lean export no longer compiles from engine source an earlier nightly downloaded; updating brings the Download engine source button back
- fix(export): the Rust a lean export installs is the version the engine source needs
- fix(export): the Rust a lean export installs lives in `~/.renzora/toolchain`, so editor updates reuse it instead of installing it again

## 2026-11-23 22:19
- fix(export): downloading the engine source for a lean build no longer fails on Windows with "A required privilege is not held by the client"

## 2026-11-23 22:00
- fix(export): a lean export that compiles in a plugin builds it against the engine's own Bevy instead of a second one from crates.io

## 2026-11-23 19:53
- fix(play): a game playing in the Game panel takes the keyboard when Play starts and whenever you click into it
- fix(play): a global scene's entities, such as a loading screen, are no longer removed from the game moments after Play starts
- fix(physics): opening a scene no longer puts a static body back on shapes whose physics you removed
- fix(scene): stopping a game that removed a particle effect, or undoing its deletion, no longer leaves stray `vfx_emitter` entities in the scene

## 2026-11-23 09:24
- fix(sdk): the macOS editor unpacks its plugin SDK again; the archive keeps any engine library the app does not ship beside the executable

## 2026-11-23 07:20
- fix(editor): the first launch of a Windows x64 or Linux x64 download no longer crashes with "DlssProjectId was not added to the App" before the setup window opens

## 2026-11-23 07:00
- fix(sdk): the Linux editor unpacks its plugin SDK again; it looks for the engine's shared libraries inside the AppImage, where they live
- fix(ci): third-party plugins get prebuilts for Linux and macOS again
- fix(sdk): Windows downloads also leave the engine's shared libraries out of the SDK archive

## 2026-11-22 21:16
- refactor(contract): the contract layers live in `crates/api/`, and `renzora`, `renzora_sdk` and the shared images in `crates/shared/`
- refactor(contract): console logging is its own layer, `renzora_log_api`, so crates that only log no longer rebuild when the rest of the contract changes
- refactor(plugins): engine crates declare their plugins in their own `Cargo.toml` (`[[package.metadata.renzora.plugin]]`, with `type`, optional `scope` and `priority`) instead of a `renzora::add!` line, so a crate needs no contract dependency just to be a plugin. `cargo renzora sync` reads the tables and still accepts a lone `add!` line from the `renzora add` scaffolder. `renzora_http` and `renzora_lighting` no longer depend on `renzora` at all
- perf(sdk): the plugin SDK is 1.2 GB instead of 3.9 GB
- perf(sdk): the download and the install carry the engine's shared images once instead of twice
- refactor(plugins): the UI framework rides in `renzora_dylib` and `renzora_ember_dylib` is gone, so there are two shared images instead of three. Plugins import it as `renzora::ui`; the separate `renzora_ember` name is no longer offered to plugins, and the plugins in the plugins repo were moved to `renzora::ui`
- perf(rendering): a game no longer rebuilds its effect routing whenever it spawns or despawns an entity. It picks effect sources the way the editor does (named scene entities, not hidden chrome or UI), so a short-lived entity no longer makes every effect re-apply itself to the camera and re-bake the sky
- fix(rendering): a game in a Deferred project no longer renders its geometry black (or flickering black) with Solari off. Solari's plugin reset the global material method to Forward while it built, throwing away the project's Deferred mode that the runtime had set just before; the editor re-synced the mode when it opened, but a game never did, so it drew forward materials through deferred cameras. It now puts back whatever method was there
- refactor(contract): every layer now ends in `_api`: `renzora_diagnostics`, `renzora_platform` and `renzora_save` are `renzora_diagnostics_api`, `renzora_platform_api` and `renzora_save_api`, and `renzora_text_mesh`, a shared library rather than a contract, moved to `crates/shared/`. Plugin paths are unchanged
- refactor(contract): the editor contract is its own layer, `renzora_editor_api` (selection, inspector registry, field macros, registries, `AppEditorExt`), with its proc macros nested as `renzora_editor_api_macros`. The `Inspectable` derive generates `renzora_editor_api::` paths in engine crates and `renzora::` in plugins. `renzora` itself now holds only re-exports, and 65 more crates no longer depend on it: 19 of 175 still do
- refactor(contract): the editor chrome's vocabulary is its own layer, `renzora_shell_api` (shell panels and status items, keybindings, editor events, Inspector pages, and the extension points that were `renzora_editor_ext`: undo, create menus, asset and entity actions); companion jobs moved into `renzora_platform` (which no longer depends on `renzora` at all) and `terrain_tools` into `renzora_world_api`. Plugin paths are unchanged
- refactor(contract): the viewport vocabulary is its own layer, `renzora_viewport_api` (runtime render crates read it as well as the editor), and so are recoverable panics, `renzora_crash_api`. 45 engine crates now use no part of `renzora` and no longer depend on it, so an edit to the editor contract no longer rebuilds them
- refactor(contract): the scene vocabulary is its own layer, `renzora_scene_api` (shared components and entity tags, entity ids, shapes, render resolution, the project byte loader); 257 files across 86 crates import it directly. Every moved component keeps the type path saved scenes use (`renzora::core::components::SceneEntityId` and the rest), and a test pins all 31
- refactor(contract): the project and process vocabulary is its own layer, `renzora_project_api` (project config and preferences, project file events, session and editor requests, play mode, image formats, `GraphicsQuality`, and the launcher state and open-project requests that sat at `renzora`'s root); 285 files across 77 crates import it directly. `in_three_view`/`in_two_view` stay beside `ViewportSettings`. Every `renzora::` path plugins use still resolves
- fix(ci): the release workflow and `scripts/check-versions.sh` read `ENGINE_VERSION` from `crates/api/renzora_platform_api/src/version.rs`, where it actually lives; they named a `renzora/src/version.rs` that no longer existed
- refactor(contract): translation is its own layer, `renzora_lang_api`; 122 files across 26 crates now import it directly. Plugins still write `renzora::lang::t`
- refactor(plugins): `plugin!`, `NativePluginScope` and the native plugin ABI record moved from `renzora` to `renzora_platform`, as has the `static_plugins` feature. Plugins still write `renzora::plugin!`

## 2026-11-22 19:43
- feat(editor): the World Partition panel's map, readouts, switches and stand-in builder are the World Partition entity's Inspector section, and the panel is gone
- feat(editor): Partition into cells is on the Hierarchy's right-click menu
- feat(plugin): a plugin can add rows to the Hierarchy's right-click menu with `register_entity_action`

## 2026-11-22 19:28
- feat(scene): world partition cells are filed under the World Partition entity, and cells left at the top of older scenes move there when they open

## 2026-11-22 05:59
- fix(rendering): screen-space reflections show on mirror-smooth surfaces such as water and polished floors, instead of only on slightly rough ones

## 2026-11-22 04:49
- fix(scene): distant stand-ins of dense cells keep their small buildings, which no longer vanish when the cell unloads

## 2026-11-22 04:40
- feat(editor): a Render Thumbnails setting turns thumbnail rendering off and stops the companion's render worker

## 2026-11-22 04:19
- feat(scene): the Console warns when a world partition cell goes out of view with no stand-in drawn in its place, and says why

## 2026-11-22 03:52
- fix(materials): normal maps in PNG or JPEG files are read as data instead of colour, even when the file was already loaded elsewhere, so they no longer tilt the surface and darken it (black under Solari)

## 2026-11-22 03:31
- fix(editor): material thumbnails that compile to the same shader share it, so a project with thousands of imported materials no longer slows each thumbnail and fills memory with pipelines

## 2026-11-22 03:14
- fix(materials): World Normal From Height gives smooth normals on upward-facing surfaces instead of snapping them sideways

## 2026-11-22 03:08
- fix(companion): the thumbnail render worker is replaced every 50 thumbnails even while a backlog keeps it busy, so it no longer grows to tens of gigabytes on a large project
- fix(editor): model thumbnails no longer start loading the next model while every capture slot is busy

## 2026-11-22 02:45
- fix(terrain): painted landscape layers on a streamed terrain show again after the scene is reopened, instead of loading back as all first layer

## 2026-11-22 01:42
- feat(scene): world partition cells can have distant stand-ins, so the world never disappears in the distance from any height
- feat(editor): Build distant LODs in the World Partition panel builds every cell's stand-in in the background
- fix(scene): partitioning leaves the world environment, cameras and directional lights out of cells
- fix(scene): a model whose cell unloads while it loads no longer leaves a stray copy at the origin

## 2026-11-22 01:16
- fix(editor): opening the World Partition panel no longer turns off streaming in the editor

## 2026-11-22 01:12
- fix(render): virtual geometry no longer draws whole areas black while new models and materials are loading
- perf(render): virtual geometry spends less time per frame on scenes with thousands of materials

## 2026-11-22 01:04
- fix(scene): a world partition cell appears once its textures are loaded instead of as black geometry, and the frame rate holds while it arrives
- fix(editor): streaming cells in no longer raises the full-screen loading overlay

## 2026-11-22 00:26
- feat(scene): world partition splits a scene into grid cells that stream in and out around the camera, in the editor as well as in the game
- feat(editor): a World Partition panel shows every cell's state on a map, pins cells loaded, and partitions the selection
- fix(editor): content streamed out of the scene now releases its meshes and textures instead of staying pinned until its tab closes

## 2026-11-21 23:25
- fix(import): models with TIFF textures, such as PLATEAU city tiles, import with their textures instead of crashing the editor when loaded
- fix(model): a model holding a texture the engine cannot read loads with that texture blank instead of crashing

## 2026-11-21 21:57
- chore(build): the engine's own crates no longer declare dependencies they do not use

## 2026-11-21 21:48
- refactor(contract): Solari's settings are their own layer, so changing them rebuilds only the Solari, anti-aliasing, export, preset and virtual geometry crates

## 2026-11-21 21:32
- refactor(contract): the UI toolkit no longer rebuilds when a material, a render setting or the HTTP pump changes

## 2026-11-21 21:12
- refactor(contract): scripting, audio, rendering, materials, physics, world, animation, saves, diagnostics and platform services are each their own layer under the contract, so editing one rebuilds only the crates that use it; plugins see every name at its old `renzora::` path

## 2026-11-21 18:51
- refactor(contract): the HTTP layer is its own crate under the contract, so changing it no longer rebuilds the whole engine; plugins still reach it as `renzora::net`

## 2026-11-21 18:06
- chore(editor): the editor no longer ships the demo Health and Movement test components

## 2026-11-21 17:33
- feat(build): `cargo renzora wasm` installs what it needs, serves the web build on localhost and opens the editor in your browser

## 2026-11-21 17:27
- feat(ci): Build Engine's `web` publish mode rebuilds only the web editor into the newest release and puts it on renzora.com

## 2026-11-21 17:23
- fix(web): opening a project in the web editor no longer crashes it
- perf(web): the web editor's launcher skips its animated background, which held it to about 10 fps

## 2026-11-21 14:22
- feat(rendering): the Windows x64 and Linux x64 downloads are built with DLSS
- feat(rendering): on an NVIDIA GPU, the Solari component has an Install DLSS button that downloads NVIDIA's DLSS libraries, so DLSS works after a restart
- feat(export): a Solari game exported from an editor with DLSS installed ships the DLSS libraries beside it

## 2026-11-21 13:41
- fix(plugins): third-party plugins built for Windows now get signed prebuilts like the other platforms

## 2026-11-21 10:29
- fix(ci): a release or nightly is published only once every platform has built, so a failed build no longer ships a partial one

## 2026-11-21 02:06
- fix(ci): nightly downloads contain the editor again instead of only its prebuilt plugins
- fix(web): the web editor no longer renders black because of soft shadows, which are off on the web

## 2026-11-20 23:54
- fix(web): the web editor renders again instead of showing a black screen in Chrome
- fix(web): the top bar's action buttons no longer log an error every frame in the web editor

## 2026-11-20 22:14
- feat(plugins): every nightly and stable release compiles third-party marketplace plugins from their uploaded source and publishes signed prebuilts for the ones that compile
- feat(plugins): a newly published plugin release is compiled against the latest nightly and stable builds straight away, and its creator sees any failure with the compiler's output on its listing

## 2026-11-20 20:21
- feat(plugins): on a nightly or release, installing a plugin downloads a signed prebuilt binary for that exact engine build instead of compiling it, with an option to build from source
- feat(plugins): after an engine update, installed marketplace plugins are brought up to date with their prebuilt binaries rather than recompiled where a binary exists

## 2026-11-20 19:57
- fix(marketplace): a free asset installed without signing in arrives with all its files and its real file names, so a downloaded shader is a `.wesl` that drops onto a post process

## 2026-11-20 19:22
- fix(editor): the hover tooltip, text-field context menu and loading overlay are no longer saved into the scene

## 2026-11-20 18:52
- fix(rendering): a camera's colour grading shows in the editor viewport, not only in Play
- fix(scenes): a camera's colour grading is saved with the scene instead of being dropped
- feat(inspector): 3D cameras have a Color Grading section for exposure, white balance, saturation and per-range shadows, midtones and highlights

## 2026-11-20 18:31
- feat(rendering): Solari's built-in denoiser has a Resolution setting that traces lighting at fewer pixels and upsamples it, keeping geometry and textures at full resolution

## 2026-11-20 17:18
- fix(rendering): auto exposure is built into the engine again, so a camera with it switched on no longer renders far too bright when the marketplace plugin is not installed

## 2026-11-20 09:04
- feat(plugin): a native plugin records the engine build it was compiled against inside its library, and the loader refuses one built for any other engine before mapping it, instead of trusting the stamp file beside it
- feat(export): a copy-based export writes `plugins/engine-stamp.txt` so a shipped game, which has no SDK, can make the same check, and leaves out a plugin built for a different engine with a warning; the export and its plugin picker now settle that from the file instead of opening the library first

## 2026-11-20 07:14
- feat(rendering): a Fog Volume's card holds all its settings, including the sky light and quality that were a separate Volumetric Fog card
- fix(rendering): volumetric fog reads as bright haze instead of darkening the scene
- feat(rendering): a new World Environment comes with SSIL on

## 2026-11-20 06:46
- feat(rendering): a Fog Volume in Add Entity brings volumetric fog and sun shafts, turning the camera's volumetric pass on by itself while one exists
- fix(rendering): Volumetric Fog can be added by scripts and tools, not only the inspector

## 2026-11-20 06:38
- fix(fog): deleting the World Environment clears its distance fog instead of leaving it on the viewport

## 2026-11-20 06:26
- feat(profiler): GPU pass timings include virtual geometry, SSIL, the sun glare, cloud probe and post effects, not only Bevy's own passes

## 2026-11-20 06:07
- feat(inspector): long cards fold their settings into groups, among them Clouds, the lights' Shadows, SSIL, Solari, Vehicle, NavMesh Volume, the 2D lights, Sprite Image and UI nodes, and grouped rows line up with the rest of the card

## 2026-11-20 05:31
- feat(inspector): cards can fold settings into groups, with a feature's on/off switch in the group's row; the Sun's Contact Shadows and Moon settings are the first

## 2026-11-20 05:03
- feat(lighting): the Sun sets contact shadows' length, thickness and steps, and they reach 0.8 m by default instead of 0.3
- fix(inspector): a Sun's Shadows and Contact Shadows switches appear once, in the Sun section, instead of also in Directional Light

## 2026-11-20 04:55
- fix(lighting): Contact Shadows now work in Deferred projects, where the switch did nothing before

## 2026-11-20 04:42
- fix(viewport): the virtual geometry and SSIL debug views hold still instead of jittering under TAA

## 2026-11-20 04:28
- feat(viewport): the Visualization menu groups the virtual geometry views into their own submenu, beside a new SSIL submenu of Light, Occlusion and History views

## 2026-11-19 21:19
- feat(rendering): SSIL adds screen-space bounce light between nearby surfaces, as a Post Process component on the World Environment or a camera

## 2026-11-18 21:45
- fix(plugins): a plugin with third-party dependencies rebuilds in seconds after an engine update instead of recompiling them all

## 2026-11-18 20:59
- feat(atmosphere): the moon glows, follows the real lunar month or a chosen day, takes a tint, and can be eclipsed into a blood moon

## 2026-11-18 20:38
- feat(atmosphere): a textured moon with phases shows in the night sky
- fix(clouds): clouds fade out at sunset instead of staying lit by the moon

## 2026-11-18 19:46
- feat(lighting): once the sun sets, its light becomes a moon, so night scenes are moonlit instead of black

## 2026-11-18 19:20
- fix(import): glass and other smooth surfaces in an FBX with packed metal-rough textures import smooth instead of rough and dull

## 2026-11-18 19:09
- feat(rendering): new scenes start with a 120,000 lux sun, AgX tonemapping, auto exposure tuned to carry from noon to night, bloom on lights only and sky light at 0.5

## 2026-11-18 17:46
- fix(import): an FBX whose specular slot holds a packed metal-rough texture imports with the right roughness instead of looking glossy
- fix(rendering): clearcoated glass on models drawn as virtual geometry no longer renders solid white, and blended surfaces there are shaded with their own normals

## 2026-11-18 17:03
- fix(materials): textures on models drawn as virtual geometry no longer sparkle, shimmer in motion or look washed out under TAA

## 2026-11-18 16:42
- fix(solari): the Denoiser's DLSS choice reads "DLSS (if available)" and shows a warning icon where DLSS cannot run, naming the built-in denoiser that runs instead

## 2026-11-18 15:15
- feat(splash): the start screen offers to install Rust when it is missing, before any script or plugin needs it
- fix(plugins): a plugin installed while Rust is missing builds once Rust is installed, instead of staying marked as failed
- fix(marketplace): installing a plugin without Rust no longer says the compiler is being downloaded when nothing is

## 2026-11-17 22:46
- feat(scripting): when a Rust script needs compiling and Rust is not installed, the editor offers to install it

## 2026-11-17 22:38
- fix(sdk): Rust scripts and native plugins link again in a downloaded build, which was missing the Windows import libraries

## 2026-11-17 19:45
- security: zip archives (plugins, updates, imports and exports) are read with a zip library that is no longer open to file overwrite through a disguised archive

## 2026-11-17 19:32
- fix(ci): a nightly publishes again when its notes run past GitHub's release size limit

## 2026-11-17 17:35
- fix(build): the Windows arm64 companion links again

## 2026-11-17 16:03
- fix(build): the Windows cross-compile image builds again with the current Windows SDK

## 2026-11-17 15:22
- fix(build): the Windows arm64 editor builds again

## 2026-11-17 10:01
- fix(physics): a vehicle's wheels no longer wobble on models whose meshes are simplified in memory

## 2026-11-17 09:51
- fix(physics): a vehicle's wheels start straight even when the model poses them turned, so they steer equally both ways
- fix(physics): a brake caliper inside a vehicle's wheel no longer spins with it

## 2026-11-17 09:31
- fix(physics): a vehicle's wheels turn about their tyre's true centre, so they no longer wobble when the model's wheel origin is off the axle

## 2026-11-17 09:22
- fix(physics): a vehicle's wheels steer and spin after its model finishes loading, instead of staying still

## 2026-11-17 09:12
- fix(physics): a vehicle's wheels spin true about their own axles, and rev up in the air or when the tyres slip
- feat(input): a button action reports how far an analog trigger is pressed, so vehicles get part throttle

## 2026-11-17 08:48
- feat(physics): a **Vehicle** component makes a model a car the physics engine drives, with suspension and tyre grip on each wheel, steering and spinning wheels, and keyboard and gamepad input built in
- feat(input): the default input map has `accelerate` and `brake` on the gamepad triggers

## 2026-11-17 08:11
- fix(scene): a loading screen stays up until the level is ready, with its terrain built, materials resolved and textures in, instead of coming down as soon as its models load

## 2026-11-17 08:01
- fix(physics): boxes, cars and every other non-round body rest on terrain instead of falling straight through it

## 2026-11-17 07:39
- fix(export): Rust scripts in an exported game receive `Ready` and their other lifecycle events, as they do in Play

## 2026-11-17 07:04
- feat(editor): **Separate Parts** in the Hierarchy's right-click menu splits a model part into its separate pieces, each centred on itself, such as both wheels of an axle into two wheels that turn about their own hubs

## 2026-11-17 05:48
- fix(export): a game set to High graphics quality no longer crashes on start with a `storage_view_mip_8` GPU error

## 2026-11-17 05:42
- fix(scene): scenes and exported games saved with Solari or DLSS stuck on their camera load without it, so the game no longer renders the ground black under a lit sky

## 2026-11-17 05:31
- fix(rendering): a game camera no longer flickers with ghosted reflections when a scene saved DLSS Ray Reconstruction on it with Solari off
- fix(scene): saving no longer writes the Solari, DLSS and anti-aliasing jitter components the engine adds to cameras by itself

## 2026-11-17 02:13
- fix(web): the web editor builds again

## 2026-11-17 01:29
- fix(navmesh): a NavMesh Volume with Include Terrain cuts the steep ground out of the navmesh again
- fix(viewport): a scene with terrain or resting physics bodies lets the viewport idle again
- fix(terrain): Erode on a small terrain no longer wears most of it away

## 2026-11-17 01:09
- fix(scene): UI layouts saved with the old `Default` alignment load again instead of being dropped
- fix(scene): scenes that still carry Bevy's removed `FocusPolicy` load without a skipped-component warning

## 2026-11-17 00:31
- fix(rendering): rough surfaces no longer show grain from screen-space reflections when the camera has no TAA or DLSS, such as after switching Solari off

## 2026-11-16 18:03
- fix(build): `cargo renzora` stages up-to-date shared libraries and plugin SDK again, so the editor starts after a Rust update
- fix(plugin): a native plugin with third-party dependencies finds them under Rust 1.100's new build layout

## 2026-11-16 15:56
- chore(engine): the engine runs on Bevy `main` of 2026-11-15 and Rust 1.100.0
- feat(ember): `UiCursor` replaces Bevy's removed `RelativeCursorPosition`, and native plugins that read the cursor over a UI node should use it
- feat(ui): markup sizes accept `min-content`, `max-content`, `fit-content`, `stretch` and `content`

## 2026-11-16 14:57
- feat(viewport): a click selects the part it hits, and the Settings option "Click Selects" is gone
- feat(hierarchy): "Select as One Object" in the right-click menu makes a model or group pick as a whole, and is saved with the scene
- feat(viewport): locked entities can't be clicked or rubber-band selected, and a click passes through them
- feat(viewport): right-click without dragging lists everything under the cursor and the nearest part's parents
- feat(viewport): dragging an already-selected object slides it along the ground

## 2026-11-16 14:26
- fix(viewport): clicking a part of a Sketchfab model selects that part instead of its `root` or `GLTF_SceneRootNode` wrapper

## 2026-11-16 14:08
- feat(clouds): new cloud layers default to 0.45 coverage and 0.021 density

## 2026-11-16 13:46
- fix(viewport): clicking selects in an idle viewport again, and the gizmo holds steady while the camera moves
- fix(viewport): clicking a mesh in a model selects that mesh instead of the model's unnamed glTF wrapper

## 2026-11-16 13:05
- perf(viewport): gizmos, labels and brush cursors draw in an overlay of their own, so hovering a gizmo handle or moving a brush no longer re-renders the whole scene
- perf(viewport): moving the mouse over an idle viewport no longer wakes it

## 2026-11-16 12:33
- fix(animation): an animated model that was selected once no longer keeps the viewport rendering every frame while idle
- fix(settings): the Settings shortcut (Ctrl+,) opens and closes the Settings page again

## 2026-11-16 03:51
- perf(editor): about 70 systems that paused every other system each frame now run only when they have work
- perf(editor): the Settings page's systems no longer run while it is closed
- fix(editor): idle 2D viewports and open camera, material and animation previews no longer move their cameras every frame

## 2026-11-16 03:02
- fix(hierarchy): an empty scene no longer rebuilds the hierarchy tree every frame
- feat(profiler): PostUpdate, Last and the fixed-update loop now show in profiles as schedules of their own

## 2026-11-16 01:46
- perf(editor): the Marketplace, animation editor, terrain, material editor, import window and launcher no longer run their systems every frame while they are not in use

## 2026-11-16 00:48
- feat(profiler): the summary shows each schedule's wall time, time spent outside the main world, and how many systems each schedule holds

## 2026-11-16 00:42
- feat(settings): Throttle When Unfocused switches off the editor's 60 fps cap while another window has focus

## 2026-11-16 00:26
- fix(solari): leaving a Solari scene no longer leaves rough surfaces mirroring the sky

## 2026-11-16 00:11
- perf(solari): ray-traced copies of meshes and lights are no longer rewritten every frame, so the viewport can idle with Solari on
- perf(viewport): a model with an animator no longer keeps the viewport rendering while nothing plays

## 2026-11-16 00:03
- perf(viewport): light shadow maps are no longer re-rendered every frame while the viewport is idle

## 2026-11-15 23:34
- fix(viewport): the viewport stops rendering when nothing changes again, instead of redrawing the whole scene every frame

## 2026-11-15 23:22
- feat(viewport): the Console names the component that keeps the viewport from idling when it renders on change

## 2026-11-15 23:08
- fix(rendering): SSR turns off while Solari lights the camera, ending the flicker, and comes back when Solari is off

## 2026-11-15 22:41
- perf(animation): selecting an entity with an Animator no longer costs several milliseconds every frame
- perf(rendering): particle effects no longer cost an empty ray-tracing submission every frame
- fix(hierarchy): a row's icon updates when a component is added or removed, including by undo

## 2026-11-15 22:20
- perf(viewport): showing a viewport again after a workspace switch no longer stalls while DLSS rebuilds itself

## 2026-11-15 22:18
- perf(materials): a scene with many materials fills them in over a few frames instead of freezing while it builds them all at once

## 2026-11-15 22:09
- perf(scene): material binding lists each model's materials folder once in the editor too, so the scene-open freeze is actually gone

## 2026-11-15 17:47
- perf(scene): opening a scene with large imported models no longer freezes the editor for most of a second while their materials are bound
- perf(viewport): adding, closing or moving a panel no longer stalls the viewport for two frames
- perf(viewport): dragging a divider beside the viewport stays smooth; the viewport takes its new size when you let go
- perf(viewport): switching to and from a workspace without a viewport no longer stalls for a tenth of a second, and the scene stops rendering while no viewport shows it
- perf(import): the import window opens without freezing the editor, and its preview no longer builds ray-tracing data for the model
- fix(import): a model imported right after using another folder picker lands in the folder the import window shows, not the other picker's folder
- perf(editor): folder pickers, such as the New Material dialog's, open faster in projects with large model folders
- perf(hierarchy): the hierarchy no longer rebuilds itself while nothing in the scene changes
- fix(hierarchy): the order of top-level objects is saved with the scene, so a scene reopens in the order it was left in
- feat(assets): baked `.rmip` textures show thumbnails in the asset browser
- fix(terrain): the terrain's material slot no longer squeezes its text into a narrow column in a narrow inspector
- perf(text): 3D text builds its glyphs many times faster
- perf(scene): switching scenes no longer waits on the asset reader to set the project folder it already has

## 2026-11-15 17:04
- perf(ui): font atlases no text uses any more are freed, so changing the UI scale or font no longer leaves the old sizes in memory

## 2026-11-15 16:55
- fix(ui): a UI scale other than 100% no longer slows the editor and crashes it out of GPU memory
- feat(editor): the memory report names text being laid out every frame and what the font atlases differ in

## 2026-11-15 15:58
- fix(rendering): turning Solari on in a large scene no longer freezes the editor for seconds; the scene fills into the ray-traced lighting over a few seconds instead
- perf(rendering): Solari no longer spends about 13 ms a frame re-checking node-graph-material meshes that have not changed

## 2026-11-15 15:27
- fix(audio): a missing output device no longer makes the editor hitch every two seconds while it retries

## 2026-11-15 14:50
- feat(editor): the companion's Debug cards pack into columns that scroll down, and the probes ticked are remembered between openings

## 2026-11-15 14:39
- fix(editor): the companion no longer grows by a megabyte or two for every thumbnail it renders

## 2026-11-15 14:27
- feat(editor): the companion renders model, material and shape thumbnails in a render worker it starts only while there are thumbnails to render, and fills in missing ones ahead of time again

## 2026-11-15 14:17
- feat(editor): the lighter companion has the profiler, with the Profiler, Render, Debug and Games screens and the MCP `profiler_*` tools
- feat(editor): the editor starts the lighter companion by default; `RENZORA_COMPANION_SERVER=0` starts the engine companion instead

## 2026-11-15 13:31
- fix(editor): closing the lighter companion's window gives back all the memory it used, and the window opens in front of the editor

## 2026-11-15 00:30
- feat(editor): a lighter companion without the engine in it, `renzora-companion`, runs the job queue and Cache screen when `RENZORA_COMPANION_SERVER=1` is set

## 2026-11-14 19:11
- fix(editor): right-click flying moves at exactly the camera speed set, however far the pivot is

## 2026-11-14 18:59
- fix(rendering): a closed ray-traced scene's textures are freed from video memory

## 2026-11-14 18:54
- fix(rendering): a closed virtual geometry scene's textures and cluster buffers are freed from video memory

## 2026-11-14 18:46
- fix(editor): closing the scene tab you are on frees its models, materials and textures
- fix(rendering): a virtual geometry model's full-detail meshes are freed when the model is

## 2026-11-14 17:04
- fix(editor): a closed scene's textures are freed even after a render toggle or visualization mode was used
- feat(editor): the memory report lists the file textures no material uses, by folder, with how many handles still hold them

## 2026-11-14 11:55
- feat(editor): the memory report names the images held only on the GPU, by the folder they came from
- feat(editor): the memory report counts the materials no entity draws with, and the textures they hold

## 2026-11-14 11:42
- fix(rendering): materials, textures and virtual geometry files no longer used by any open scene are released from memory

## 2026-11-14 09:38
- perf(rendering): the GPU memory allocator reserves smaller blocks, cutting the editor's video memory use
- fix(editor): closing a scene tab frees its models and saved snapshot

## 2026-11-12 21:25
- fix(solari): the virtual geometry debug views keep their colours with DLSS Ray Reconstruction on

## 2026-11-12 21:17
- fix(virtual-geometry): the virtual geometry debug views no longer grey out large surfaces close to the camera

## 2026-11-12 15:51
- fix(terrain): terrain no longer draws a staircase of flat slabs underneath the ground

## 2026-11-12 15:28
- fix(terrain): a terrain on the blockout grid receives shadows and is lit correctly by point and spot lights

## 2026-11-12 13:48
- fix(terrain): a terrain on the blockout grid is no longer a mirror of the sky with Solari on

## 2026-11-12 13:29
- fix(editor): flying the viewport camera scales its speed with the orbit distance again, as it did before

## 2026-11-08 21:02
- fix(companion): store images, installs and uploads run in the companion download again instead of failing

## 2026-11-04 18:00
- perf(export): exports run in the companion, away from the editor
- perf(marketplace): installs, plugin compiles and store images run in the companion, and store images are kept on disk between sessions
- fix(marketplace): installing from the Library tab brings every file of the asset, and imports a model as the store does
- perf(marketplace): an installed model is converted in the background instead of freezing the editor
- perf(marketplace): a store audio preview is decoded in the background
- feat(companion): texture thumbnails for SVG images
- perf(editor): Convert Models to RVG and default terrain textures run in the companion
- perf(animation): lip sync reads its recording in the background

## 2026-11-04 17:00
- perf(editor): the Shape Library's thumbnails are rendered by the companion and kept on disk, so the editor no longer renders them every time it starts
- perf(editor): the Assets panel no longer loads a whole image to make its thumbnail when the companion is there to make it
- feat(companion): texture thumbnails for HDR images
- perf(editor): the material preview's backdrop is prepared in the background instead of holding up startup
- perf(rendering): a panorama skybox or reflection probe image is converted in the background instead of stalling the frame it is set

## 2026-11-04 16:23
- perf(virtual-geometry): thumbnail and preview cameras no longer run the virtual geometry pass over the whole scene, so the editor stays at full speed while the Shape Library thumbnails render after a project loads

## 2026-11-04 14:58
- fix(viewport): a light with Shadows on gets its shadows back when the camera returns to it
- fix(solari): lights get their shadows back when Solari is turned off

## 2026-11-04 11:13
- fix(viewport): a light's own Shadows setting is respected and no longer switched back by the shadow limit, so scenes full of shadowless lamps stay fast

## 2026-11-04 10:51
- fix(solari): the editor's preview lights no longer light the scene under Solari, so night scenes go dark

## 2026-11-04 10:30
- fix(solari): turning Solari off gives the camera its filtered sky lighting back, so walls no longer look wet
- fix(clouds): without Solari the sky lighting follows the sun down instead of staying lit at the horizon
- feat(solari): a new World Environment includes Solari, switched off
- fix(solari): replacing the World Environment no longer logs a false "no sky light" warning

## 2026-11-04 05:24
- perf(solari): new scenes start on DLSS Balanced instead of Auto, which rendered close to native resolution
- fix(solari): SSAO switches itself off on cameras Solari is lighting, and comes back when Solari stops

## 2026-11-04 05:16
- feat(rendering): a new World Environment starts at mid-morning with contact shadows and screen-space reflections on

## 2026-11-04 04:46
- feat(clouds): reflections and sky light include the clouds, with Solari or without

## 2026-11-04 04:10
- fix(clouds): clouds no longer show aliased patches or stacked copies of the same shape
- fix(clouds): cloud bases are shaded by the cloud above them instead of one flat fill
- fix(clouds): cloud undersides are frayed and uneven instead of flat, with no vertical streaks hanging from them
- fix(clouds): clouds no longer appear as a floating half-sphere while the editor starts up
- feat(clouds): new clouds default to white, well-defined shapes with light blue-grey bases, and the sun's glare defaults to 1.5

## 2026-11-04 04:00
- fix(rendering): bloom no longer flashes every few frames when the sun is in view

## 2026-11-04 03:48
- fix(rendering): HDR render passes run after DLSS, so DLSS no longer reprocesses them and makes them flicker

## 2026-11-04 03:39
- feat(rendering): the sun has a glare around it that fades when clouds or scenery cover it, set by the Sun's Glare and Glare Size
- fix(clouds): clouds follow the camera's exposure like the sky, instead of turning white on a black sky at any EV but the default

## 2026-11-03 20:19
- feat(editor): docked panels keep their size when the window is resized, and the viewport takes up the difference

## 2026-11-03 19:19
- feat(settings): Renderer has its own page under Editor, and the Viewport page's Performance section is gone (Realtime stays in the viewport's Display menu)

## 2026-11-03 19:04
- fix(net): sign-in and other startup requests no longer fail with "no frame loop running" while the editor is still loading
- fix(audio): sound comes back once an output device opens, instead of staying off all session when the device was missing at startup

## 2026-11-03 18:52
- feat(editor): the editor follows the game's VSync and Graphics Quality from Settings > Project, and its separate copies under Settings > Viewport are gone

## 2026-11-03 16:32
- fix(editor): an inspector field's reset button restores the component's default value instead of setting it to zero

## 2026-11-03 15:06
- fix(editor): an open dropdown is at least as wide as its box and has a border and shadow, so it no longer blends into the controls beneath it
- feat(editor): an open dropdown highlights the option currently selected
- feat(editor): Settings is a narrower window with labels on the left, fixed-width controls on the right and divider lines instead of striped rows

## 2026-11-03 14:27
- feat(editor): anti-aliasing (with an Off option) and tonemapping are set in the camera's Camera section instead of sections of their own
- feat(editor): a plugin can add rows to another crate's inspector section with `extend_inspector`

## 2026-11-03 13:47
- fix(editor): a panel rebuilding its rows no longer logs an "Entity despawned" error from the hover cursor

## 2026-11-03 13:32
- feat(rendering): one Anti-Aliasing component on a camera picks MSAA, FXAA, SMAA, TAA or DLSS, and replaces the separate TAA, FXAA and SMAA components
- feat(editor): the Anti-Aliasing method dropdown puts a warning icon on each method that cannot run on the camera, with the reason in its tooltip
- feat(rendering): DLSS Super Resolution works as an anti-aliasing method without Solari
- fix(rendering): turning TAA off, or the Low graphics tier doing it, no longer leaves the camera offset by a fraction of a pixel with over-sharp textures
- fix(rendering): removing a camera's anti-aliasing takes it off the viewport cameras too

## 2026-11-01 18:05
- perf(atmosphere): turning the sky off removes the atmosphere completely, from the planet and every camera, so none of its passes, bindings or bakes run; turning it on restores what each camera had
- fix(environment): sky lighting resyncs to the sun when the sky is turned back on

## 2026-11-01 16:40
- perf(terrain): chunk heights are saved as a compressed 16-bit heightmap instead of a list of floats, so a 2 km terrain loads in a fraction of the time and size
- fix(terrain): a chunk loaded from a scene always gets a heightfield collider, never a 32 thousand triangle trimesh
- fix(terrain): far chunks no longer get a collider built from their low detail stand-in

## 2026-11-01 14:10
- fix(export): the Files tab lists the project's files when its only scene is too large to scan

## 2026-10-31 21:04
- fix(editor): store thumbnails, avatars and images shown in markdown no longer keep a CPU copy beside their GPU texture

## 2026-10-31 08:23
- fix(editor): plugin and project thumbnails are kept at tile size on the GPU only, instead of full size in memory twice
- feat(editor): the memory breakdown names the font atlases text has drawn into

## 2026-10-31 08:11
- feat(editor): each stage of a project load records what the GPU allocator holds beside the editor's memory
- feat(editor): the memory breakdown groups engine-made images by label, size and format, and marks render targets
- fix(editor): the material preview's sky no longer keeps a CPU copy beside its GPU texture

## 2026-10-31 06:39
- fix(rendering): render targets (viewports, previews, thumbnails) no longer hold a CPU buffer of zeros beside their GPU texture
- fix(rendering): virtual geometry makes room for a newly arrived model in one step instead of growing its GPU buffers repeatedly
- feat(editor): the memory breakdown includes what the GPU allocator holds, by label

## 2026-10-31 06:10
- fix(rendering): compressed textures no longer keep a second copy of their pixels in memory after reaching the GPU
- fix(rendering): a panorama sky lets go of its source image once it has built the sky
- fix(editor): the asset browser shows an image's small cached thumbnail instead of holding the whole image, and HDR images get thumbnails cached too
- feat(editor): the memory breakdown names the largest images and says how much of their memory comes from files

## 2026-10-30 21:53
- feat(editor): a project load also logs the memory each stage allocated and what each kind of asset holds

## 2026-10-30 21:05
- fix(rendering): a project whose models share material layouts finishes drawing much sooner after it opens

## 2026-10-30 20:33
- feat(editor): every project load is timed stage by stage and logged to the terminal

## 2026-10-30 19:41
- fix(rendering): rough surfaces no longer show blue and beige blotches, and the import preview lights the shadow side of a model again
- feat(editor): menus and dropdowns can be driven with the arrow keys, Enter and Escape
- fix(editor): the arrow keys no longer scroll the page behind an open dropdown
- fix(editor): the Settings window no longer lays out the whole UI every frame while it is open
- fix(editor): a focused text field's blinking caret no longer makes the UI lay itself out again

## 2026-10-30 18:22
- fix(editor): scrolling the hierarchy and other long lists no longer drops the frame rate
- fix(editor): status bar items no longer rebuild when their colour or icon changes

## 2026-10-30 18:09
- fix(editor): the editor no longer lays out its whole UI every frame while nothing moves, so it runs much faster with the Inspector open
- fix(editor): the status bar's FPS and memory readouts update in place instead of rebuilding
- fix(editor): switching workspace no longer builds every row of a long list before showing a screenful
- fix(animation): the character picker no longer lists the terrain's generated chunks, and builds only the rows on screen
- feat(editor): `RENZORA_UI_CHURN=1` reports, per panel, what makes the UI lay itself out again

## 2026-10-30 16:57
- fix(clouds): volumetric clouds render again, with their shaders ported to WESL
- feat(export): a game export leaves clouds out when no scene uses them
- refactor(physics): avian is the engine crate `renzora_avian_physics`, and the engine checkout no longer has a `plugins/` folder

## 2026-10-30 16:15
- fix(scene): scenes saved before the move to Bevy main load with their hierarchy intact instead of flattened

## 2026-10-30 16:06
- feat(clouds): volumetric clouds ship with the engine instead of as a marketplace install

## 2026-10-30 16:03
- docs(physics): the physics docs no longer point to the Rapier plugin, which has been retired; avian is the physics engine

## 2026-10-30 15:09
- build: the engine now builds against Bevy `main`, carried in-tree in `bevy/`, with every Bevy-based dependency vendored in `vendor/`

## 2026-10-30 11:20
- fix(rendering): the editor no longer crashes with "Compaction is already being prepared" when ray-traced meshes are rebuilt quickly, such as terrain streaming in

## 2026-10-30 11:16
- fix(terrain): fog now reaches terrain that wears the blockout grid
- feat(editor): New Environment starts as a clear mid-morning with sky-lit shadows and distance haze, seen through a wider, filmic camera

## 2026-10-30 10:47
- feat(editor): New Environment's landscape is a broad flat floor in a basin of low hills, with the camera at eye height on the floor

## 2026-10-30 08:25
- fix(terrain): a large terrain fills in a few chunks a frame, nearest the camera first, instead of freezing the editor while every chunk builds
- feat(editor): a progress card at the top of the viewport counts down a terrain being shaped and built
- fix(editor): New Environment no longer freezes the editor for seconds, and starts the camera in the meadow
- fix(terrain): New Environment's terrain no longer shows lines along its chunk borders

## 2026-10-30 07:53
- feat(editor): the New Environment starter builds a sculpted landscape of meadow and mountains instead of a flat tile

## 2026-10-30 07:47
- feat(editor): the camera's orbit pivot shows as a ring with its distance while you orbit, pan or zoom
- fix(editor): Camera to Cursor (End) puts the pivot on the surface under the mouse instead of the ground plane below it

## 2026-10-30 07:30
- fix(editor): flying the viewport camera slows down near the ground and walls instead of keeping the speed of a distant orbit pivot

## 2026-10-30 07:24
- fix(editor): a selected terrain's outline follows the ground instead of lying flat at its lowest height
- fix(editor): selecting a large terrain no longer costs several milliseconds a frame

## 2026-10-29 17:07
- fix(terrain): Alpine Landscape's textures are mipmapped and compressed, so distant ground no longer looks grainy
- fix(terrain): generating noise over a large terrain runs on every core instead of freezing the editor
- fix(terrain): large terrains no longer lose several milliseconds a frame to their distant stand-ins
- feat(terrain): Alpine Landscape's graph is laid out in labelled bands, one per layer, with nothing overlapping

## 2026-10-29 15:45
- fix(terrain): growing a terrain to thousands of chunks no longer runs the GPU out of memory; only the chunks near the camera are built at full detail
- fix(terrain): the chunk map draws crisp cells instead of a blur
- fix(terrain): a terrain with no material no longer reads "Loading..." in its material slot

## 2026-10-29 14:41
- feat(terrain): the Terrain component is redesigned as a material slot over Manage, Sculpt, Paint and Foliage tabs, in real units throughout
- feat(terrain): the Manage tab has a clickable chunk map with streaming state, size and streaming settings with Apply for rebuilds, and the generator graph card
- feat(terrain): sculpt brushes are grouped, each shows only its own settings, and the falloff is a named curve with a drawn preview
- feat(terrain): Set Height can pick its target height from the ground
- feat(terrain): the Paint tab lists the material's layers with coverage, and exposes slope and height masks
- feat(foliage): foliage types are tiles with blade counts, and the brush size is in metres
- refactor(terrain): the Generate toolbar, the Resize tool and the Edit Terrain dialog are replaced by the Manage tab

## 2026-10-29 14:02
- feat(terrain): a terrain is textured by one node-graph landscape material, chosen in its new Landscape Material section
- feat(materials): Landscape nodes (Layer Coords, Layer Blend, Layer Sample, Slope) for building terrain materials
- feat(terrain): Alpine Landscape, the default landscape material, with grass, gravel, rock and snow placed by slope and height
- feat(terrain): the Paint tab paints the material's layers as weights that always add up to the whole, sized in metres, with a target weight
- feat(terrain): scenes with the old terrain Surface or painted overlay layers convert to a landscape material when opened in the editor
- feat(materials): a material can sample up to 16 different textures, and nodes reading the same texture share one slot
- feat(mcp): terrain tools to set a terrain's material, list its layers and paint them
- refactor(terrain): the overlay paint meshes, the splatmap material and the Terrain Layer material domain are gone

## 2026-10-29 13:44
- feat(terrain): terrain graphs (`.tgraph`), a node graph that builds a terrain's heights and named masks from primitives, shaping, erosion and data nodes
- feat(terrain): a Terrain workspace to edit terrain graphs, with a shaded preview on every node that updates in the background
- feat(terrain): a Terrain Generator component builds a terrain from a graph in the background and keeps its hand sculpting on a layer above
- feat(terrain): Highlands, Rolling Hills and Desert terrain graphs on the Assets panel's create menu
- feat(mcp): a `build_graph` terrain tool builds a terrain graph into a terrain

## 2026-10-29 13:12
- perf(terrain): terrain chunks collide as heightfields instead of triangle meshes, so streaming chunks in no longer stalls the frame
- feat(physics): a heightfield collider shape for the physics contract, with every backend building it
- fix(terrain): a terrain no longer disappears after its chunks stream back in
- fix(terrain): a streamed-out chunk no longer keeps or regrows a collider

## 2026-10-29 12:00
- feat(terrain): a new Eroded noise mode, now the Generate default, makes winding ridges, spurs and soft valleys
- fix(terrain): Erode no longer combs slopes with parallel grooves; gullies come out metres wide with soft sediment floors
- fix(terrain): Smooth and Relax work at a scale set by the brush size, so a big brush softens big features
- fix(terrain): Flatten, Set Height and Ramp leave sloped banks at the brush edge instead of vertical walls
- feat(terrain): Terrace cuts level treads with sloped risers and takes its step height in metres
- feat(terrain): the Cliff brush builds layered rock strata instead of vertical stripes
- fix(terrain): smoothing and levelling brushes work across chunk seams
- fix(terrain): noise no longer jumps at lattice lines below zero coordinates

## 2026-10-29 11:51
- feat(terrain): the default Surface uses new 2k grass, gravel, rock and snow textures with height maps
- feat(terrain): Surface textures are hex-tiled with random turns and shifts, so their repeat no longer shows
- feat(terrain): Surface layers meet along their height maps, so grass settles into rock cracks instead of cross-fading
- feat(terrain): the Surface adds dry and lush patches across the land and keeps distant ground from greying out
- fix(terrain): default snow only covers ground above 190 metres instead of 60
- fix(terrain): a Surface still on the first default textures moves to the new defaults when its scene loads

## 2026-10-29 11:44
- feat(terrain): terrain chunks stream in the editor around the viewport camera, and on by default for a new terrain
- fix(terrain): the Erode button rains in proportion to the terrain's area, so large terrains weather as much as small ones
- fix(terrain): a terrain Surface with anti-tiling on no longer draws black
- feat(terrain): a streamed-out chunk is drawn by a coarse stand-in instead of disappearing, and can still be sculpted
- fix(terrain): a new terrain wears the same blockout grid as a new shape
- fix(terrain): changing a terrain's streaming or detail settings no longer rebuilds every chunk
- fix(terrain): chunks streamed back in no longer show a seam line against their neighbours

## 2026-10-29 11:07
- fix(terrain): terrain drawn as virtual geometry no longer shows pinholes along chunk seams in the distance

## 2026-10-29 10:41
- feat(terrain): terrain is drawn as virtual geometry, with clusters the editor builds in the background as you sculpt and saves for exported games
- feat(export): an exported game ships the virtual geometry of its terrains
- fix(terrain): a new terrain shows the default checkerboard until a Surface is added
- fix(terrain): terrain drawn as virtual geometry is shaded with its Surface instead of one flat dark colour

## 2026-10-29 10:00
- fix(terrain): steep eroded slopes no longer show black streaks under Solari
- fix(solari): terrain is always part of the ray-traced scene, so a scene of only terrain no longer renders black
- fix(terrain): distant terrain switches to coarser detail twice as far away, so the change is much harder to see
- fix(terrain): chunk edges are lit the same on both sides, so seams no longer show as lines on hillsides
- fix(terrain): a sun on the default shadow cascades casts shadows across the whole terrain when zoomed out
- fix(terrain): the terrain inspector's action and tab buttons wrap instead of being cut off in a narrow panel

## 2026-10-29 09:55
- fix(materials): a `.glb` copied into a project without importing it keeps its own materials instead of filling the Console with missing `.material` errors
- fix(scene): placing a model with no scene, such as the virtual geometry `.rvg` beside a `.glb`, no longer leaves the loading overlay stuck
- fix(companion): the virtual geometry `.rvg` kept beside a `.glb` no longer gets a thumbnail of its own

## 2026-10-29 09:36
- fix(terrain): no gaps open between terrain chunks drawn at different detail, even on rough eroded ground
- fix(terrain): smooth, flatten and the other blending brushes no longer bake height layers into the sculpted ground
- fix(terrain): a scripted sculpt stroke moves the ground by the height asked for, and repeated passes add up
- fix(terrain): a scripted Ramp stroke slopes from the ground at its first point to the ground at its last

## 2026-10-29 03:39
- feat(terrain): the Erosion and Hydro brushes really erode, with simulated rain carving gullies and slopes settling, across chunk seams
- feat(terrain): an Erode button in the Generate panel weathers the whole terrain
- feat(terrain): plugins can query ground height, sculpt, generate and erode terrain through `renzora::terrain_tools`
- feat(engine): CC0 rocks and ground plants ship as model presets for dressing terrain
- feat(terrain): brush size, strength and falloff show their values and can be typed
- feat(terrain): a paint layer without a material paints dirt instead of placeholder green
- fix(terrain): painting a layer stays interactive on large terrains
- fix(terrain): foliage painting carries on across chunk seams
- fix(terrain): distant terrain no longer shows dark lines between chunks of different detail
- fix(terrain): terrain undo entries are named for the brush used
- fix(terrain): the Generate panel's controls wrap instead of being cut off in a narrow inspector

## 2026-10-29 02:51
- feat(terrain): distant terrain chunks are drawn with fewer triangles, set by Detail Levels and Detail Distance in Edit Terrain
- feat(terrain): the default Surface keeps grass on gentler slopes, with greener grass and greyer rock
- fix(terrain): terrain is part of Solari's ray-traced scene, so it casts shadows and bounces light

## 2026-10-29 02:32
- feat(terrain): new terrains are textured by rule with grass, gravel, rock and snow by slope and height, editable in the Surface section
- feat(terrain): the engine ships a default set of CC0 ground textures, copied into a project the first time a terrain uses them
- fix(terrain): having a large terrain selected no longer drops the editor's frame rate
- perf(editor): looking up a component by name for reflection no longer scans every registered type

## 2026-10-29 01:59
- fix(terrain): the Terrain inspector has Generate, Resize and Edit Terrain buttons again, so the terrain generator can be reached

## 2026-10-29 01:42
- feat(engine): the default shape grid is a glossier two-tone checker whose lines are fine grooves that glint in the sun
- fix(engine): the default shape grid is sharper up close

## 2026-10-29 01:07
- feat(editor): projects open without waiting for material thumbnails, which the companion renders after loading
- feat(companion): the companion renders material thumbnails and fills in every missing model and material thumbnail once a project opens

## 2026-10-29 00:43
- feat(engine): a project index lists every file in the open project, kept current by the file watcher, for panels to read instead of searching the disk
- feat(companion): the companion watches the project, renders thumbnails for models as they are added or changed, and deletes them with their model
- feat(companion): a Cache screen shows the thumbnail cache and can fill or clear it
- feat(editor): the document switcher shows the document's name without the project's, and its headings stand out

## 2026-10-29 00:23
- fix(editor): a scene's own entity keeps its name when a model in the scene has a node with the same name, instead of becoming `_1` after switching scene tabs
- fix(animation): the Animation workspace looks for model files on a background thread instead of stalling the editor every four seconds
- fix(companion): the profiler's graphs no longer grow the companion's GPU memory while they draw
- fix(companion): a profiled game that closes shows as closed rather than as a failed connection

## 2026-10-28 23:58
- fix(companion): the Debug and Jobs screens scroll with the mouse wheel when their content runs past the window

## 2026-10-28 23:41
- feat(companion): the debug panels are probes on the companion's Debug screen, and the editor's Debug workspace is gone
- feat(engine): a plugin can offer a debug probe the companion shows, without writing any UI
- feat(companion): model thumbnails render in the companion with the editor's own capture
- feat(companion): every companion job waits while a profile records, with Run anyway on the Jobs screen
- feat(companion): frames recorded while a companion job ran are greyed in the frame graph and counted in the profile summary

## 2026-10-28 22:41
- fix(companion): the Render screen's graph holds still while recording instead of rebuilding and flickering as passes swap places
- feat(companion): the profiler's timeline scrolls up and down through its threads with the wheel over their names, Ctrl + wheel, or a drag

## 2026-10-28 22:34
- fix(companion): the Render screen's wires join the nodes they connect instead of piling up to one side
- fix(companion): the profiler's thread lanes leave out the frame-wide wrapper bars, so more threads fit and the GPU lane stays on screen
- fix(companion): the Jobs screen only says jobs are waiting for a recording when one is

## 2026-10-28 22:04
- fix(engine): the editor no longer crashes with a GPU validation error when a blockout shape's grid first draws

## 2026-10-28 21:54
- feat(companion): the Render screen reads top to bottom, one row per group of passes that ran together, and opens at the top at a readable zoom
- fix(companion): the profiler's Slowest in view strip stays on screen, and overlapping span labels no longer print over each other
- feat(editor): a node graph view can open fitted to its width at the top

## 2026-10-28 21:35
- feat(companion): model imports convert, bake their textures and build their `.rvg` in the companion when it is connected
- feat(companion): the companion opens from a spanner beside the Settings gear instead of the status bar and the top-right chip
- feat(editor): a plugin can add an icon-only tool button beside the Settings gear
- fix(companion): the Render screen finds a camera's passes on every thread and lays them out by what ran at the same time
- feat(companion): the Profiler and Render screens are a single column, with frame details in the header

## 2026-10-28 21:14
- fix(companion): the timeline lists the main thread first, then the render thread, then the pools in number order
- fix(companion): the timeline's ruler counts from the start of the frame in view instead of repeating the same time
- fix(companion): long names in Slowest in view are shortened instead of wrapping, and render-world wrappers are left out

## 2026-10-28 21:02
- perf(profiler): recording costs the recorded process about a third less, and frames are encoded off its main thread
- fix(companion): a following timeline keeps its zoom and steps to the newest frame twice a second instead of jumping every redraw
- feat(companion): the timeline has a Follow button, and zooming no longer stops following
- feat(companion): the editor's MCP tools can start a recording and ask the companion for a summary and the causes of slow frames

## 2026-10-28 20:19
- feat(companion): the companion has a profiler with a zoomable per-thread timeline, a frame graph and GPU pass times
- feat(companion): the companion shows the render schedule as a node graph in the order its systems ran
- feat(companion): the companion finds games on the network, connects to them, and saves and opens captures
- feat(companion): texture thumbnails, Rust script compiles, virtual geometry bakes and marketplace uploads run in the companion when it is connected
- feat(export): an Allow profiling option lets the companion on this machine profile the exported game
- fix(scripting): a script without a given hook no longer costs a context build every frame for it

## 2026-10-28 19:16
- feat(engine): the default shape grid is now light cells ruled in thin dark lines, with a heavier dark line around each 4x4 section
- fix(engine): the default grid no longer smears into jagged lines on spheres and other curved shapes
- fix(engine): the default grid stays sharp when the camera is close to it

## 2026-10-28 19:10
- feat(editor): a plugin's status bar text can be clickable, and clicking Companion opens the companion's window in front

## 2026-10-28 18:47
- feat(profiler): every build can record how long each system takes, ready for the companion's profiler; installed plugins rebuild once after updating

## 2026-10-28 18:06
- feat(editor): the editor starts a companion process beside itself for background work, shown in the status bar and opened from the top bar

## r1-alpha8-nightly-29oct26

## 2026-10-28 17:12
- fix(lighting): soft shadows render smooth under TAA instead of staying grainy

## 2026-10-28 13:33
- feat(scripting): games can save named values to slots and load them back with `save_set`, `save_write` and `save_load`
- feat(lighting): lights can cast soft shadows that blur with distance from the object

## 2026-10-28 13:20
- feat(lighting): lights have shadow bias, contact shadow and near-plane fields, and directional lights have cascade count and shadow distance
- fix(lighting): toggling Shadows on the Sun's Directional Light section no longer reverts the next time the Sun changes

## 2026-10-28 13:15
- feat(scripting): scripts can read touch screen fingers, taps, and two-finger pinch and twist

## 2026-10-28 13:11
- feat(scripting): an `on_fixed_update` hook runs once per fixed step, and the physics forces it sets land before the next step

## 2026-10-28 09:48
- fix(materials): a material whose alpha mode or Double Sided was changed in its file recompiles instead of keeping its old shader

## 2026-10-28 09:36
- feat(materials): a Dithered alpha mode draws hair and fur as soft-edged cut-outs instead of a see-through veil

## 2026-10-28 01:14
- fix(solari): ray tracing uses a node-graph material's authored reflectance instead of the default

## 2026-10-28 01:03
- fix(import): spec-gloss models keep their authored reflectivity, so hair and fabric no longer mirror the sky

## 2026-10-28 00:55
- fix(import): hair, leaves and other see-through textures keep their colour when shrunk instead of turning into a dark, hazy veil

## 2026-10-28 00:44
- fix(solari): a glowing mesh with more than 65,535 triangles no longer resets the GPU when it enters a ray-traced scene
- fix(editor): crash reports show their whole message on the next launch, not only its first line

## 2026-10-28 00:31
- fix(editor): when the GPU stops responding, the editor saves a recovery copy of the open scene and restarts instead of failing with nothing saved

## 2026-10-28 00:18
- fix(editor): the Play and Marketplace chips have an even tint instead of fading out halfway across

## 2026-10-28 00:00
- fix(solari): a scene with nothing to ray trace no longer shows a smeared ghost of the previous scene under DLSS
- fix(solari): the Ray Tracing panel's rays-per-pixel figure no longer reads in the millions in a view of only sky
- security: rustls is updated to 0.23.46, which fixes four advisories

## 2026-10-27 23:45
- fix(solari): the Ray Tracing panel's path-traced reference no longer shows point-light stand-ins as glowing balls or alpha-masked leaves as solid cards
- fix(solari): the Solari component can be added by scripts and editor tools, not only from the Inspector

## 2026-10-27 23:22
- fix(solari): tinted glass and sheer curtains near light panels and lamps are no longer covered in bright specks

## 2026-10-27 21:26
- fix(solari): sunlit sheer curtains are no longer covered in white specks in scenes with lamps

## 2026-10-27 20:35
- fix(solari): virtual geometry models no longer show black patches or gaps in curtain folds and at grazing edges
- fix(solari): switching virtual geometry, the denoiser or DLSS no longer drops meshes or sheer curtains out of the ray-traced image

## 2026-10-27 18:37
- fix(rendering): virtual geometry streams a model's full detail in within a frame or two instead of a level at a time
- fix(solari): models no longer show bright and black patches for the first seconds after a scene loads

## 2026-10-27 17:54
- fix(solari): windows, curtains and other see-through surfaces in front of the sky are no longer painted over by it
- fix(solari): sheer curtains glow with the light coming through them from behind

## 2026-10-27 16:38
- fix(solari): large scenes no longer show dark patches of missing bounce light that crawl as the camera moves
- fix(solari): sheer curtains and frosted glass are lit by the sky and stay steady instead of flickering in and out
- fix(solari): the Ray Tracing panel hides the built-in denoiser's figures while DLSS denoises

## 2026-10-27 16:01
- fix(rendering): the back of a double-sided virtual geometry surface is lit like its front instead of dark, and no longer turns black with Solari on

## 2026-10-27 14:44
- feat(editor): Page Down drops each selected entity onto the surface beneath it
- fix(editor): Move to Cursor (V) and Paste land on the surface under the cursor by the model's bottom, and V can be undone
- fix(editor): the mouse pointer stays where it was when right-dragging or middle-dragging the viewport camera

## 2026-10-27 14:30
- fix(editor): scrolling the viewport camera follows the camera speed set with `[` / `]` and the toolbar, as flying does

## 2026-10-27 14:29
- feat(editor): scrolling in slows down as the viewport camera nears a surface instead of overshooting into it

## 2026-10-27 14:13
- fix(editor): getting close to a small model in the viewport no longer slices away the side nearest the camera

## 2026-10-27 14:04
- feat(solari): a Glass Reflections toggle on the Solari component turns ray-traced glass and clear coats on or off

## 2026-10-27 13:43
- fix(solari): bounce light stops adding cells to a crowded world cache, so large enclosed scenes fill it more slowly

## 2026-10-27 11:38
- fix(solari): glass in view no longer makes the rest of the scene's lighting blotchy while the camera moves

## 2026-10-27 11:20
- fix(solari): the back faces of single-sided glass are no longer drawn with Solari on, matching how it looks with Solari off

## 2026-10-27 11:07
- fix(solari): layered glass such as a headlight's lenses draws every layer instead of only the nearest
- feat(solari): the Ray Tracing panel shows the GPU time of the glass and see-through pass

## 2026-10-27 10:48
- fix(solari): reflections in glass and clear-coat surfaces are no longer over three times too bright
- feat(solari): see-through surfaces with a clear coat show its sharp reflection over their own

## 2026-10-27 10:10
- fix(solari): glass and clear-coat surfaces reflect the scene around them instead of only the sky
- fix(solari): meshes with no UVs or normals are ray traced instead of being left out

## 2026-10-27 09:37
- fix(solari): looking into a building from outside no longer shows its interior washed out behind bright volumetric fog

## 2026-10-27 09:09
- fix(solari): bright firefly specks no longer linger on glossy surfaces with the built-in denoiser
- fix(solari): thin edges and silhouettes keep their history with the built-in denoiser instead of fizzing

## 2026-10-27 08:51
- fix(solari): glossy reflections settle smooth with the built-in denoiser while the camera is still, instead of sparkling

## 2026-10-27 08:33
- fix(solari): the built-in denoiser keeps sharp sun-shadow edges and thin shadows instead of blurring a halo around them
- fix(solari): indirectly lit surfaces are no longer about a tenth too dark with the built-in denoiser
- feat(solari): the built-in denoiser keeps shadow edges sharper while the camera moves
- fix(solari): the Ray Tracing panel's path-traced reference is no longer too dark after a stall

## 2026-10-27 08:12
- feat(viewport): the Display, Gizmos, Snap and Camera dropdowns are now submenus of one options menu
- fix(ui): clicking inside a submenu of a toolbar popup no longer closes the popup

## 2026-10-27 07:56
- feat(solari): a ReSTIR toggle on the Solari component overrides the quality preset's choice

## 2026-10-27 07:29
- fix(ui): clicking a dropdown option no longer also presses the control underneath it
- fix(editor): an inspector row that stops applying hides instead of showing a default value

## 2026-10-27 06:51
- feat(solari): a Ray Tracing debug panel measures rays, denoiser history, grain, brightness and GPU time, and shows Solari's internals as viewport views
- feat(solari): a path-traced reference accumulates beside the live image to measure its error against
- fix(viewport): the editor viewport renders long enough for Solari's built-in denoiser to converge before it idles

## 2026-10-27 06:20
- feat(editor): undo and redo moved from the top bar to the foot of the viewport's tool shelf
- feat(editor): the Play and Marketplace buttons are squarer chips with a fading tint that blends into the top bar

## 2026-10-27 05:53
- feat(solari): the default Denoiser choice is labelled DLSS, and the Denoising With readout is removed

## 2026-10-27 05:42
- feat(theme): the Dark theme uses deep blue-tinted surfaces instead of grey, with clearer separation and one blue accent
- feat(theme): the Light theme is redone with distinct chrome, panels and inputs and darker, readable text
- fix(editor): inspector toggle switches use the theme accent instead of a fixed green
- fix(editor): status-bar items stay readable on the Light theme

## 2026-10-27 05:36
- feat(solari): one Denoiser choice (Auto, Built-in, Off) replaces the separate Denoiser and DLSS toggles, and Off shows the raw image in any mode

## 2026-10-27 04:38
- fix(solari): switching DLSS off now hands the image to the built-in denoiser instead of leaving it grainy

## 2026-10-27 01:01
- fix(solari): the whole view no longer turns black with Solari on, after the previous fix
- fix(viewport): only the 8 spot lights nearest the camera cast shadows, so scenes with many spot lights stay fast

## 2026-10-26 10:30
- fix(solari): virtual geometry no longer shows black patches with Solari on when seen from a distance or a low angle

## 2026-10-26 09:21
- fix(solari): `.rvg` models no longer show black patches with Solari on, as Solari now traces their full detail
- fix(solari): a mesh whose geometry is swapped is traced as its new geometry

## 2026-10-26 08:43
- fix(import): `.rvg` models no longer carry a second copy of their full-detail geometry, which made Bistro's 40% larger

## 2026-10-26 02:21
- feat(import): imported models are stored as one `.rvg` file holding the model and its virtual geometry, in place of a `.glb`
- feat(assets): `.rvg` models show in the asset browser as models with thumbnails and drag into the scene like any model
- feat(rendering): an `.rvg` model draws at full detail wherever virtual geometry is off or cannot draw it
- feat(rigging): rigging, weight painting and blend shape sculpting work on `.rvg` models
- feat(editor): Convert Models to RVG in the command palette turns a project's `.glb` models into `.rvg` and updates every scene that uses them
- feat(export): exports pack `.rvg` models with the textures and materials they use

## 2026-10-26 01:06
- fix(rendering): removing a model with glass in it no longer crashes the editor
- fix(rendering): every transparent virtual geometry mesh in view is drawn, not only one per material
- fix(rendering): removing the Standard Geometry component turns a model back into virtual geometry

## 2026-10-25 20:08
- feat(rendering): virtual geometry streams its detail in and out of GPU memory within `[rendering] virtual_geometry_budget_mb`
- feat(viewport): the Visualization menu's Virtual Geometry: Residency view shows where streamed detail is still coming in
- fix(rendering): converted models no longer re-upload all virtual geometry when another model goes off screen

## 2026-10-25 19:40
- feat(rendering): virtual geometry files are compressed to about a third of their size, and rebuild themselves once on the next project open

## 2026-10-25 19:29
- feat(rendering): glass and other blended materials render as virtual geometry, sorted with the rest of the scene's transparency

## 2026-10-25 18:36
- feat(rendering): skinned characters render as virtual geometry, animated on the GPU every frame
- fix(rendering): node-graph materials saved before virtual geometry existed now render as virtual geometry too
- feat(rendering): the Console says why a converted model's meshes stay ordinary geometry
- fix(rendering): models with a dot in their file name render as virtual geometry

## 2026-10-25 18:19
- feat(rendering): node-graph materials render as virtual geometry, graph and all
- feat(plugins): a plugin's material type can opt in to virtual geometry with `add_virtual_geometry_material`

## 2026-10-25 17:47
- feat(rendering): alpha-masked materials such as leaves and grass render as virtual geometry, keeping their outline at a distance

## 2026-10-25 17:15
- feat(viewport): the Visualization menu shows virtual geometry by cluster, triangle, level of detail or instance

## 2026-10-25 16:37
- feat(rendering): virtual geometry, which draws models with opaque standard materials as GPU-culled clusters with per-cluster level of detail, mixed freely with ordinary geometry
- feat(editor): every model in a project is converted to virtual geometry in the background, and again whenever it changes
- feat(export): exports build any missing virtual geometry and pack it beside each model
- feat(editor): a Standard Geometry component keeps a model as ordinary geometry
- feat(project): `[rendering] virtual_geometry` turns virtual geometry off for a whole project

## 2026-10-25 14:34
- fix(export): a model's `.material` files and `.vfx` particle effects are packed into exports
- fix(export): a lean export always links plugins into the binary, since it cannot load plugin files
- fix(game-ui): a shipped game no longer logs a validation error several times a second from the UI template reloader
- fix(solari): Play no longer crashes at start-up with DLSS on, while the Game panel is still tiny

## 2026-10-25 13:48
- feat(export): a Solari game exported from a DLSS build ships with DLSS, compiled into lean binaries and with NVIDIA's libraries beside the executable
- fix(plugins): a native plugin's dependencies are resolved afresh when its dependency list changes
- fix(export): a lean export whose icon file is missing uses the engine's icon instead of failing

## 2026-10-25 12:29
- feat(solari): DLSS Ray Reconstruction with a DLSS toggle and mode dropdown, falling back to the built-in denoiser where it is unavailable
- feat(build): `cargo renzora` builds with DLSS whenever the DLSS SDK is installed, and stages its libraries

## 2026-10-25 09:05
- fix(web): the web editor builds again
- security: rustls and the web template's vite are updated past their published advisories

## 2026-10-25 07:54
- fix(editor): an edit to something the running game keeps moving, like the player, now reaches the game instead of being overwritten
- fix(editor): visibility stays right while the game plays with no viewport on screen, and Stop no longer drops it

## 2026-10-25 07:26
- fix(physics): a body loaded from a saved scene reports its velocity to scripts again instead of always zero

## 2026-10-25 07:05
- fix(editor): menus, dropdowns and dialogs opened over the Game panel now show above the running game

## 2026-10-25 05:51
- fix(physics): a 3D collider with no body is solid again instead of letting bodies fall through it

## 2026-10-25 05:11
- feat(editor): while the game plays, the hierarchy, inspector and viewport show it as it runs, including what it spawns and removes
- feat(editor): Stop puts back what the game changed and keeps your edits, and Keep changes adopts the game's changes instead
- feat(editor): saving while the game plays waits until Stop, so gameplay never lands in the scene file
- fix(editor): a parent link is no longer sent to the running game, where it would point at the wrong entity
- feat(mcp): game_screenshot and game_input let an agent see and play the running game

## 2026-10-25 01:59
- feat(editor): component edits made while the game is playing apply to the running game
- feat(scene): saved entities carry a stable id, so the same entity can be found again in another process

## 2026-10-25 01:51
- fix(scripting): scripts now see this frame's physics velocities, so a script-driven character no longer falls at half speed
- feat(physics): a Mesh collider on an imported model's root makes the whole model solid, and saves with the scene

## 2026-10-24 23:29
- fix(export): an export no longer copies the plugin SDK unless Enable modding is switched on

## 2026-10-24 23:16
- fix(scripting): Rust scripts run in Play again

## 2026-10-24 22:42
- feat(import): the import window can be opened already loaded with given files, with no file dialog

## 2026-10-24 22:41
- feat(export): the export dialog is redesigned, with presets grouped by platform, option cards, feature search, and a summary rail listing what blocks the export with a fix for each
- fix(export): opening the export dialog on a large project no longer fails the runtime-template lookup with "the frame loop is not running"

## 2026-10-24 21:41
- refactor(editor): Blueprints visual scripting is removed: its workspace, graph editor, `.blueprint` files and export capability are gone

## 2026-10-24 21:09
- fix(animation): a stretched shape made bendable keeps its proportions and bends as a tube instead of shearing flat
- fix(animation): moving a control puts every bone the controls own at its pose, so stale clip keys no longer show on untouched face bones

## 2026-10-24 16:02
- feat(animation): Skin mode's Select tool picks a whole part or a box of vertices and binds it rigidly to a bone, sets its weight, or auto-weights it alone
- fix(plugin): plugins build again (system monitor, terminal, Lua, debugger, Rapier physics, 3D text), and staging the plugin SDK no longer takes minutes
- fix(animation): a face rig sends each tooth, gum and tongue with the jaw or the head as a whole, for mouths built as one mesh or several
- feat(animation): Save as Control makes a slider from any pose of bones and blend shapes, for any rig, saved beside the model as a .controls file
- feat(animation): the Animate Controls tab lists, edits and keys a model's controls, with the face expressions as a preset
- feat(animation): a Shapes stage mode sculpts blend shapes on any model with Draw, Smooth, Grab, Inflate, Flatten and Pinch brushes, mirrored across X
- feat(animation): sculpted, renamed and deleted blend shapes save into the model's .glb as morph targets and key like imported ones

## 2026-10-24 14:10
- fix(animation): a face rig's closed lids cover an eyeball that bulges past them instead of passing behind it
- fix(animation): a blink no longer tears the skin sideways past the corners of the eye
- fix(animation): opening a rigged mouth moves each tooth whole instead of stretching it between the jaw and the head
- feat(animation): a Chain rig template bends anything along its length: tails, ropes, tentacles, capsules
- feat(animation): library shapes can be made bendable, from the Chain template or the Shape Library's Bendable option, and curve smoothly along their length
- feat(animation): a Quadruped rig template builds a four-legged skeleton from thirteen points
- feat(animation): the skeleton editor adds, deletes, moves, renames and reparents bones, on a generated, imported or empty skeleton
- feat(animation): automatic skin weights are measured across the skin, so a bone no longer pulls skin it only touches through the air
- fix(animation): rig points land in the middle of the limb under the cursor instead of on its surface
- fix(editor): a model's bones keep their own names while the Animation workspace shows it
- feat(animation): Export with Clips writes a rigged model and its clips to one .glb for other tools
- feat(animation): bone keys have interpolation modes (Auto, Linear, Constant, Flat, Free, Broken) and newly keyed poses ease in and out by default
- feat(animation): the timeline's Curves view is an editable graph editor with key and tangent-handle dragging, channel toggles, pan, zoom and framing
- feat(animation): the dopesheet shows key interpolation by shape and sets a bone key's mode from its right-click menu or key card
- feat(animation): onion skinning on the Animation stage shows ghost poses before and after the playhead
- fix(animation): dragging, editing or undoing bone keys in the timeline now plays straight away instead of after autosave
- feat(animation): two-bone IK, look-at/aim and rotation limit components that adjust animated skeletons at runtime
- feat(animation): foot IK that plants feet on uneven ground through the physics query API, lowers the hips and tilts feet onto slopes
- feat(animation): copy rotation/position constraints with per-axis masks
- feat(animation): spring bones with sphere colliders for hair, tails and ears, independent of frame rate
- feat(animation): script functions to set IK and look-at targets and weights, and to blend or reset spring bones
- feat(physics): partial ragdolls on one bone's subtree, physics/animation blend weight, and a smooth get-up blend back to animation
- fix(animation): event markers now fire on every playing clip, including skeletal-only clips, layers and loops
- fix(animation): a state machine's entry state now plays when the game starts
- feat(animation): state machine states can play a 1D or 2D blend tree, editable in the State Machine panel
- feat(animation): layers support bone masks and additive blending, and play their current clip with crossfades
- feat(animation): play_layer_animation and stop_layer_animation script functions
- feat(animation): root motion moves the entity by the root bone's movement, with optional yaw and an extract-only mode
- feat(animation): clips can be retargeted from another rig with a .skel rest pose and a bone name map
- feat(animation): blend shapes can be keyed in clips and play, blend and layer with the skeleton
- feat(animation): the Face panel's blend shape sliders are keyable, with one timeline track per shape
- feat(import): glTF blend shape animation is imported as blend shape tracks
- feat(import): FBX blend shapes are imported as morph targets, with their animation
- feat(import): skinned models write a rest skeleton beside their clips, and clips from another model are retargeted through it

## 2026-10-24 13:00
- feat(animation): Generate Skeleton rigs the fingers, found from the shape of each hand

## 2026-10-24 12:31
- fix(animation): a blink no longer tears the skin across the bridge of the nose
- feat(animation): a face rig can be built on a head with painted-on eyes, such as a photo scan

## 2026-10-24 10:37
- fix(animation): a face rig's blink closes the eyes fully, measured from each head's own eye opening

## 2026-10-24 10:24
- fix(animation): a model whose bone names collide with another rigged model in the scene keeps playing its clips, on the stage and in the scene

## 2026-10-24 10:03
- fix(animation): a model's clips play again straight after rigging it, removing its rig or reloading its file, without restarting the editor

## 2026-10-24 09:53
- feat(animation): the Face Rig panel shows a head's meshes as one row per kind, with the names on hover, instead of a line per mesh

## 2026-10-24 09:49
- fix(animation): rig points can be placed on any model on the stage, not only on ones that happen to sit clear of the editor's hidden preview objects

## 2026-10-24 09:36
- fix(animation): a face rig's jaw opens the mouth instead of stretching the inside of the lips

## 2026-10-24 09:19
- fix(animation): a face rig splits the jaw's skin where the lips meet, wherever on the lips their points were placed

## 2026-10-24 09:02
- fix(editor): spin sliders (the Face panel expressions, the Pose tab's Turn X/Y/Z, the Material panel's Cutoff) now change the value they show
- fix(animation): posing a model on the stage reaches the real bones again after rigging it

## 2026-10-24 08:18
- fix(build): the plugin SDK now lists the crates inside the shared images, so an installed plugin can use a Bevy-based crate
- fix(build): `cargo renzora` says when it is staging the plugin SDK instead of sitting silent after the build

## 2026-10-24 08:09
- feat(export): an Avian physics engine toggle, off by default for a project that simulates with another physics plugin

## 2026-10-24 05:29
- feat(plugins): bundled plugins, ordinary plugins in the checkout's `plugins/` folder that `cargo renzora` compiles into the binary and that delete with their folder
- refactor(physics): avian is now the bundled `avian_physics` plugin rather than an engine crate
- feat(plugins): an installed plugin can depend on a Bevy-based crate such as a physics engine, built against the engine's own Bevy
- feat(build): `cargo renzora remove` also removes a bundled plugin
- feat(physics): the Console warns when no physics engine is installed

## 2026-10-23 12:38
- feat(materials): a Premultiplied alpha mode for glass, which keeps its reflections at full strength however clear it is
- feat(materials): the Material panel sets a material's alpha mode, mask cutoff and Double Sided
- fix(materials): the material preview shows a procedural material's alpha mode and Double Sided
- fix(editor): undoing the delete of a model no longer leaves the loading overlay stuck on Processing models
- feat(animation): the stage's model picker lists the scene's models and the project's model files, adding a file to the scene when it is picked
- feat(editor): the skeleton gizmo in the viewport draws bones as lines and rings coloured by side, the same as the Animation workspace's stage
- fix(editor): a rigged model's bones no longer fill the Hierarchy; anything attached to a bone still shows under the model

## 2026-10-23 11:38
- feat(physics): joints (fixed, ball, hinge, slider and distance) through the physics API, on any physics engine
- feat(physics): collision layers on colliders, with Layers and Collides With checkboxes in the inspector
- feat(physics): a collider can be turned relative to its entity, with a Rotation row in the inspector
- feat(physics): continuous collision detection for fast bodies, as a toggle on the Physics Body
- feat(physics): collision start and end events carry the contact point, normal and impulse
- feat(scripting): `apply_torque`, `apply_angular_impulse` and `set_angular_velocity`
- feat(physics): overlap queries, and ray and shape casts usable from any exclusive system
- feat(physics): ragdolls, parkour and navmesh obstacles run on whichever physics engine the project picks
- feat(physics): the log says which physics engine runs the 3D and 2D worlds once a project loads
- fix(physics): ragdoll and other joints hold together; avian was built without its joint solver
- fix(physics): removing a body or collider component at runtime takes it out of the simulation
- fix(physics): a collider offset on a 3D body is kept instead of being reset by avian
- refactor(plugins): the `renzora::avian3d` and `renzora::avian2d` re-exports are gone; plugins use `renzora::physics`

## 2026-10-23 10:25
- feat(animation): the Animation workspace is an isolated stage with Rig, Skin, Animate and Logic modes, and tool panels either side that change with the mode
- feat(animation): click a bone on the stage, turn or move it with the gizmo, and press K to key it into the clip
- feat(animation): pose tools: reset to rest, mirror and flip poses, copy and paste poses, two-bone IK for arms and legs, and a pose library saved in the project
- feat(animation): generate a Mixamo-compatible skeleton for a model that has none from seven points clicked on the stage, keeping the original file
- feat(animation): Skin mode: auto weights, a weight brush with heat-map view and mirroring, test bends and range of motion, saved into the model file
- feat(animation): build a face rig on a head from four points, pose it with expression sliders, and generate lip sync from a recording and blinks
- fix(animation): a bone track with a single key holds that pose instead of doing nothing
- fix(animation): a second copy of a rigged model plays its clips on every bone

## 2026-10-23 05:12
- feat(physics): Project Settings > Physics picks the physics engine for the 3D and 2D worlds, and switches the open scene straight away

## 2026-10-23 04:45
- feat(physics): a plugin can register its own physics engine as a backend, with avian as the bundled one
- fix(physics): `apply_force` from a script now pushes the body instead of doing nothing

## 2026-10-23 03:34
- feat(editor): floating panel windows on Windows have the native title bar and join Windows Snap like the main window
- feat(particles): a plasma storm effect in the effect library generator

## 2026-10-23 03:01
- feat(animation): a track height slider on the timeline toolbar
- feat(animation): a new property track appears at the top of the track list, selected and scrolled into view

## 2026-10-23 02:39
- fix(test): the planar reflection shader test no longer fails at random in CI

## 2026-10-23 02:24
- fix(build): `cargo renzora` prints its plugin build progress and no longer repeats every compiler warning
- fix(editor): the themed surfaces no longer log four shader-path warnings on every start
- fix(inspector): a component's label column is only as wide as its longest label, so the value boxes get the rest of the row

## 2026-10-23 01:52
- perf(build): `cargo renzora` compiles your installed plugins itself, so the editor no longer opens a setup window to build them on launch
- perf(build): `cargo renzora` builds incrementally, so a small edit rebuilds in seconds instead of recompiling its whole crate
- fix(editor): a long document name in the scene switcher ends in "…" instead of hiding its save and close buttons

## 2026-10-23 01:02
- fix(editor): closing a document from the scene switcher leaves the switcher open
- fix(2d): Shift-dragging a selected sprite's handle resizes it instead of starting a selection box
- perf(plugin): a Marketplace plugin is compiled during the install, so the restart goes straight into the editor
- perf(build): `cargo renzora` no longer relinks the engine twice per run, and a build with nothing to do takes seconds
- perf(build): switching between `cargo renzora` and a plain cargo build no longer rebuilds the TLS stack and the editor

## 2026-10-22 16:07
- fix(editor): toasts are shown again, above dialogs and the tutorial card
- fix(scene): Save Scene As no longer changes the boot scene
- fix(scene): Save Scene As restores a minimised editor and stays in front of it, so its replace prompt can no longer open hidden
- fix(scene): a remembered scene or tab whose file is gone is dropped on open, instead of becoming the target of every save
- fix(scene): opening a scene by a project-relative path works
- fix(play): the game closes when the editor closes, crashes or is ended
- fix(marketplace): the marketplace's toast stack is no longer saved into the open scene

## 2026-10-22 14:16
- feat(assets): renaming or moving an asset updates the paths written in scripts, including scripts open in the Code Editor

## 2026-10-22 12:42
- fix(assets): renaming or moving an asset updates every object in the open scene that uses it, so saving no longer brings the old path back
- feat(assets): a rename or move warns when a reference to the asset could not be updated

## 2026-10-22 11:45
- fix(editor): pressing Tab in a number field keeps the typed value and moves to the next field

## 2026-10-22 11:08
- fix(hierarchy): Duplicate in the hierarchy right-click menu copies every component, like Ctrl+D, instead of making an empty entity at the origin
- fix(physics): reopening a scene no longer resizes the colliders of rotated objects

## 2026-10-22 09:40
- feat(particles): the effect library generator gains a `popular` set (explosion, fireworks, confetti, healing aura, sparks, coins, hearts, petals, snow, shield, teleport)
- feat(particles): the effect library generator gains a `stress` set for profiling GPU simulation, ribbons, sub-emitters, mesh particles, lights, sorting and CPU collisions

## 2026-10-22 06:21
- fix(particles): GPU emitters no longer crash the editor with a pipeline validation error on the state buffer
- feat(particles): the effect library generator gains a showcase set and an `--only <category>` option

## 2026-10-22 05:34
- fix(svg): the bundled Noto Sans font ships with its SIL Open Font License text

## 2026-10-22 04:58
- feat(particles): solid particles write the deferred G-buffer on deferred cameras, with a per-emitter Render Method (Auto, Forward, Deferred)

## 2026-10-22 04:54
- feat(assets): `.svg` and `.svgz` files load as images everywhere an image is accepted, and hot-reload
- feat(assets): an SVG's output size, sRGB, mipmaps and alpha are set in an optional `name.svg.toml` beside it
- feat(assets): pictures embedded in an SVG load from `data:` URIs or project paths, and editing one redraws the SVG
- feat(assets): SVG text uses the bundled Noto Sans plus the project's own fonts, never system fonts
- feat(editor): SVGs show an image icon and thumbnail in the asset browser and drop into material, particle, sprite, tileset and UI image slots
- feat(export): an exported game ships each SVG with its settings file, embedded pictures and fonts
- fix(export): a reference that climbs out of the project with `../` is no longer packed
- refactor(assets): every image extension list now reads one shared `renzora::IMAGE_EXTENSIONS`

## 2026-10-22 04:02
- feat(particles): any 3D particle can wear a project `.material` (quads, ribbons and meshes) with the material's full PBR shader
- feat(particles): particles wearing a project material run on the GPU backend too
- feat(particles): solid particles cast shadows and write the depth, normal and motion-vector prepasses, on both backends
- feat(particles): a Cast Shadows setting turns shadows on for blended particles or off for solid ones
- feat(particles): Multiply and Alpha to Coverage blend modes, on both backends and in 2D
- feat(material): Particle Color, Particle Age, Particle Random and Particle Velocity nodes read the particle a material is drawn on
- feat(particles): converted Hanabi effects keep their multiply blending

## 2026-10-22 03:58
- feat(particles): sub-emitters run on the GPU backend, every trigger, on both sides of a rule
- feat(particles): ribbons of both kinds run on the GPU backend
- feat(particles): a ribbon can be a round tube, on both backends
- feat(particles): an emitter's Draw Order can be Index, Oldest First, Youngest First or View Depth
- feat(particles): a World emitter can inherit a share of its entity's velocity
- feat(particles): the Particle Output's Emission pin scales the colour's HDR brightness over a particle's life
- feat(particles): emitters joined by a sub-emitter rule share one backend, and Running On names the partner that keeps them on the CPU
- feat(particles): converted Hanabi effects carry their HDR intensity as the Emission pin

## 2026-10-21 20:31
- refactor(particles): the old bevy_hanabi particle system and its editor are removed; `.vfx` is the only particle system
- feat(particles): `.particle` files still play, converted to an effect in memory as they load
- feat(particles): scenes with old Hanabi effects load with a Particle System in their place
- feat(editor): opening a project writes a `.vfx` beside each `.particle` that has none and lists each one in the Console
- feat(editor): scene effects that use a `.particle` are pointed at its `.vfx` once one exists
- feat(editor): double-clicking a `.particle` opens its `.vfx` in the effect editor
- feat(preview): the marketplace preview plays `.vfx` effects and still plays old particle definitions
- fix(editor): the Assets panel and the hierarchy no longer create old-format `.particle` files

## 2026-10-21 19:13
- feat(particles): Gravity Well and Orbit forces, stable at any frame rate, and the Attractor no longer overshoots its point
- feat(particles): a Conform To Sphere force that draws particles onto a sphere and holds them there, as Hanabi's did
- feat(particles): a Collide Scene node bounces particles off the scene's physics colliders (CPU only)
- feat(scripting): `vfx_set_param` and friends set an effect's Parameter nodes by name while it plays
- feat(particles): converted Hanabi effects keep their conform to sphere, attractors and orbit instead of approximating them

## 2026-10-21 18:54
- feat(particles): emitters can draw each particle as a built-in or model mesh that tumbles, follows its velocity or turns about an axis, on the CPU and the GPU
- feat(particles): particles can be lit by the scene's lights, and mesh particles can wear a project `.material`
- feat(particles): Opaque and Alpha Mask blend modes write depth and draw with the scene's solid geometry, with no sort
- feat(particles): particle sizes can be set in screen pixels, so they stay the same size at any distance

## 2026-10-21 17:02
- fix(rendering): Fit to Mesh takes a planar reflection's angle from the glass itself, so a window wall turned off the mesh's axis reflects in the right place

## 2026-10-21 16:34
- fix(rendering): Fit to Mesh puts a planar reflection on the mesh's largest sheet of glass facing the chosen axis, and faces it the way the glass faces
- fix(editor): planar reflection warnings appear in the Console

## 2026-10-21 16:23
- fix(rendering): a planar reflection's plane goes through its mesh (Fit to Mesh) instead of the entity's origin, so imported windows reflect the right place
- feat(rendering): planar reflections gain Flip and Plane Offset, and the gizmo shows the plane actually used, in amber when the mesh is too deep to be one flat surface

## 2026-10-21 16:18
- feat(particles): large emitters simulate and draw on the GPU from the same graphs, with the CPU as the fallback
- feat(particles): an emitter Backend setting (Auto, CPU, GPU), with a Running On row explaining the choice
- feat(particles): emitters can sort their particles back to front
- feat(particles): the preview stats chip shows CPU or GPU
- feat(particles): a GPU Stress template with 200,000 sparks
- feat(materials): mirror and wet ground example materials for testing planar reflections (test project only)

## 2026-10-21 15:24
- feat(particles): curl noise takes octaves, lacunarity and persistence
- feat(particles): a Max Speed output pin and Speed Limit and Drag force nodes
- feat(particles): emitters can light the scene with point lights that follow their particles
- feat(particles): ribbon rendering, as per-particle trails or strips through the particles
- feat(particles): sub-emitters spawn another emitter's particles on birth, death or an interval
- feat(particles): plane, sphere and box collision nodes with bounce, friction and kill on hit
- feat(particles): the fire presets light their surroundings and their embers bounce off the ground
- feat(particles): the .particle converter now maps noise octaves, velocity limits, kill zones, ribbons and the effect light

## 2026-10-21 14:40
- feat(particles): effects can key parameters, bursts and emitter on/off over their own time
- feat(timeline): the Timeline shows and edits the selected particle effect's tracks beside its animation, on one clock
- feat(particles): right-click a value field in the effect graph to Animate it

## 2026-10-21 14:33
- fix(particles): the Particle System inspector shows one transport control (play, pause, stop, restart) with the current state, and the effect slot's edit button beside it
- feat(particles): particles react to the world wind through new Wind and Wind Force nodes
- feat(particles): procedural flame and smoke shading, a Blackbody node and a layered Realistic Fire preset

## 2026-10-21 14:10
- fix(particles): the effect graph's emitters are chips on one header strip with the graph actions, and the preview keeps only its dropdowns, Restart and an options menu over a dark grid by default

## 2026-10-21 13:46
- feat(particles): convert `.particle` effects to `.vfx` from the Assets panel, the Hanabi editor's banner, the Effect slot, or the `convert_particles` example
- fix(particles): opening a `.particle` shows the Hanabi editor in the Particles workspace again

## 2026-10-21 13:01
- fix(editor): asset slots in the Inspector no longer show a reset button that did the same as their clear button

## 2026-10-21 12:56
- feat(editor): a selected Planar Reflection shows its reflecting surface and normal in the viewport, in red with a console hint when the entity has no mesh to reflect on

## 2026-10-21 12:33
- feat(rendering): Planar Reflection component and Add Entity > Mirror, with true reflections that include particles and transparent objects
- feat(particles): a node-graph editor for `.vfx` effects, with live preview, emitter tabs, curve and gradient editing, undo and Save
- feat(particles): New Particle Effect opens a template gallery from the Assets panel and the editor
- feat(particles): `.vfx` files open in the Particles workspace from the Assets panel and can be dragged into the viewport

## 2026-10-21 11:30
- feat(editor): particle systems have a viewport gizmo (a sparkle icon, plus the emitter shape when selected) and can be clicked to select
- fix(editor): the selection box and transform gizmo on a particle system no longer jump around with the particles

## 2026-10-21 10:57
- feat(particles): new node-graph particle system for 2D and 3D (`.vfx`) with a Particle System preset, playback inspector and five built-in effects
- feat(scripting): `vfx_play`, `vfx_pause`, `vfx_stop`, `vfx_restart`, `vfx_burst` and `vfx_set_time_scale` control `.vfx` effects

## 2026-10-21 09:22
- fix(animation): picking another clip while previewing switches the model to it, including after clips were added to an animator one by one

## 2026-10-21 09:17
- feat(editor): the Shape Library gains 53 new shapes, including polyhedra, roofs, turning stairs, pipe fittings and a new Props group

## 2026-10-21 09:11
- feat(timeline): drag the ruler's loop band to move it, and its right edge to set the loop end
- fix(timeline): ruler time labels no longer disappear while dragging a handle
- feat(timeline): All tracks shows a diamond per key time; drag one to retime that moment on every track
- fix(timeline): thinner loop strip line in the ruler
- fix(timeline): the transport no longer shifts as the time readout changes
- feat(timeline): I/O set the loop range at the playhead, Home/End jump to it, Shift+Home/End to the clip ends

## 2026-10-21 08:51
- fix(editor): preview spheres stand pole-up with their UV seam behind them, so UV patterns no longer split across the middle
- fix(editor): Shape Library thumbnails are lit from the side with a rim light so shapes read in 3D instead of as silhouettes

## 2026-10-21 08:41
- fix(editor): opening a material with a rigged model selected no longer crashes the editor

## 2026-10-21 08:20
- feat(editor): the Shape Library shows lit 3D renders of each shape in categories, with a sidebar, foldable sections and a tile-size slider
- fix(editor): Backspace or Delete while typing in a node graph comment or number field no longer deletes the selected nodes

## 2026-10-21 07:52
- fix(editor): material, shader and asset preview spheres no longer show a jagged seam on UV-driven materials

## 2026-10-21 07:46
- feat(timeline): drag the ruler's start handle to set where preview looping restarts
- fix(timeline): dragging a scrollbar no longer moves the playhead
- feat(timeline): drag the playhead by its needle or time badge
- feat(timeline): right-click a track to delete or disable it
- fix(timeline): the All tracks row shows a stack icon instead of a caret that did nothing
- feat(editor): the asset right-click menu leads with its actions, keeps Delete last, and moves the create list into a New submenu
- fix(editor): clicking empty space in the Hierarchy no longer deselects
- fix(editor): a narrow Assets panel switches to the tree-only view sooner instead of squeezing one tile column
- feat(editor): scroll over a mixer pan knob to adjust it, Ctrl+scroll for fine steps
- fix(editor): search overlay section headers and labels are back to the original, smaller style
- fix(animation): adding or choosing a clip in the editor no longer starts the model animating while the timeline is stopped

## 2026-10-21 06:54
- fix(editor): procedural materials show in the Material Preview and asset thumbnails instead of a plain white mesh in deferred projects
- feat(editor): the timeline pans with a middle-drag, or a right-drag on empty space
- feat(editor): the timeline ruler marks the clip as a blue band between a start and an end handle, with more room before time zero
- fix(editor): the timeline shows the ordinary pointer over empty space and a grab hand only over keys
- fix(editor): animation panels keep their entity when the selection is cleared and restore the clip last open on each entity

## 2026-10-21 06:44
- feat(editor): the empty-scene starter in the Hierarchy is a grid of starter tiles with one-click common entities (Cube, Sphere, Plane, Light, Camera, Empty)
- feat(editor): node graphs have a Comment toolbar button and a Comment entry in the right-click menu, and C with nothing selected adds an empty comment at the cursor

## 2026-10-21 06:32
- fix(editor): number fields show an unlimited value such as the default attenuation distance as ∞ instead of 1e37, and accept ∞ or inf when typed

## 2026-10-21 06:26
- feat(editor): node graph nodes use a darker body so they stand out from the canvas

## 2026-10-21 06:15
- fix(import): a model imports into the folder picked in Destination, not the folder the asset browser was showing when it was dropped

## 2026-10-21 06:07
- fix(editor): the Assets breadcrumb folds a long path into one "…" instead of shortening every folder to "…"

## 2026-10-21 05:40
- fix(editor): switching workspace no longer rebuilds the dock a second time, which made the panels flicker
- fix(editor): dragging a cable out of an input pin and releasing it on the canvas opens the add-node menu
- feat(editor): the add-node menu resizes from its corner, and its category column can be dragged wider
- feat(editor): the scene switcher keeps its search and scenes fixed while open documents scroll, and sets the boot scene from a star on each scene
- feat(editor): the Mixer's pan knob is larger, easier to see, and shows its value in the middle
- feat(editor): graph nodes have a dark body, a shadowed edge and short pin labels, with values right after them
- feat(editor): the material graph's toolbar has more room, with the view controls at the right edge
- feat(editor): the Inspector's fixed header sits on a slightly lighter surface

## 2026-10-21 05:02
- feat(editor): the add-node menu is wider, keeps names on one line, shows each node's pins and category counts, and describes the node under the cursor

## 2026-10-21 04:51
- feat(editor): the scene switcher has a search box, project scenes beside open documents, and open documents grouped by type
- feat(editor): the Mixer's strips are wider cards with a full-width colour bar, a dB scale, the bus's inserts and full-width mute and solo
- feat(editor): graph canvases draw a square line grid
- feat(editor): an unconnected graph pin is drawn as a ring, a connected one filled
- feat(editor): the material graph's toolbar uses flat buttons, with Apply as the one filled action
- fix(editor): graph nodes size to their value fields and line them up, instead of letting them spill past the edge
- fix(editor): the code editor stops scrolling once the last line reaches the bottom

## 2026-10-21 04:12
- feat(editor): graph nodes are compact, with each value editor on its pin's row and inputs and outputs sharing rows
- feat(editor): graph node headers fade from the node's colour
- fix(editor): the Timeline, Console and Inspector no longer use flat grey fills

## 2026-10-21 04:01
- feat(editor): the Mixer has Mixer, Routing and Metering pages
- feat(editor): the Mixer's Routing page sets each bus's output and its reverb and delay sends
- feat(editor): the Mixer's Metering page shows peak hold and latched clip lights per bus
- feat(editor): the Mixer's top bar has labelled Compact / Large, Horizontal and Add bus controls
- feat(editor): a Large mixer strip shows a dB scale, and a routed strip shows where it feeds
- feat(ui): ember's segmented control can be two-way bound

## 2026-10-21 02:55
- feat(editor): the Console has a new flat layout with level pills that show counts, a category menu and a Follow button
- feat(editor): clicking a Console line opens its details, with Copy and clickable entity ids
- feat(editor): typing `/` in the Console lists matching commands, completed with Tab
- fix(editor): pressing Enter in the Console's command box runs the command again

## 2026-10-21 02:39
- feat(editor): the Assets tree box-selects files and folders by dragging in its empty space
- feat(editor): Shift+Click on a folder in the Assets tree selects it and everything inside it
- fix(editor): folders selected together in the Assets tree are highlighted
- feat(audio): a bus can be routed into another bus, and can send to the shared reverb and delay

## 2026-10-21 01:52
- fix(editor): selecting a clip in the Timeline frames it to fill the panel
- feat(editor): clips can be renamed from the Timeline's clip picker
- feat(editor): the Timeline's track list can be resized by dragging its edge
- fix(editor): scrolling the Timeline's track list no longer draws the top row over the filter box
- feat(editor): the Inspector's page strip has an All page showing every component, and opens on it
- feat(editor): the Timeline's track list resize bar is thicker
- fix(editor): the Inspector's page tooltips spell out the component count
- fix(editor): the Timeline's zoom readout no longer wraps, and its clip picker has no tooltip
- feat(editor): the Animator component adds clips through a drop area, several at once, and its clip cards are darker

## 2026-10-20 15:47
- fix(editor): the cursor returns to where you pressed after a right- or middle-drag in the viewport

## 2026-10-20 15:31
- feat(editor): the Timeline has horizontal and vertical scrollbars
- feat(editor): the Timeline zooms in much further, and its rows can be made taller from the ⋯ menu or with Alt+wheel
- fix(editor): the Timeline's clip picker has no grey background until hovered

## 2026-10-20 14:24
- feat(editor): the Timeline has a single-row toolbar, a nested track list with a filter, and key runs instead of walls of diamonds
- feat(editor): Timeline box-select, multi-key drag, copy/paste and a key popover for time, value and easing
- feat(editor): a Timeline Curves view of the selected track
- feat(editor): the Timeline's empty state offers Record, Key a property, or Use an existing clip
- fix(editor): Timeline lanes are flat, with no odd/even stripes, and the rows scroll vertically

## 2026-10-20 14:01
- feat(editor): Animator clips are tidy cards with a labelled Speed field and a loop toggle beside the name, and the file path on its own line

## 2026-10-20 13:54
- feat(editor): with nothing selected, the Inspector shows the scene: its world environment's settings, the boot scene and start camera, and entity, mesh and triangle counts
- fix(editor): the Inspector header's eye and lock sit on the name field's line, and the lock turns red while the Inspector is pinned
- fix(editor): Hierarchy label colours show as a soft line down the row's edge and a tinted icon, with no row fills or coloured names
- feat(editor): dialog and overlay close buttons share one darker style
- feat(editor): Add Component, Add Entity and Add Panel category headers sit on a soft band of their colour instead of a line
- fix(editor): the Add Component, Add Entity and Add Panel category sidebar scrolls when it has more categories than fit

## 2026-10-20 13:24
- feat(editor): the Inspector's pages are a strip of icon tabs under the header instead of a rail down its left edge, so the cards use the full panel width
- feat(editor): the Inspector header's name is an always-visible text field

## 2026-10-20 13:19
- fix(editor): panels at the left and right of the window sit as far from its edge as they do from each other
- feat(editor): the Assets breadcrumb shows no pill at rest and takes the toolbar buttons' hover colour

## 2026-10-20 12:59
- feat(editor): the category list in Add Component, Add Entity and Add Panel scrolls to a section instead of filtering, and section headers slide their section open and shut

## 2026-10-20 12:34
- feat(editor): Add Component, Add Entity and Add Panel share one compact picker, three items to a row with each icon beside its name

## 2026-10-20 11:54
- feat(editor): the Assets toolbar has one Import button, New Folder, the breadcrumb, a "Search in folder" box, sort and grid/list buttons, with item count and tile size in a footer
- feat(editor): the Assets breadcrumb folds long paths into "…" and every level opens a menu of its subfolders
- feat(editor): the Assets folder tree switches between Project, Recent and Favourites with a sliding switch instead of a tab row

## 2026-10-20 11:49
- feat(editor): the Inspector shows one page of components at a time, picked by category, with Info and Relations pages
- feat(editor): the Inspector header shows a large icon tile in the entity's colour, its name as click-to-edit text, and what it is and which model it came from
- feat(editor): clicking the Inspector's icon tile opens one popover for the label colour swatches and a searchable icon grid
- feat(editor): the Inspector toolbar leads with a solid Add button and its filter has the magnifier inside
- feat(editor): Add Component groups by the Inspector's pages, opens on the current page, and switches to the added component's page
- fix(editor): sky, fog, atmosphere, terrain and environment map components file under Environment, and SSAO and SSR under Post Process

## 2026-10-20 10:47
- feat(editor): the active document in the switcher's list has a save button, amber while it has unsaved changes
- feat(editor): opening an Inspector component scrolls the panel just far enough to show it
- feat(editor): Add Component and Add Entity tiles are flat until hovered, and long names wrap instead of being cut

## 2026-10-20 10:30
- feat(editor): Add Component and Add Entity show a grid of tiles coloured by category instead of a striped list
- fix(editor): a component registered twice no longer appears twice in Add Component

## 2026-10-20 10:23
- feat(editor): menu rows highlight with a soft accent pill instead of a solid block
- feat(editor): the main menu colour-codes its icons: create, open, save, import, export and Marketplace each have a colour

## 2026-10-20 09:39
- feat(editor): the top bar's switcher names the open document of any kind, such as `test / gold.material`, and lists every open document with a close button
- feat(editor): the document tab strip and its Settings option are removed; open documents live in the switcher

## 2026-10-20 08:44
- feat(editor): the Import overlay's tiles are tinted in their own colour and carry one-word names
- feat(editor): the scene's Saved or Unsaved state shows in the status bar beside Ready
- fix(editor): long values no longer run out of text inputs, so the Inspector's entity name stays inside its box
- feat(editor): the Inspector's entity header sits at the top, with the filter, Add Component and expand-all in one toolbar beneath it
- feat(editor): the Scripts card's "+" moves to its header and opens a searchable script picker overlay
- feat(editor): the Scripts drop zone has no background and outlines itself only while a script is dragged over it
- fix(editor): long names in the hierarchy and asset tree end in "…" instead of being cut mid-letter, with the full name on hover

## 2026-10-20 08:34
- feat(editor): Inspector cards and their headers have a faint dark edge
- feat(editor): number field value bars are rounded at both ends and mark the value with a brighter edge
- fix(editor): number, text and dropdown fields in every Inspector component stretch to the row's width
- fix(editor): the Inspector label column is wider, so longer field names are no longer cut off
- feat(editor): Inspector action buttons span the row instead of repeating their name in a label

## 2026-10-20 06:41
- feat(editor): tree rows in the hierarchy and asset tree indent one caret width per level, so a child's caret sits under its parent's icon
- feat(editor): the assets Import and Add buttons open a centred overlay with colour-coded rows
- feat(editor): the Play button matches the Marketplace button's style
- feat(editor): the top bar is a step lighter than the Windows title bar
- feat(editor): workspace tabs show a hover wash, and the active one is a blue pill instead of an underline

## 2026-10-20 06:05
- feat(editor): a scene switcher at the left of the top bar shows the current scene and its saved state, and opens any project scene
- feat(editor): Play moves to the right of the top bar, beside the Marketplace
- feat(editor): the Scenes panel is removed; the scene switcher does its job
- feat(editor): on Windows 11 the title bar takes the top bar's colour
- feat(editor): the hierarchy and asset tree drop their guide lines and use larger text, icons and rows
- feat(editor): the assets tree button is called Import, and create-asset menus show one line per type
- feat(editor): menus use larger text and roomier rows
- feat(editor): Inspector cards hold their header inset and fully rounded, on a neutral surface

## 2026-10-20 05:29
- feat(editor): each Inspector component is a card with its header inside, and its rows are no longer striped
- feat(editor): the hierarchy and asset tree drop their odd/even stripes and highlight the selected row with a rounded pill
- feat(editor): Inter is the default UI font, with Noto Sans still available in Settings

## 2026-10-20 04:04
- fix(editor): the Game panel registers its window placement through the panel scope, so the test suite passes again

## 2026-10-19 21:09
- fix(ci): the web build uses the wasm-bindgen version the lockfile asks for, so it builds again
- fix(ci): the macOS disk image is retried when the runner briefly holds the app bundle

## 2026-10-19 20:59
- fix(rendering): scenes with many point lights no longer flash wrong lighting for a few frames on load
- fix(rendering): Solari no longer warns about a missing sky light at night
- fix(editor): the striped loading bar's lighter bands are a darker blue

## 2026-10-19 14:18
- fix(editor): pressing Play opens the Game panel with the running game in it, instead of turning the viewport into a blurry square
- fix(editor): an embedded game keeps its place in the Game panel if its window is restyled

## 2026-10-19 14:02
- fix(rendering): the night sky is dark again instead of a flat grey overcast

## 2026-10-19 13:26
- fix(rendering): Solari's Suppress Shadow Maps works again, so lights no longer render shadow maps nothing reads while Solari is on
- perf(rendering): the Solari denoiser's blur passes read a compact per-pixel guide instead of decoding the G-buffer for every tap
- feat(rendering): Solari reports separate GPU timings for each lighting and denoiser stage

## 2026-10-19 12:23
- refactor(rendering): the opt-in DLSS Ray Reconstruction build is gone, since Solari has its own denoiser

## 2026-10-19 12:01
- fix(scene): a scene saved at night no longer loads with the sun shining at full strength from below the horizon

## 2026-10-19 11:19
- feat(rendering): Solari has a built-in denoiser that works on any ray-tracing GPU, with a Denoiser toggle in its inspector

## 2026-10-19 10:42
- fix(rendering): mirror-smooth surfaces such as puddles no longer render black under Solari
- fix(rendering): emissive surfaces are as bright under Solari as without it, so they bloom again

## 2026-10-19 10:21
- fix(rendering): moving the sun under Solari updates the lighting straight away instead of keeping the old sunlight until Solari is toggled

## 2026-10-19 09:33
- feat(import): spec-gloss models bake their glossiness into a roughness texture, so their materials import as plain StandardMaterials
- fix(import): spec-gloss surfaces with no specular, such as brick and plaster, import matte instead of shiny

## 2026-10-19 09:21
- fix(materials): node-graph materials render correctly under deferred rendering and Solari instead of falling back to an approximation
- fix(materials): imported spec-gloss materials no longer turn into mirrors in the deferred and shadow passes
- fix(rendering): Solari now traces meshes with node-graph materials, so they cast shadows, bounce light and appear in reflections

## 2026-10-19 08:38
- change(rendering): Solari ray-traced lighting is built into the engine and no longer a marketplace plugin; delete an installed `plugins/solari` copy
- fix(export): an exported game keeps Solari whenever one of its scenes uses the Solari Ray-Traced GI component

## 2026-10-19 08:12
- change(editor): Play always runs the game as its own process, and the editor stays usable while it runs
- feat(editor): a Game panel shows the running game inside the editor, with Embed Game in Editor to turn it off (Windows)
- change(editor): the play target dropdown, VR Headset play, Scripts (Simulate) mode and in-viewport play are removed
- fix(editor): animated models, cloth and navmesh agents no longer move while editing

## 2026-10-19 06:52
- feat(editor): a model can be dropped on the viewport before it has loaded; a box marks the spot and a loading card shows until it appears there

## 2026-10-19 06:25
- change(plugins): the `#[post_process]` macro, `PostProcessPlugin<T>` and `add_post_process` are removed; a fullscreen effect is an effect file on a Post Process component, and a plugin's own pass uses `add_render_pass`
- change(marketplace): the 53 post-process effects are shader assets in the Shaders category, published to their existing listings as 2.0.0

## 2026-10-19 05:38
- fix(editor): dropping a post-process effect file on the viewport no longer crashes the editor; it adds the effect to the scene's Post Process list
- feat(editor): dropping an effect file on a Hierarchy row adds it to that entity's Post Process list
- fix(materials): a scene that names an effect file as a mesh's material loads with a Console warning instead of crashing

## 2026-10-19 05:02
- feat(rendering): a post-process effect is a single `.wesl` file that declares its own sliders, and a Post Process component runs an ordered list of them on a camera
- feat(editor): drag an effect file onto the Post Process inspector to add it, then reorder, switch off or tune it there

## 2026-10-19 04:01
- fix(build): the engine compiles in a debug build again, which the particle system's Bevy 0.20 update had broken

## 2026-10-19 01:55
- feat(materials): the Material Preview shows a Sprite material live on a sample sprite instead of a sphere
- feat(materials): the add-node menu only offers nodes the material's domain can use, and a node it cannot use is marked red and takes no wires
- fix(materials): the Sprite Output's Color and Alpha pins no longer show a value box that would override the sprite
- feat(assets): a Sprite material's thumbnail is the sample sprite wearing it, tagged 2D
- feat(editor): dragging a material over something that cannot wear it shows a "not allowed" cursor and the drop does nothing
- feat(viewport): a Sprite material dropped on a sprite in the 2D view is applied to it
- feat(editor): dragged nodes in every node graph snap to the grid dots; hold Alt to place freely

## 2026-10-19 00:37
- fix(editor): the viewport stats, node-graph wires and grid, UI canvas rulers and scrollbars, 2D overlay, scale HUD and menu-bar logo spawn again instead of failing, which left the stats text piled in the window's corner
- feat(engine): `RENZORA_SHUFFLE_SEED=<n>` shuffles the order systems run in, to expose ordering bugs

## 2026-10-18 03:03
- refactor(ui): the editor and game UI track hover and press with Bevy's picking instead of the deprecated `Interaction`; plugins use `renzora_ember::UiInteraction` and `interaction::BLOCK` / `PASS_THROUGH`
- feat(ui): a row stays highlighted while the pointer is on a button inside it
- change(game-ui): a game's UI panel only stops a click reaching a 3D object behind it when it blocks

## 2026-10-18 02:24
- feat(materials): sprites can wear material graphs: Add ▸ Sprite Material in the Assets panel, then drag it onto a sprite in the Hierarchy
- feat(materials): a Sprite Color node reads a sprite's own texture at any UV, for waves, wobble and dissolves
- fix(materials): a Sprite material dropped on a 3D mesh, or a 3D material on a sprite, is refused with a Console line instead of failing to draw

## 2026-10-18 02:05
- refactor(materials): the material graph writes its shaders in WESL instead of the old dialect that had to be translated on every load
- fix(shaders): a `.wgsl` file written in WESL loads instead of failing as plain WGSL

## 2026-10-18 01:49
- feat(editor): a plugin or script system that panics is logged to the Console and the editor keeps running, instead of crashing

## 2026-10-17 19:03
- feat(editor): the window title reads "Renzora Engine" with the version and the open project's folder, replacing the version in the status bar
- feat(editor): the editor, launcher and setup windows show the Renzora icon in their title bar and taskbar entry
- fix(runtime): an exported game shows the window icon set in its project again

## 2026-10-17 17:21
- feat(editor): the editor and launcher windows use the operating system's own frame again, so they move, snap and resize like any other window

## 2026-10-17 16:08
- refactor(rendering): Lumen and screen-space GI are removed, leaving Solari as the engine's global illumination

## 2026-10-16 18:28
- feat(viewport): dropping a model that brought its own camera adds a default scene camera that rides it with the source's field of view, so Play shows the imported shot
- fix(import): FBX materials that share a name each keep their own material instead of rendering with the other's

## 2026-10-16 16:30
- feat(import): an FBX animated on its objects (doors, machines, a fly-through camera) imports with its moving parts intact and a clip that plays them
- feat(animation): a Follow Node component keeps an entity on a named node, so a scene camera can ride an imported camera

## 2026-10-16 13:35
- perf(viewport): the viewport renders only when the scene changes, so a heavy scene no longer slows the rest of the editor while nothing moves; Display > Render > Realtime renders every frame

## 2026-10-16 12:39
- fix(materials): imported materials render as plain PBR materials again instead of compiling a shader each, which also puts imported models back into Solari's ray tracing

## 2026-10-16 12:18
- feat(solari): `cargo renzora` builds in NVIDIA DLSS Ray Reconstruction whenever the DLSS SDK is set up, which denoises Solari on an RTX card under Vulkan
- fix(solari): switching Solari off and on again brings the ray-traced lighting back, and no longer switches a Deferred project to forward rendering

## 2026-10-16 11:32
- feat(solari): the Solari component has a Quality preset (Low, Medium, High, Ultra) that trades frame rate against noise
- fix(solari): Solari denoises again with ReSTIR, which Bevy 0.20 had switched off by default
- fix(solari): the Console warns when Solari has no sky light because the Environment Map is off
- docs(solari): the Solari page explains the sky light Bevy 0.20 added and the new Quality presets

## 2026-10-16 10:22
- fix(rendering): resizing the viewport with screen-space GI on no longer leaves the sky black until the camera moves

## 2026-10-15 21:36
- fix(scripting): opening a project no longer drops the editor to a few frames a second while its Rust scripts build
- fix(scripting): a Rust script that has not changed since the last launch loads without being recompiled

## 2026-10-15 21:12
- fix(rendering): sky lighting is no longer rebuilt every frame, which cost frame rate and left black patches in the environment

## 2026-10-15 20:15
- fix(editor): the status bar is back at the bottom of the window, and a floating dock window no longer grows past its own edge
- fix(materials): opening a project no longer freezes the editor while its materials are checked for shader errors

## 2026-10-15 14:53
- feat(engine): the engine runs on Bevy 0.20 and Rust 1.97.1
- feat(shaders): shaders are written in WESL, and `.wesl` files can be opened, edited, previewed and dropped onto meshes like `.wgsl`
- feat(shaders): a `.wesl` shader can import functions from another `.wesl` file in the project
- feat(shaders): shaders written for earlier versions (`#import`, `#ifdef`) keep working, including those in saved materials, themes and plugins
- fix(rendering): glass, water and Scene Color materials still refract the scene behind them
- fix(rendering): the "None" tonemapping mode still keeps colour grading and dithering

## 2026-10-15 13:35
- feat(viewport): a `.wgsl` shader can be dragged onto a mesh in the viewport or the Hierarchy to apply it

## 2026-10-15 06:31
- fix(assets): moving or renaming an asset updates the paths stored in the project's materials, scenes, particles and UI templates, so a moved model keeps its textures
- feat(materials): a `.material` changed on disk outside the Material Editor reloads in the viewport

## 2026-10-15 04:31
- feat(editor): a project opens in a centered 1600x900 window instead of maximizing
- feat(settings): Launcher Effects turns off the launcher cinematic and loading-screen haze, automatically on ultrawide and larger-than-4K displays
- feat(viewport): the log names the active cameras and the environment maps being filtered whenever either changes

## 2026-10-15 03:14
- perf(rendering): environment maps are only re-filtered while their sky, image or camera is changing, instead of every frame
- perf(viewport): the debug visualization and infinite grid no longer re-upload their GPU data every frame
- perf(ui): theme surface materials are only re-uploaded when their colors, image or animation actually change
- perf(editor): the material, shader, studio, particle and camera preview cameras stop rendering when their panel is not the visible tab

## 2026-10-15 02:22
- fix(settings): the renderer backend chosen in Settings now takes effect on restart instead of always falling back to Vulkan

## 2026-09-25 11:11
- fix(scripting): a Rust script that panics no longer brings up the crash dialog, and the Console names the script, the message and the line

## 2026-09-22 18:26
- docs(plugin): the editor API said a plugin cannot make its edits undoable, which stopped being true when the undo core moved to the contract crate

## 2026-09-21 19:17
- feat(camera): a plugin can move the viewport camera, framing an entity or looking from a point at a target

## 2026-09-18 16:27
- fix(game-ui): an `expand` canvas previewed over the viewport lays out like the shipped game, so edge-anchored UI reaches the edge
- fix(game-ui): a canvas root no longer keeps a preview scale that was saved into a scene, which shrank the UI in an exported game

## 2026-09-15 13:52
- fix(linux): the editor window carries an app id, so a dock can show its icon and pinning it works

## 2026-09-15 13:38
- feat(editor): asset context menus can copy project-relative paths

## 2026-09-15 13:16
- fix(plugins): deleting a plugin that is currently loaded works instead of failing on Windows, and the folder is reclaimed at the next start

## 2026-09-15 12:37
- fix(marketplace): updating an installed plugin works while the editor is open, instead of failing with "the directory is not empty"

## 2026-09-15 12:14
- feat(marketplace): an Updates view lists the installed plugins with a newer version published, and updates them
- feat(marketplace): a card says what you already have: grey Installed with a tick, or an amber Update when there is a newer version
- feat(update): the software update dialog lists plugin updates under the engine's own versions
- feat(settings): Settings ▸ Editor ▸ Plugins marks plugins with an update and counts them above the grid
- feat(settings): a Plugin Update Reminders switch decides whether the editor volunteers that a plugin is out of date
- feat(export): the exporter's Plugins tab marks any plugin that would ship out of date
- fix(marketplace): a category's card grid fills the width instead of leaving most of a card's worth of gap at the end of every row

## 2026-09-15 11:46
- feat(marketplace): a plugin states the engine each release was built for, so you are offered the newest version your editor can actually run instead of one that will not load
- feat(marketplace): the plugin store hides listings with no release for your engine, and shows the version you would get rather than the newest one published
- feat(marketplace): the update check now says when a newer version exists but needs a newer editor, instead of showing nothing
- feat(plugins): a plugin can add its own entry to the Assets and Attach create menus
- fix(assets): the Lua Script entry no longer appears when no Lua interpreter is installed
- fix(scripting): a plugin can implement a scripting language again, which fixes Lua
- fix(plugins): a plugin's artwork shows up in Settings and the exporter again, whatever image format it ships
- build(ci): every nightly now checks that the published plugins still compile against the engine it just built, on all six desktop platforms
- build: the macOS and Linux build artifacts no longer carry the application twice, halving them from 1.16 GB to about 660 MB
- feat(sdk): a plugin or Rust script that fails to build now writes the compiler's diagnostic to a `build.log` in its own build directory, so it can be read after the window that showed it has closed
- feat(inspector): a component the graphics quality tier has switched off now shows an amber warning in its header saying so, instead of looking broken
- fix(marketplace): installing a free asset without signing in now counts towards the creator's downloads, which it never did
- fix(marketplace): installing a multi-file asset counts one download instead of two
- feat(marketplace): opening an asset in the editor's store now counts a view, as opening its page on the website already did
- fix(particles): removing a particle effect, or pointing it at a different file, now works instead of leaving the old effect drawing or frozen
- fix(particles): clearing the effect file leaves the emitter empty rather than swapping in a default effect that keeps emitting
- fix(particles): editing a `.particle`'s spawn rate, burst count or timing now takes effect, which only its colours did before
- fix(particles): an effect's light is removed when its effect no longer has one
- fix(scene): a particle emitter no longer saves its live spawner timing into the scene file
- feat(scene): choose what happens when a scene is edited outside the editor while you have unsaved changes: ask, reload, or keep yours (Settings → Editor → Scenes)
- feat(scene): deleting a file the open scene still uses now warns and names the entities using it, instead of the mesh quietly vanishing
- feat(particles): a `.particle` edited outside the editor updates every entity using it
- feat(ui): a `.html` template edited outside the editor rebuilds the canvases using it
- fix(assets): a file saved by an editor that writes to a temporary name and renames it now hot-reloads, which covers most editors and previously reloaded nothing
- feat(engine): the editor watches the whole project, so a file edited outside it is picked up as soon as it is saved
- fix(engine): a file being saved is no longer reported while it is still half-written under a temporary name
- fix(assets): a texture, model or sound edited outside the editor reloads on save, which it never did before
- perf(scripting): a Rust script rebuilds when you save it rather than up to half a second later, and an idle project costs nothing to watch
- fix(scripting): opening a project no longer compiles every Rust script twice
- perf(editor): the Assets panel, the script picker and the material picker no longer re-read the project on a timer to notice files changed outside the editor
- perf(editor): the script and material pickers update from the file that changed instead of re-reading the project, so their cost no longer grows with project size
- perf(editor): the Scenes panel no longer reads the scenes folder off disk on every frame it is open
- perf(editor): the editor no longer stats the active theme's shader files every frame to notice a theme edit
- perf(editor): project fonts and language packs are picked up when they change rather than by re-reading their folders on a timer
- perf(editor): a folder tile in the Assets panel walks its contents once instead of every five seconds for as long as it is on screen
- feat(scene): a scene edited outside the editor reloads in the viewport, and says so instead of reloading when you have unsaved changes
- fix(scripting): the editor no longer stutters twice a second on a project with a lot of files, which the Rust script watcher was walking on the main thread
- fix(editor): the VR on/off line at startup is printed again, having been written before the logger existed and silently dropped
- feat(editor): every editor launch logs whether VR is on or off, and whether pipelined rendering is on
- feat(editor): the console names each viewport camera as it switches on or off, and says why
- fix(editor): the editor no longer loses a third of its frame rate just because an OpenXR runtime is installed; VR editing is opt-in with `--xr`
- feat(plugin): a plugin can use the engine's physics types, so physics plugins no longer carry their own copy
- feat(plugin): a plugin can declare script functions, which only engine crates could do before
- refactor(plugin): Solari, lens distortion, wind and water ship as installed plugins rather than in the binary
- refactor(plugin): there is one kind of installable plugin, and it is an ordinary Bevy plugin shipped as source
- refactor(scripting): a language backend is a plain Rust trait a plugin registers, rather than a C-ABI boundary
- feat(settings): Reset to Defaults no longer offers to clear plugin settings, which plugins now keep as ordinary resources
- refactor(net): the HTTP client is a plain Rust trait rather than a C-ABI boundary
- refactor(audio): the mixer is a plain Rust trait rather than a C-ABI boundary
- fix(net): a backend that panics now fails the requests already handed to it, instead of leaving them parked until their own timeouts
- perf(plugin): plugins build several at a time instead of one after another
- perf(plugin): the plugins that take longest to build start first, so one no longer trails after the rest have finished
- fix(plugin): a plugin's cargo build tree is deleted once it has been built, which was most of what an install kept on disk
- fix(plugin): the setup progress bar follows plugins finishing rather than starting, so it no longer jumps ahead and then stalls
- fix(plugin): a disabled plugin that has never been built now appears in Settings, so it can be turned back on
- fix(ci): the Windows build no longer fails its own MSVC runtime audit when there is nothing to report
- feat(ci): a manual build can target a single arch, such as `windows-x64`, instead of a whole operating system
- fix(windows): the engine, its plugins and exported games link the Visual C++ runtime in, so they start on a machine that has never installed the redistributable
- fix(macos): the editor no longer opens as "damaged" — the `.app` ships signed again
- feat(ci): macOS releases can be Developer ID signed and notarized when the signing secrets are set
