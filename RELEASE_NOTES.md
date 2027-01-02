# Renzora Engine `r1-alpha9`

## 2027-01-02 11:50
- fix(editor): the crash report and export build log Copy buttons keep their text on the clipboard on Linux

## 2027-01-01 22:16
- fix(editor): text copied or cut in the script editor stays on the clipboard on Linux
- fix(editor): each script keeps its own undo history when the code editor panel is hidden and shown again

## 2027-01-01 10:40
- perf(engine): less processor time is lost between systems and while sending each frame to the graphics card
- perf(engine): a changed mesh asset no longer makes the engine search every mesh in the scene
- perf(scripting): reading another script's variables no longer copies them
- fix(profiler): recording a profile no longer crashes an optimised game

## 2026-12-31 17:03
- fix(solari): characters and swaying foliage no longer show black patches when ray traced

## 2026-12-31 16:27
- feat(solari): Trace Swaying Meshes and Trace Characters choose whether moving things are ray traced
- fix(solari): a mesh whose material was swapped is no longer left in the ray-traced scene

## 2026-12-31 15:57
- perf(lighting): the sun's shadow maps leave out objects whose shadow cannot be seen

## 2026-12-31 14:31
- fix(rendering): motion blur covers the whole picture with DLSS on, not just a rectangle of it
- feat(api): a game can show the virtual geometry and SSIL debug views on its own camera with `DebugView`
- feat(api): scripts can change `renzora::VirtualGeometrySettings`

## 2026-12-31 13:48
- perf(virtual-geometry): parts of the scene hidden behind something nearer are no longer drawn
- feat(api): `renzora::DrawnMeshes` says how many meshes the camera really drew
- fix(ssil): the picture no longer turns black with DLSS on and ray tracing off
- perf(particles): particle meshes no longer rebuild their graphics memory every frame

## 2026-12-31 05:57
- feat(profiler): each Rust script has its own row, so a slow one can be found

## 2026-12-31 05:37
- perf(virtual-geometry): preparing converted models for drawing runs beside other work, so each frame waits less for it

## 2026-12-31 04:12
- perf(virtual-geometry): materials that are only on objects outside the camera's view no longer cost processor time

## 2026-12-31 03:18
- perf(virtual-geometry): something moving no longer makes every model in view be prepared again
- perf(engine): loaded models are no longer searched every frame for meshes without a material
- perf(ui): spawning or removing a named entity no longer rebuilds the whole list of names
- fix(engine): a model placed inside another model always gets its own materials

## 2026-12-31 02:45
- perf(solari): slightly dirty ray-traced windows no longer sometimes cost several times as much to draw

## 2026-12-31 01:46
- fix(solari): glass whose material computes its transparency is ray traced as see-through instead of solid
- fix(solari): windows no longer vanish while the ray-traced glass shader compiles
- fix(solari): reflections in glass no longer show white specks, bright blotches or a white ball at each lamp
- fix(particles): with ray tracing on, buildings shade simulated smoke as they do with it off
- fix(particles): simulated smoke in shade is no longer black, and a low sun lights it dimmer and redder
- perf(particles): many simulated explosions at once cost much less to simulate and draw

## 2026-12-31 00:30
- fix(solari): in a running game, models with node-graph materials cast ray-traced shadows and show in reflections again
- fix(solari): in a running game, point and spot lights light the ray-traced scene again

## 2026-12-30 23:28
- feat(export): every project file ships by default, and an Only detected button in the Files tab picks just the ones the game uses
- fix(export): Rust script source is no longer listed in the Files tab, so Select all cannot ship it

## 2026-12-30 23:15
- fix(export): files whose path a script fills in as it runs are included in the export
- fix(export): videos, `.wesl` shaders, `.ktx2` and `.dds` images and `.skel` skeletons named by a scene or script are included in the export
- fix(export): a folder that ships only some of its files shows a dash in the Files tab instead of looking unselected

## 2026-12-30 22:44
- fix(virtual-geometry): an `.rvg` model drawn with virtual geometry off reaches full detail and no longer flickers black under ray tracing

