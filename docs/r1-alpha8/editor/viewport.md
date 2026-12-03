# Viewport and Camera

The viewport is your live view of the scene. This page covers moving the camera, the tools along its edges, and what you can switch on and off.

![The Renzora 3D viewport showing a street scene with a scooter selected and the coloured Move gizmo attached to it.](/assets/previews/viewport.png)

## Moving the camera

| Input | What it does |
|---|---|
| Right-click and drag | Look around |
| Right-click and `W` `A` `S` `D` | Fly forward, back, left, right |
| Right-click and `E` / `Q` | Fly up and down |
| Middle-click and drag | Orbit the focus point |
| `Shift` and right-click drag | Pan |
| Scroll wheel | Zoom |
| Hold `Ctrl` while moving | Move slowly, for fine adjustments |

The camera moves slowly when you are close to something and faster when you are far away, so small props and large levels both feel natural. `E` and `Q` ease off near ground level so you can settle onto the floor rather than punch through it.

Scrolling in slows down as you near whatever is in the middle of the view: each notch covers at most half the distance left to it, so you can zoom right up to a surface without overshooting into it. Once you are about two centimetres away, scrolling goes through at full speed, so you can still pass through a wall.

The camera draws anything more than a centimetre in front of it, so you can get right up to a small prop, or into a scene built at less than real size, without its near side being sliced away.

| Key | What it does |
|---|---|
| `F` | Frame the selection |
| `A` | Frame the whole scene |
| `Home` | Reset the camera |
| `End` | Move the focus point to wherever your cursor is pointing |
| `[` / `]` | Slow down, speed up (flying and scrolling) |

An **orientation gizmo** in the top-right corner shows which way the camera is facing. Click one of its balls to snap to that axis, or drag it to orbit.

Below it sits a cluster of four camera controls: **Reset View**, **Pan**, **Zoom** and **Grid**. Press and drag Pan or Zoom. Grid lights up while the floor grid is on.

## Straight-on views

| Key | View |
|---|---|
| `Numpad 1` | Front, with `Ctrl` for Back |
| `Numpad 3` | Right, with `Ctrl` for Left |
| `Numpad 7` | Top, with `Ctrl` for Bottom |
| `Numpad 5` | Switch between perspective and orthographic |

The same views are under **Camera** in the toolbar's options menu.

<!-- screenshot: viewport_camera_menu.png - the camera dropdown showing perspective/orthographic and the six view angles -->

## The toolbar

Along the top edge of the viewport, left to right: the tools, the snap steps, the shape menu, the options menu, and this viewport's own view-angle and World / Local controls. The shading menu and **Maximize** sit against the right edge.

The options menu (the sliders icon) holds four submenus: **Display**, **Gizmos**, **Snap** and **Camera**. Hover one to open it beside the menu. It is a 3D menu; in the 2D view an **Overlays** menu takes its place. **Save** and **Play** are in the editor's top bar.

<!-- screenshot: viewport_toolbar.png - the viewport toolbar with the Select, Move, Rotate and Scale tools and the snap controls -->

The snap steps sit inline: click the icon to toggle that snap, then drag or type the number to set its step. Fractions are fine, so a quarter-unit grid is `0.25`. Object snap, floor snap, edge snap and scale-from-bottom are under **Snap** in the options menu.

## The tools

The tools lead the toolbar on the left: **Select**, **Move**, **Rotate** and **Scale**, then the terrain modes when the scene has a terrain, then whatever the current mode opens. Each group appears only when it applies, divided from the next by a rule, and **Undo** and **Redo** close the group. While something is selected a **Delete** button (the bin) appears beside them; it does what the `Delete` key does, and undoes the same way. In the 2D view the tilemap's paint tools follow Select, then the **Lasso**, **Measure** and **colour picker** tools. Ctrl+Z and Ctrl+Y, and the Edit menu, undo and redo from any workspace.

| Group | Shows when | Holds |
|---|---|---|
| Terrain, whole | Any terrain tool is in hand | Generate Terrain, Resize Terrain, Terrain Size and Resolution |
| Terrain, sculpt | Sculpt Terrain is active | All 17 sculpt brushes |
| Terrain, paint | Paint Terrain Layers is active | Paint, Erase, Smooth, Fill |
| Foliage | Paint Foliage is active | Paint and Erase, then one button per foliage type |

Plugins can add their own groups. In the 2D view only **Undo** and **Redo** show, plus any 2D tools a plugin adds.

While a terrain brush is in hand, a **brush settings bar** appears under the toolbar with that brush's size, strength and falloff, plus whatever the brush adds of its own.

