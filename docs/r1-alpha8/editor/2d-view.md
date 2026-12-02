# The 2D View

Pick **2D** in the viewport header to edit a 2D scene. Selecting any 2D node switches to it automatically, and it only switches back when you select something clearly 3D.

Opening a scene picks the view for you: its camera decides (a Camera 2D opens in 2D, a Camera 3D in 3D), and a scene with no camera opens in 2D when it holds sprites or 2D nodes and no 3D meshes. You can still switch by hand afterwards.

<!-- screenshot: viewport_2d.png - the 2D view with rulers, the amber camera boundary, and a sprite selected with its handles -->

## Getting around

Middle-mouse or right-mouse drag pans, and the scroll wheel zooms toward the cursor. `Shift` and scroll pans vertically, `Ctrl` and scroll pans horizontally. The status bar shows the zoom percentage.

The **Zoom** menu (the magnifier in the toolbar) frames the selection, frames the game area, or zooms to 25% through 800%. The whole-number steps from 100% up draw every pixel of pixel art the same size, which in-between zooms from the wheel do not. `F` frames the selection too.

**Rulers** along the top and left edges show world coordinates and track your cursor. They are on by default, and the cursor's coordinates also show in the status bar.

The **amber rectangle** is your game's camera boundary: exactly what a Camera 2D at the origin shows at runtime, taken from your project's viewport resolution. World (0, 0) is its top-left corner.

## The grid

On by default. The grid pill in the toolbar (the grid icon with a number beside it) shows or hides it in one click, and its number sets the cell size, defaulting to 16 world units to match the tilemap convention.

The grid draws behind your sprites so it never obscures the art, and it coarsens as you zoom out so it stays readable. It is faint on purpose, and slightly brighter section lines mark every eighth cell. **Settings > Viewport > 2D Grid Color** changes its colour and strength.

Its cell size is deliberately separate from the translate-snap step, so tuning snap never restyles the grid.

### Grid shape

The **grid shape** dropdown beside the grid pill picks one of four shapes.

| Shape | Cells |
|---|---|
| **Square** | Squares the grid's cell size across |
| **Isometric** | Diamonds the cell size wide and half that tall, the 2:1 shape isometric pixel art is drawn for |
| **Hex, pointy top** | Regular hexagons the cell size wide, in rows, each row shifted half a hex |
| **Hex, flat top** | Regular hexagons the cell size wide, in columns, each column shifted half a hex |

Set the cell size to your tiles' width so the lines fall on their edges. A hex grid does not coarsen as you zoom out, since bigger hexagons would not line up with the ones under them; it fades out instead, and has no section lines.