## 2026-12-30 17:42
- perf(particles): simulated fire and smoke are drawn only over the part of the screen they cover
- perf(virtual-geometry): each material is shaded only on the parts of the screen it is on

## 2026-12-30 15:40
- feat(rendering): a Maximum Resolution setting keeps a game's frame rate the same however large its window is
- feat(rendering): a game drawn smaller than its window is stretched with an edge-aware upscaler and looks sharper
- fix(runtime): the picture no longer freezes when the render scale or window size changes in a game

## 2026-12-30 14:33
- perf(particles): simulated fire and smoke cost less at low frame rates, and next to nothing out of view

## 2026-12-30 13:21
- perf(solari): particle reflections cost several times less in scenes with many effects

## 2026-12-30 06:17
- feat(solari): sprites, ribbons, mesh particles and liquids show in mirrors and polished surfaces

## 2026-12-30 05:18
- feat(solari): a Particle Reflections switch turns fire and smoke in reflections on or off

## 2026-12-30 05:00
- feat(particles): simulated smoke and fire show in mirrors and polished surfaces under Solari

## 2026-12-30 04:14
- feat(particles): a Particle Pusher component shoves particles, smoke and flames aside as it moves
- feat(particles): a Wind Dust effect whose dust and leaves follow the scene's wind
- feat(scripting): scripts can spawn effects, swap them, drive them by name and change a simulated fire's settings
- fix(particles): simulated smoke is dark where a building shades it from the sun

## 2026-12-30 03:26
- feat(particles): an emitter can feed simulated smoke and fire, with Gas Fire and Gas Smoke effects to start from

## 2026-12-30 02:41
- fix(particles): a pool of liquid settles and lies still instead of bobbing

## 2026-12-30 02:23
- fix(particles): the Water effect sloshes and stays level when its tank is turned or moved

## 2026-12-30 01:39
- feat(particles): a fluid with a Collide Scene node runs over your level, with a Pouring Water effect to start from
- fix(particles): a liquid's outline is smooth instead of bumpy and dark-rimmed

## 2026-12-30 00:52
- feat(particles): a fluid is drawn as a smooth see-through liquid that bends and reflects light, instead of as dots

## 2026-12-29 23:24
- feat(particles): an emitter's particles can behave as a liquid, on the GPU, with a Water effect to start from

## 2026-12-29 20:47
- fix(clouds): thin cloud edges no longer flicker from frame to frame

## 2026-12-29 20:41
- fix(clouds): a higher Raymarch Steps steadies cloud edges that jumped from frame to frame

## 2026-12-29 19:47
- fix(lighting): turning Baked Shadows off no longer stops shadows updating

## 2026-12-29 19:14
- feat(clouds): Cloud Type sets how tall clouds build, from low flat sheets to the full depth of the deck
- feat(clouds): a layer of thin high cloud above the deck, as streaks, veils or small round cells
- feat(clouds): clouds stay in the sky at night lit by the moon
- feat(clouds): Wind Shear leans tall clouds downwind

## 2026-12-29 19:05
- feat(lighting): Baked Shadows on the Sun keeps the shadows of still objects instead of drawing them every frame

## 2026-12-29 17:50
- fix(rendering): the picture no longer flashes for one frame, shrunk into a corner with DLSS or without its anti-aliasing and sun glare

## 2026-12-29 16:16
- fix(clouds): clouds stay in place as the camera turns while DLSS renders below native resolution

## 2026-12-29 12:58
- feat(solari): a running game can show the Ray Tracing panel's views and figures in its own debug overlay

## 2026-12-29 10:07
- fix(solari): walls and ground no longer turn black and stay black with ray-traced lighting on

## 2026-12-28 21:40
- fix(scene): a model with something parented to it loads, instead of holding the loading screen at its last percentage forever
- fix(scene): what is parented to a model is saved with the scene, and comes back when its deletion is undone

## 2026-12-28 14:50
- fix(materials): node-graph materials keep their colour when Solari is switched on while they are on screen
- feat(solari): procedural materials bounce and reflect their own colour, roughness and glow