## The gizmo

Select an object and a set of coloured handles appears. Drag one to transform the object. The handles draw on top of the scene and stay a comfortable size however far away the camera is.

<!-- screenshot: gizmo_move.png - the move gizmo on a selected object -->
<!-- screenshot: gizmo_rotate.png - the rotate gizmo -->
<!-- screenshot: gizmo_scale.png - the scale gizmo -->

`Q` `W` `E` `R` switch between Select, Move, Rotate and Scale.

**World or Local** decides which axes the gizmo uses. World keeps the handles aligned to the scene. Local aligns them to the object's own rotation, which is what you want when nudging something along its own forward.

### From the keyboard

Press a key, move the mouse, click to confirm.

| Key | Action |
|---|---|
| `G` | Grab and move |
| `R` | Rotate |
| `S` | Scale |
| `X` / `Y` / `Z` | Lock to one axis, press again to clear |
| `Shift` and an axis key | Lock to the plane facing that axis |
| Numbers | Type an exact amount |
| `Enter` or left-click | Confirm |
| `Esc` or right-click | Cancel |

## The shading menu

The shading menu sits on the right of the toolbar, beside **Maximize**. Its icon shows the current mode; click it to pick another. The four modes are a ladder, each adding one thing to the one below.

<!-- screenshot: viewport_shading.png - the shading menu open with Material active -->

| Mode | Adds | What you see |
|---|---|---|
| Wireframe | Topology | Edges only, on a flat dark background |
| Solid | Form | Neutral clay under matcap shading, no materials or scene lighting in the way |
| Material | Materials and lighting | Real materials and textures, lit, with shadows, against a flat background |
| Rendered | The world | Sky, atmosphere and clouds around them. The final look. |

These are presets over the same switches the Display menu holds, so change one by hand and no mode is lit, and the menu's icon turns to sliders. Pick one to get back.

**Only Rendered shows the world environment.** That is the point of having both it and Material: Material is where you judge materials and lighting without a sky colouring everything you are trying to read. Nothing in the scene is edited either way.

## Display

<!-- screenshot: viewport_display_menu.png - the Display dropdown showing Visualization, mesh, textures, lighting, shadows and overlays -->

**Display**, in the options menu, holds mesh, textures, lighting, shadows, the grid and the overlays.

With **Shadows** on, only lights whose own **Shadows** is on cast shadows, and of those only the ones nearest the viewport camera: the brightest directional light, the 4 nearest point lights and the 8 nearest spot lights. The rest still light the scene, without shadows, and the choice follows the camera as it moves. The limit never changes a light's own setting, so what you set in the Inspector is what is saved. Each shadow-casting light draws the whole scene again every frame, so a street with dozens of lamps would otherwise run at a few frames a second. With Solari on, shadows come from ray tracing and none of these limits apply.

Turning **Textures** off does not unlight the scene. Surfaces keep their real lighting and shadows and swap their maps for the blockout grid, so the scene reads as untextured geometry rather than geometry in the dark.

| Key | Toggle |
|---|---|
| `Alt+Z` | Wireframe |
| `Alt+Shift+Z` | Lighting |
| `Ctrl+G` | Grid |

### Realtime

By default the viewport renders only when something in the scene changes. It keeps rendering for a moment afterwards so anti-aliasing and ray tracing can settle, then holds its last image until the next change.

This matters most in a heavy scene. The editor UI and the viewport share one renderer, so a scene that renders at 6 FPS used to hold every panel, hover and keystroke to 6 FPS too. With the viewport idle, the rest of the editor runs at full speed. Moving something, or the camera, still runs at the scene's own frame rate.

What wakes it:

- Moving, adding, removing or editing anything in the scene, including the World Environment
- Moving the camera
- Clicking, scrolling or pressing a key over the viewport
- Meshes, materials and textures changing or finishing loading
- Changing the selection or a viewport setting
- Resizing or docking a viewport

Moving the mouse alone does not wake the scene. Gizmos, labels, brush cursors and the on-top selection box are drawn into a separate overlay on top of the scene image. The overlay redraws by itself when only it changes, for example when a gizmo handle lights up under the cursor or a terrain brush ring follows it. That costs a few lines rather than a full render of the scene. The overlay is not touched by the scene's anti-aliasing, upscaling, exposure or tonemapping, so its lines stay sharp and keep their exact colours. The brush rings draw on top of the terrain rather than being hidden behind it.