The shape also changes what translate snap does (see below). For painting on these grids, see [Isometric tilemaps](/docs/r1-alpha8/editor/tilemap#isometric-tilemaps) and [Hex tilemaps](/docs/r1-alpha8/editor/tilemap#hex-tilemaps).

### Isometric grid

While the grid is isometric:

- The rulers are hidden, since an isometric map's axes run diagonally and screen-aligned world units do not say which tile is where. Guides cannot be pulled out without them.
- The rotate handle **turns** the selected object instead of spinning it. Isometric packs draw each facing as its own image, named with a letter for the view (`Chair_3_A_Tile.png` to `Chair_3_D_Tile.png`), and a click on the handle switches to the next facing in the same folder, round in order. The editor finds the facings by name alone: it takes the selected sprite's file name, swaps its standalone facing letter (`_A_`, `_B_`, or `_A` at the end) for the next letter, and uses that file if it exists beside the current one, skipping letters the pack did not draw. An object drawn from only one side is mirrored instead. Each turn is one undo step.

## Working with sprites

Drop an image from the **Assets** panel into the viewport to create a sprite at the cursor. With translate snap on, it lands on the snap grid. The new sprite is selected, and Ctrl+Z takes the drop back.

Selecting a sprite outlines its picture: the outline follows the outer edge of the image's visible pixels, dips and notches included, so a chair, a bed drawn at an angle or an isometric block is outlined by its own shape rather than a rectangle of mostly empty corners. Pixel art's stair-stepped diagonals are drawn as straight lines through the outermost pixel corners, so the line touches every step without crossing one. Holes inside a picture are not outlined, and separate pieces of one image each get their own outline. Images too large to trace (over a megapixel), ones drawn nine-sliced or tiled, and ones whose pixels are not loaded on the CPU keep a rectangle. The cursor tells you what a drag will do.

**Pixel art** (a sprite whose image is drawn with nearest-pixel filtering, the default for a project's 2D images) is framed by a box round what it draws, not out in its image's transparent margin, with a handle on each corner; its edge is not traced. While the grid is isometric the frame is a cube instead: the box in the room the object fills, fitted to its picture (the base's front corner under its lowest point, the sides at its left and right edges, the height whatever rises above the base), with the three edges behind the object drawn faintly. The scale handles sit on the cube's four outer corners, and the rotate icon floats straight above its highest corner. Dragging a corner scales the sprite evenly about the opposite corner and settles on whole multiples of its picture's size (1x, 2x, 3x, or a half or a quarter below 1x), so every source pixel stays the same size on screen. Smoothly filtered sprites keep eight handles round their whole image, which stretch freely. Either way the rotate button, a white icon on an orange disc, floats above the top edge and lights up when the cursor is over it.

A y-sorted sprite shows its sort line (cyan) while the left button is held, so dragging it past a neighbour, or dragging its Sort Offset in the Inspector, shows where the two swap draw order.

- Drag the body to move, the handles to resize. A click that does not travel a few pixels only selects, so with snap on a click never jumps an object to the grid. `Shift` on a corner keeps the aspect ratio.
- Drag the rotate handle to spin. `Shift` snaps to 15 degree steps.
- `Shift+Click` adds to the selection, `Ctrl+Click` toggles, and dragging from empty space rubber-bands. On a selected sprite's handles `Shift` still grabs the handle, so a Shift drag resizes or rotates rather than selecting.
- The **lasso** button in the toolbar switches to the lasso tool: drag anywhere, over sprites and tiles too, and draw round what you want. It selects everything whose centre is inside the outline, which is how you pick an irregular patch of a painted floor, where there is no empty space to start a box. A click without dragging still selects what is under it, the selection's handles still resize and rotate, and `Shift` and `Ctrl` add and toggle. A drag that starts on something already selected moves the selection, so you can lasso a patch of tiles and drag it straight away; a drag starting anywhere else draws a new lasso.

Duplicating, pasting or grouping leaves the measure tool, the eyedropper, tile painting and collider editing, so the copies or the new group can be dragged into place at once. Selecting something that is not part of a tilemap also drops the paint brush.

`Alt` and right-click lists everything under the cursor, topmost first, and picking a row selects it. It reaches what a click cannot: a prop's floor tile, a light inside a brazier, the lower of two stacked sprites.

A click picks the sprite drawn on top under the cursor, skipping its transparent pixels, and a material, shader or image dropped onto the view lands on the same sprite a click there would select.

Locked entities (the lock icon in the Hierarchy) and everything inside a locked parent can't be clicked, boxed, lassoed or dropped onto in the 2D view; the click or drop reaches whatever is behind them. Locking a tilemap layer is how you work on the objects standing on a floor without grabbing floor tiles.

Dragging any sprite in a multi-selection moves the whole group rigidly, and arrow-key nudges move all of them. A multi-selection shows one frame round all of it, with each member outlined faintly inside (on an isometric grid, just each member's faint cube); resize and rotate handles show for a single selection only.

With translate snap on, a drag puts the dragged sprite's bottom-left corner on the snap grid and moves the rest of the selection by the same amount. A sprite that started off the grid lands on it, and a tile already on its cell stays on its cell.

With the isometric grid on, there is no corner to line up. The dragged sprite's position snaps to the nearest diamond centre, diamond corner or edge midpoint, on diamonds the translate snap step wide, so a prop can stand in the middle of a tile or on its seam.

On a hex grid the dragged sprite snaps to the nearest hexagon centre or corner, on hexagons the translate snap step wide. An image dropped into the view lands the same way, and on an isometric or hex grid it gets a **Y Sort** at the bottom of its picture.

**Right-click** the view for a menu acting on the selection: **Rename** (one entity), **Duplicate**, **Group** and **Delete**, the same as in the Hierarchy. Right-clicking a sprite that is not selected selects it first. Group keeps the new group where its members were in the Hierarchy, so the [draw order](#draw-order) does not change. A right-drag still pans, and in Paint mode a right-click still puts the brush down.

**Pixel snap** (the dotted-grid button in the toolbar) lands a moved sprite's edges on whole pixels, so pixel art stays crisp. It snaps the corner rather than the centre, because a sprite with an odd width has its centre on a half pixel.

## Guides and smart snap

Drag from the top ruler into the view for a horizontal guide, or from the left ruler for a vertical one. Drag a guide to move it, holding `Shift` to snap it to the grid, and drag it back onto a ruler to remove it. **Overlays > Guides** shows or hides them and **Overlays > Clear Guides** removes them all. Guides are saved for the project.

A sprite being moved snaps to a guide when one of its edges or its centre comes within a few pixels of it. With **smart snap** (the magnet button) on, it also lines up with other objects' edges and centres, and a pink line shows what it lined up with. Painted tiles are not snap targets; the grid snap covers them. Move the cursor a little further to break away from a snap.

While the grid is isometric, smart snap lines objects up along the diamond's two axes instead of across the screen, so a rug's edge meets a sofa's edge the way the room's tiles run, and the pink line follows that axis. Objects are measured by their visible picture, not their image's empty margin. Guides, which are screen-aligned, do not snap then.

### Grabbing with G

Press `G` (the Modal Grab shortcut) with the cursor over the view and the selection follows the cursor with no button held, as in 3D. Click to place it, or press `Esc` or right-click to put it back. Grid snap, smart snap and the axis keys below all work while grabbing, and the placed move is one undo step. It works in the view's Scene mode; while the tilemap's Paint mode is on, the keys belong to the brush.

### Moving along one axis

While dragging, press `X` or `Y` to hold the move to that axis, as with the 3D grab; press the same key again to free it. On an isometric grid the axes are the diamond's, the directions a tile row and a tile column run, so a prop slides straight along a wall; elsewhere they are the screen's x and y. A red (X) or green (Y) line shows the axis. Holding `Shift` while dragging holds the move to whichever axis it is mostly along. With snap on, a held move steps along its axis by the grid (half a cell's edge on a diamond grid), and smart snap stands aside so the move stays on its line.

## Measuring

The **ruler** button in the toolbar turns on the measure tool. Drag in the view and a line reads out its length, its x and y spans, its angle and its length in grid cells. Hold `Shift` to snap both ends to grid-cell corners. The measurement stays up while you work, until the next drag replaces it, `Esc` clears it, or you turn the tool off. While it is on, left-drags measure instead of selecting.

## Camera follow

Add **Camera Follow 2D** to a Camera 2D and pick a **Target** from the list of named entities in the scene (painted tiles are left out). While the game runs, the camera keeps the target in view:

| Field | What it does |
|---|---|
| Follow Speed | How quickly the camera catches up, per second. Higher is snappier; 0 sticks to the target exactly. It feels the same at any frame rate. |
| Pixel Snap | Draws the camera at whole pixels, so pixel art never shimmers. The follow itself stays smooth. |
| Dead Zone | Half the width and height of a box around the view's centre that the target can move in before the camera moves. |
| Offset | Shifts the view relative to the target, such as more room above a platformer's hero. |
| Limits | Keeps the view inside a box, so it never shows past the edge of the level. A level smaller than the view sits centred in it. |

Limits start at the game area, and **Fit to Game Area** puts them back there. With the camera selected in the 2D view, the limits show as a blue rectangle: drag any edge to move it, holding `Shift` to land it on the grid. Each drag is one undo step.

The camera only moves while the game runs, so editing never changes where the camera is saved. On the first frame it starts on the target rather than sweeping in.

## Parallax layers

Add **Parallax 2D** to a background sprite to make it scroll at its own rate behind the camera, which reads as depth.

| Field | What it does |
|---|---|
| Scroll Scale | How much of the camera's movement the layer follows, per axis. `1` moves with the world, `0` stays fixed on screen (a sky), `0.5` drifts at half speed. Above `1` is a foreground layer passing faster than the world. The default is `0.5`. |
| Auto Scroll | A steady drift of its own, in world units per second, for clouds or a star field. |
| Repeat X / Repeat Y | Tile the sprite endlessly along that axis, so the background never runs out however far the camera goes. |
| Step X / Step Y | The distance between repeated copies. `0` uses the sprite's own size, right for a seamless image; a bigger step leaves gaps, for scattered hills or clouds. |

A layer is where you placed it when the camera's view starts at the world origin, which is where a Camera 2D starts, so a level laid out inside the game area shows its first screen as it will look in the game. In the editor nothing moves, but repeated copies are drawn so you can judge a tiled backdrop by eye. The copies are hidden from the Hierarchy and never saved.

Stack several layers with different scales, the furthest with the smallest, and order them with Z or [Y-sorting](#y-sorting) as usual. Parallax works with any Camera 2D, following or not.

## Picking a colour

The **drop** button in the toolbar is a colour picker. Turn it on and click anywhere in the view: the colour on screen there, lighting included, goes to everything selected that has a **Tint** or **Color** field, such as a sprite's tint or a 2D light's colour. A tint keeps its own alpha. It is one undo step, the picked colour is written to the Console as a hex code, and the tool turns itself off after the click. `Esc` puts it away without picking. Matching a light to the torch it sits in is the classic use.

## Text

**Add Entity > Text 2D** places world-space text: a sign, a label over a chest, a damage number. Its Text Font card sets the font, size and colour; the size is in world units, so 16 is one tile tall.

Position and size are saved with the scene.

## Sprite components

**Width** and **Height** on the Sprite Image component set the drawn size exactly, in world units. **Fit to Frame** sets them to the size of one sheet cell (or of the whole image when there is no grid), which is the pixel-exact size for pixel art.

**Flip X** and **Flip Y** on the Sprite Image component mirror the sprite. This is a render-side flip, so unlike a negative scale it leaves child entities, colliders and gizmos untouched.

**Tint** multiplies the image, alpha included, so it fades a sprite out or colours it. **Draw Mode** says how the image fills the sprite's Width and Height:

| Draw Mode | What it does | Its setting |
|---|---|---|
| Stretch | The image is scaled to fit. | |
| 9-Slice | The corners keep their size while the edges and centre stretch, for panels, frames and platforms that resize cleanly. | **Slice Border**: the inset from each edge, in image pixels. |
| Tile | The image repeats to fill, for floors, walls and backgrounds. | **Tile Scale**: 1 repeats at the image's own size, 2 at double. |

Flip, tint and draw mode are saved with the scene.

**Sprite Sheet** crops the texture into a grid. **H Frames** and **V Frames**, in the Sprite Image card's **Sheet** group, slice the image into columns and rows, and **Frame** picks which cell shows, row-major. The Frame field is animatable, so you can key it to play a flipbook. See [Sprite Animation](/docs/r1-alpha8/editor/sprite-animation).

## Sprite materials

A sprite can wear a material graph: make one with **Add ▸ Sprite Material** in the Assets panel, then drag the file onto the sprite in the Hierarchy. An empty one draws the sprite unchanged, so the graph only has to describe the change, such as a scrolling distortion, a dissolve, a flash or a palette swap. The sprite's tint, flip and sheet frame still apply. See [Sprite materials](/docs/r1-alpha8/api/material#sprite-materials).

## Draw order

What draws in front of what follows the **Hierarchy**, as layers do in an image editor:

- **Higher in the Hierarchy draws in front.** Drag an entity up to bring it forward.
- **An entity's children draw together, over it.** An empty entity is a group: put the sky and the far hills in a "Background" group, the props and the player in an "Objects" group, and the whole group sits at its place in the list.
- **A tilemap is a group too.** Its paint layers are its children, and the Tilemap panel's layer list shows them in the same order. You can drag a sprite in between two of a tilemap's layers, for a roof that draws over the player while the floor stays under them.
- **New entities arrive at the top**, so what you just added is in front.

`Transform` Z does nothing to 2D draw order. Clicking in the view picks the frontmost thing under the cursor by the same order.

The order of every group's children is saved with the scene, so a scene reopens stacked exactly as it was left. Scenes saved before the order was written reopen with each group's children in the order the load meets them; drag them back once and save.

Scenes saved before this keep their look as long as their Hierarchy order agrees with the Z they had; a tilemap's paint layers are put in their old order automatically the first time the scene opens.

## Y-sorting

For top-down scenes where a character should walk behind a tree when above it and in front when below it, switch on **Y Sort** on the Sprite Image component.

Among siblings, entities with Y Sort are ordered by height on screen instead of by their place in the Hierarchy: lower on screen draws in front, recomputed every frame. Together they take the place of the topmost of them, so a character stays above the floor and the background whichever way they walk. Siblings means the children of one group, or the entities at the top level of the scene. Put the player and the trees in the same group (the tilemap layer the trees are stamped on, one group holding both, or both at the top level) for them to sort against each other.

**Y Sort** is a group in the Sprite Image card: its switch is in the group's row, and this setting is inside it once it is on.

| Field | What it does |
|---|---|
| Sort Offset | Moves the sort point away from the sprite's centre. A tall tree wants it at the trunk base, roughly minus half the sprite height. |

Give your character the same offset treatment, sorting at the feet, and the crossover lands exactly where their footprints pass each other.

While a y-sorted entity is selected, a cyan line with a diamond marks its sort height. Two entities swap order exactly when their cyan lines cross, so you can tune Sort Offset against it live.

Objects stamped from the [tilemap palette](/docs/r1-alpha8/editor/tilemap) come with Y Sort already on.

## Colliders

Select an entity with a **Collision Shape** and press the **Edit** toggle on its Inspector card. A green frame with eight handles appears over the collider, distinct from the orange sprite frame.

Drag a handle to resize it, or drag inside the shape to move its offset, which is how you trim a tree's collider down to its trunk. While the toggle is on, viewport clicks edit the collider instead of selecting sprites. Each drag is one undo step.

For an outline a box cannot follow, a slope, an L-shaped ledge or a rock, pick **Polygon** as the shape. It starts as the box it was, with a handle on each point:

| Action | What it does |
|---|---|
| Drag a point | Move it |
| Click an edge | Add a point there, and drag it |
| `Alt` and click a point | Remove it (down to three) |
| Drag inside | Move the whole outline |

The polygon is solid inside, concave outlines included.

Turn on **One-Way (2D)** on the card for a platform you can jump up through and land on, such as a moving ledge. It blocks only what comes down onto it from above, where above is the entity's own up. For one-way tiles, see [Tile collision](/docs/r1-alpha8/editor/tilemap#tile-collision).

## 2D lights

2D lights always draw a small sun glyph in their own colour with a faint range ring, so an unselected light is findable without the Hierarchy. They respect the **Scene Icons** display toggle.

2D lights come from the 2D Lighting plugin on the Marketplace. See [2D Lighting](/docs/r1-alpha8/rendering/2d-lighting).

## Playing a 2D scene

Press Play and the game renders through the 2D pipeline, framed to the game camera. What sits inside the camera boundary in the editor is exactly what shows on screen.

While the 2D view is active the editor parks the 3D pipeline, so 2D editing does not pay for bloom, anti-aliasing or global illumination. The reverse is also true.