## 2026-12-28 03:37
- fix(scripting): a script's `Ready` runs once its whole scene and UI are there, also after a game switches scene
- fix(editor): switching between scene tabs no longer shows or saves one scene as another

## 2026-12-28 01:51
- fix(ui): game menus no longer flicker or miss button presses on a gamepad
- fix(ui): a gamepad no longer lands on buttons in a menu that has been closed
- fix(ui): holding a direction on a gamepad keeps moving through a menu while the game is paused

## 2026-12-28 00:53
- fix(android): games ask phones for their low-latency sound, so sounds play with less delay

## 2026-12-28 00:15
- feat(editor): a dialog shows each step of getting a game onto an Android phone

## 2026-12-27 23:47
- fix(android): games with imported textures no longer crash on phones
- fix(android): deferred scenes with Screen-Space Reflections no longer crash phones with Mali graphics

## 2026-12-27 22:59
- feat(editor): the Play menu runs the project on a connected Android phone, with its scripts and plugins

## 2026-12-27 22:37
- fix(android): the Android runtime builds again and runs 3D scenes on phones with Mali graphics
- fix(android): the game fills the whole screen, keeps it awake, and reopens cleanly after closing
- fix(clouds): clouds near the sun no longer turn the whole scene black on some GPUs

## 2026-12-27 21:31
- fix(editor): compiling many scripts no longer fills the status bar with their names

## 2026-12-27 21:30
- fix(plugin): the setup window no longer hangs on "Preparing..." when a marketplace plugin is out of date

## 2026-12-27 21:05
- feat(splash): the launcher and loading screen dress up for New Year, Valentine's Day, Easter, Halloween and Christmas
- feat(settings): Seasonal Theme turns the launcher's seasonal looks off, or shows one at any time of year

## 2026-12-27 20:26
- feat(marketplace): the Publish panel can upload files up to 2 GB

## 2026-12-27 19:46
- fix(fog): distance fog covers the scene with Solari on, not only the sky

## 2026-12-27 19:30
- fix(editor): a World Environment in a scene without a camera is no longer far too bright

## 2026-12-27 18:52
- fix(fog): distance fog covers the sky and clouds behind the land, thickest at the horizon
- fix(fog): distance fog is as bright as the daylight, instead of darkening the distance
- fix(fog): Density works in the Atmospheric fog mode
- feat(editor): the Fog section has Mode and Color, and shows only the settings its mode uses

## 2026-12-27 18:40
- fix(clouds): clouds no longer turn into large blocks when the camera is far from the world origin
- fix(editor): the move, rotate, scale and collider handles keep their colours in Wireframe

## 2026-12-27 18:20
- feat(terrain): Alpine Landscape keeps its texture and rock relief in the distance, and its colours vary across the land
- fix(terrain): distant chunks of a large terrain no longer stay sand-coloured after its material loads
- fix(terrain): the Terrain panel fits a narrow Inspector

## 2026-12-27 17:46
- feat(terrain): Alpine Landscape has new grass, gravel, rock and snow textures
- fix(terrain): ground textures no longer show as a repeating grid on Alpine Landscape
- fix(terrain): the relief of Alpine Landscape's rock lines up with its colour on cliffs
- feat(material): texture nodes have an Anti-tiling switch that hides a texture's repeat
- feat(material): a Triplanar Normal Map node

## 2026-12-27 16:35
- fix(render): a project opened from the launcher no longer looks far too bright

## 2026-12-27 16:24
- security(web): the web page template uses Vite 6.4.6, which fixes a critical hole in its development server

## 2026-12-27 15:40
- fix(ui): game UI buttons respond to the mouse again, on screen and on world canvases

## 2026-12-27 15:10
- fix(render): normal maps show on virtual geometry models again
- fix(ui): game UI no longer logs a camera render graph warning

## 2026-12-27 14:39
- fix(editor): dragging in the colour picker no longer flickers

## 2026-12-27 14:18
- feat(editor): the colour picker has a hex box, R/G/B fields, an eyedropper, a copy button, the previous colour and recent colours