Some things move without the scene changing, and they hold still while the viewport is idle: wind sway, water, animated clouds, and GPU particles. Switch on **Render > Realtime** in the Display menu to render every frame, as the viewport did before. It is saved with the project. Realtime renders the scene every frame, but the overlay still redraws only when something changes, such as the camera moving, a selection, or an edit.

While the viewport idles, lights' shadow maps are not re-rendered either, since nothing would read them; they are back in the same frame the viewport wakes.

If something in the scene changes every frame, the viewport never gets to idle. After ten seconds of that the Console says so, naming the components and entities that keep changing (up to five).

While you drag a divider or window edge beside a viewport, it keeps rendering at its old size and stretches to fit, then renders at the new size when you let go. With no viewport on screen at all (a workspace without one, with no game running), the scene is not rendered until one comes back.

### Visualization modes

The **Visualization** row replaces every material in the viewport with one that answers a single question: Normals, Roughness, Metallic, Depth, UV Checker or Matcap. **None** puts the real materials back.

Views that belong to one rendering feature sit in a submenu of their own under the same heading:

- **Virtual Geometry ▸** Clusters, Triangles, LOD Level, Instances and Residency. See [Virtual Geometry](/docs/r1-alpha8/rendering/virtual-geometry).
- **SSIL ▸** Light, Occlusion and History, which show what screen-space indirect lighting gathers. They draw only where SSIL is on. See [SSIL](/docs/r1-alpha8/rendering/ssil).

Like the others, these are editor viewport views only: a game camera, the Play window and thumbnails never show them. While one is up the viewport runs without TAA or DLSS, whose jitter would shake the flat debug colours; they come back when you return to **None**.

These are a view, not an edit. Nothing is written to your materials and nothing ships.

**Matcap** is the one to reach for when you are judging a form. Its lights are fixed to the camera rather than the world, so orbiting tells you about the shape rather than about the lighting. It also shades creases by curvature rather than by direction, so fine detail that is invisible under lit shading shows up.

### The floor grid

The **Grid** row has an on/off switch and a **-** / **+** pair. Each press of **+** divides the grid into smaller squares, in powers of two, so finer lines always fall on the coarser ones. The number between them is the divisor. New projects start at `2`.

### Statistics

Switch on **Overlays > Statistics** for a small block of numbers in the bottom-left corner.

<!-- screenshot: viewport_stats.png - the statistics overlay in the corner of the viewport -->

| Row | Counts |
|---|---|
| Objects | Mesh instances the renderer is drawing. An imported model is usually several. |
| Verts | Total vertices |
| Tris | Total triangles. The number to watch when a scene feels heavy. |
| Height | Terrain only. The lowest and highest point of the actual ground, in metres. |
| Range | Terrain only. The envelope those heights are stored inside. |

The counts refresh four times a second. Clicks pass straight through to the scene behind.

## Gizmos

**Gizmos**, in the options menu, controls what the editor draws on top of your scene, as opposed to Display, which controls what the renderer produces.

| Group | Switch | Hides |
|---|---|---|
| Selection | Bounding Box | The orange wireframe box around the selection |
| Scene | Lights | Light falloff wireframes: point spheres, spot cones, the sun's arrow, probe boxes |
| Scene | Cameras | The selected camera's frustum and forward arrow |
| Scene | Scene Icons | Light bulb, sun and camera glyphs |
| Scene | Labels | Entity names floating above each object. Off by default. |
| Rigging | Skeleton | The bone meshes over a selected rigged model |
| Physics | Colliders | Collision wireframes, with a **Selected Only** or **Always** choice below |

Everything is on by default except Labels, and each switch is saved with the project.

Collider wireframes are cross-hatched so each face reads as a surface rather than a jumble of lines. Colour carries the body type: green static, violet kinematic, orange dynamic, blue sensor.

### Physics debugging

Below Colliders, five more switches draw what the simulation is doing rather than what was authored. They are off by default and last for the session, not the project, and they read the same whichever physics engine runs the world. They are most useful during [Simulate](./panels-windows.md), or while a game runs its physics in the editor.

| Switch | Draws |
|---|---|
| Contacts | Each point where bodies touch (yellow), with an arrow along the normal toward the body being pushed. A sensor overlap is a blue marker on the body inside it |
| Velocities | A cyan arrow to where each moving body will be a quarter of a second from now, and a magenta line along the axis it spins about (an arc in 2D) |
| Simulated Shapes | Every collider exactly as the physics engine received it, in white: mesh colliders triangle by triangle, terrain as its heightfield grid, object scale applied. Where it disagrees with the authored wireframe, the collider does not match its object |
| Sleeping Bodies | Bodies the engine has put to sleep, in grey. One asleep in mid-air, or one that never sleeps, is the thing to look at |
| Queries | Every ray and shape sweep made this frame, by anything (character controllers, particles, scripts): grey where it hit nothing, red to the point it hit, with that surface's normal |

