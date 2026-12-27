# Renzora Engine `r1-alpha9`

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