The 2D view has the same switches under its **Overlays** menu, sized in pixels. A very large collision mesh draws only its first 40,000 triangles, so the view stays responsive.

For numbers rather than pictures, add the **Physics Stats** panel (the **+** on any tab bar, under Debug). For each world it shows which engine runs it, bodies by type, how many are asleep, colliders, joints, touching pairs, and the time the engine spent stepping (smoothed over about a second, with its share of a 60 fps frame), plus any lines the engine adds of its own (Renzora Physics splits its step into collision, solver and the rest). It updates four times a second, only while it is on screen.

**Skeleton** is the one to turn off on heavy rigs. Bone gizmos are real meshes rebuilt every frame, so a densely boned character costs more than the line-based gizmos.

The same switches are in **Settings > Viewport > Gizmos**.

## Selecting

Click an object to select it. `Ctrl+Click` adds or removes, `Shift+Click` extends a range, and dragging from empty space rubber-bands a selection. `Esc` clears it.

A click selects the part you clicked: on a car, the wheel or the door, not the whole car. To have a model or group select as one object instead, right-click it in the Hierarchy and choose **Select as One Object**. A click anywhere on it then selects the whole thing. **Select Parts Separately** turns that off again. The choice is saved with the scene. If groups are nested, the outermost one is selected. A terrain always selects as one object.

Locked entities (the lock icon in the Hierarchy) can't be clicked in the viewport, and neither can anything inside them. A click passes through them to whatever is behind, and rubber-band selection leaves them out.

Right-click without dragging to list everything under the cursor, nearest first. The list also shows the parents of the nearest part, so a whole wheel assembly is one click from its tyre. It includes parts hidden behind others, parts inside a group, and locked entities, each labelled with why a plain click would not reach it. Choosing a row selects exactly that entity.

Drag an object that is already selected to slide it along the ground. This is the same as dragging the gizmo's flat square handle, without having to find the handle. It works with the Move tool, which a selection switches to.

`H` hides the selection and `Shift+H` isolates it, hiding everything else.

## Placing the selection on surfaces

| Key | What it does |
|---|---|
| `V` | Move the selection to the surface under the cursor, centred on it and sitting on it by its bottom. Select something in the Hierarchy, even far out of view, point at where it should go and press `V`. |
| `Page Down` | Drop each selected entity straight down onto whatever is beneath it: the floor, a table, terrain. Something with nothing below it stays put. |

Both measure a model by all of its meshes, so a car lands on its wheels rather than its origin, and both find the actual surface under the cursor or below the entity, not a flat floor at height zero. Paste (`Ctrl+V`) lands copies on the surface under the cursor the same way. Each is one undo step. `Page Down` looks straight down from the middle of each entity, so something wider than the ledge it sits on can drop past it.

## Adding shapes

The shapes dropdown at the left end of the toolbar lists every built-in shape (83 of them), plus any a plugin registers. Picking one drops it at the origin. The menu stays open so you can add several, and each add is one undo step.

It is the same list as the Shape Library panel and the Hierarchy's **Add Entity** menu.

The **Shape Library** panel shows each shape as a lit 3D render, grouped into Primitives, Blocks, Architecture, Stairs and ramps, Pipes, and Props. The sidebar lists the groups with their counts (following the search) and narrows the grid to one; click a section header to fold it, and drag the slider in the toolbar to make the tiles bigger or smaller. Click a tile to add the shape at the origin, or drag it into the viewport to place it. Tick **Bendable** in the toolbar and shapes are added with a chain of bones along their length, ready to bend in the Animation workspace (see [Rigging](/docs/r1-alpha8/editor/rigging#things-that-bend-chain)).

| Group | Shapes |
|---|---|
| Primitives | Cube, Sphere, Cylinder, Plane, Cone, Torus, Capsule, Hemisphere, Prism, Pyramid, Ring, Tetrahedron, Octahedron, Dodecahedron, Icosahedron, Rounded Cube, Disc, Star, Ellipsoid, Hexagonal Prism, Domed Cylinder |
| Blocks | Wedge, Half Cylinder, Quarter Pipe, Corner, L-Shape, T-Shape, Cross, Pillar, Beveled Block, Step Block, Inner Corner Wedge, Outer Corner Wedge, Slope 2:1, Rounded Edge Block, Gear, Frame |
| Architecture | Wall, Curved Wall, Doorway, Window Wall, Arch, Column, Gable Roof, Hip Roof, Dome, Archway, Battlement Wall, Railing, Fence, Window Frame, Door Frame, Wall Corner, Floor Tile, Balcony |
| Stairs and ramps | Stairs, Spiral Stairs, Ramp, L-Stairs, U-Stairs, Curved Ramp, Ladder, Slab Stairs |
| Pipes | Pipe, Funnel, Gutter, Pipe Elbow, Pipe Tee, Pipe Cross, Pipe Flange, Channel Bend, Spring, Torus Knot |
| Props | Crate, Barrel, Platform, Bridge, Bench, Table, Pedestal, Rock, Sign Post, Lamp Post |

Shapes come in at real-world sizes (a 2.2 m door frame, a 1 m railing) and are centred on their bounds. The pipe fittings share the Pipe's 0.5 m bore so they join it flush, and the Tee and Cross pivot on their hub so their openings line up with a Pipe at the same height. The Rock is the same rock every time, so a saved scene reopens unchanged.

New shapes arrive with a generated grid material on them, so you can see their form and scale before you have made any materials. Replace it by dropping a material on the object.

## Dropping models in

Drag a model from the **Assets** panel into the viewport and it spawns where you dropped it, sitting on whatever surface is under the cursor.

You don't have to wait for a large model to load before letting go. While it loads, a translucent box follows the cursor; drop it and the box stays on that spot, a **Loading** card in the middle of the viewport names the model, and the model replaces the box the moment it is ready. You can keep working, or drop more models, in the meantime. If a model fails to load, the box and the card go away and the Console says why.

## Multiple viewports

You can open up to four viewports at once, each with its own camera and its own view angle. Add them from the **Add Panel** picker.

<!-- screenshot: viewport_multi.png - four viewports open at once showing different angles -->

Gizmo settings are global, so switching one switches all of them. Each viewport keeps its own camera, shading mode and view angle.

**Camera Preview** is a separate panel that shows what a selected camera sees, so you can frame a shot without flying there.

<!-- screenshot: camera_preview.png - the Camera Preview panel showing a selected camera's view -->

## If the viewport feels slow

Most of the cost of a frame is fullscreen image effects, and that cost grows with your display's resolution. On older laptops, integrated graphics or high-DPI screens the editor can feel sluggish even on an empty scene.

If the whole editor drags, check **Display > Render > Realtime** is off, so the viewport only renders when something changes (see [Realtime](#realtime)).

Open **Settings > Project > Rendering > Graphics Quality** and drop it a notch. This is the game's own setting, so the game you export runs on the same tier as the viewport you see.

| Tier | What it does |
|---|---|
| High | Everything on |
| Medium | Turns off SSAO and drops the sky to its cheaper lookup path. Bloom, anti-aliasing, auto-exposure and clouds are kept |
| Low | Turns those off too: bloom, TAA, auto-exposure and clouds all go |

Shadow maps and the sky's reflection probe also shrink a step at each tier, which is the rest of where the frame time goes.

Medium is the default. The choice is per user, not per project: it is saved to `~/.renzora/settings.toml` and applies to every project you open on this machine.

It is a different setting from the one under **Settings > Project > Rendering**, which is the tier the *exported game* runs at. A project set to High there still draws its editor viewport at whatever this one says.

### When a tier has switched an effect off

A gated effect keeps its component, its enable toggle and its settings, and simply stops appearing. To make that legible rather than mysterious, the Inspector puts an amber warning triangle in the header of any component the current tier has switched off or reduced. Hover it and the tooltip names the tier, says what it did, and points at the setting.

<!-- screenshot: inspector_quality_gate.png - a Clouds component header showing the amber gate warning and its tooltip -->

The components that can carry it are Clouds, Bloom, Auto Exposure, SSAO and Atmosphere. So if clouds are not drawing and the Clouds header has the triangle, nothing is broken: raise the tier. Anti-aliasing is the exception: Low stops only its TAA method, so the warning sits on **TAA** in the Camera section's Anti-Aliasing dropdown instead (see [Anti-aliasing](/docs/r1-alpha8/rendering/camera#anti-aliasing)).

## Related pages

- [Playing and Simulating](/docs/r1-alpha8/editor/play-mode)
- [The 2D View](/docs/r1-alpha8/editor/2d-view)
- [Terrain](/docs/r1-alpha8/editor/terrain)
