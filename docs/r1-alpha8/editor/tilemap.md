# Tilemaps

Paint 2D tile maps from a tileset atlas image or from a folder of tile images, on a square, isometric or hexagonal grid. The **Tilemap** panel owns the whole workflow: importing tilesets, switching between the scene's tilemaps, and picking the brush you paint with.

<!-- screenshot: tilemap_panel.png - the Tilemap panel with a tileset atlas, the layer list and the tab strip -->

Every painted tile is a real sprite entity. Tiles show in the Hierarchy, and they select, move, save, load and animate exactly like hand-placed sprites.

## Importing a tileset

Drag a tileset image from the **Assets** panel onto the Tilemap panel. An overlay confirms the target, and releasing creates one tilemap per dropped image, named after the file.

Accepted formats: `png`, `jpg`, `jpeg`, `webp`, `ktx2`, `rmip`.

### A folder of tile images

Many packs, isometric ones especially, ship every tile as its own file instead of one atlas. Drag the **folder** onto the Tilemap panel instead. The tilemap's palette becomes every image in that folder and its subfolders, sorted by path, shown as a grid of thumbnails that fills the panel's width, so a wider panel shows more per row. Click one to make it the brush. The new tilemap's **Tile Size** is the width most of the folder's images share, and its **Layout** is the 2D view's grid shape at the time, so switch the view to isometric or hex before dropping a folder drawn for that grid.

Each image paints at its own size, so a pack can mix flat floor tiles with taller walls.

The list of images is saved with the tilemap, so a shipped game never has to read the folder. Click **Refresh** above the thumbnails after adding files to the folder. New images go on the end, and every tile already painted keeps its image.

A folder palette paints one image at a time. Brush, Line, Rectangle, Fill, Picker, Select and tile collision all work with it. Multi-tile objects, terrains and tile shapes need an atlas.

Tileset atlases are pinned to nearest filtering, even if another system loaded the same image with linear filtering first, so pixel art stays crisp and tile seams never bleed neighbouring cells.

Dropping a tileset that is already imported just switches the panel to it.

There is no Add Entity preset for tilemaps. The panel is the one import surface.

## Multiple tilemaps

A tab strip at the top lists every tilemap in the scene. Click a tab to make it active, and the palette below shows its atlas. Click the active tab again to deselect it, which also drops the brush.

Selecting a tilemap in the Hierarchy activates it too, but you do not need to keep it selected while painting.

Each tilemap is an ordinary entity. Rename it, move its Transform to offset the whole map, toggle its visibility, or delete it.

Per-tilemap settings live on the **Tilemap Layer** component: **Tile Size**, **Atlas Tile Px** and **Columns**. The defaults are 16 pixel atlas cells at 16 world units per tile.

## Isometric tilemaps

Set **Layout** on the Tilemap Layer component to **Isometric** and the tilemap paints diamonds instead of squares. Everything else works the same: the brush ghost, every tool, copy and paste, Randomise, and tile collision.

| Setting | What it does |
|---|---|
| **Tile Size** | The width of one diamond |
| **Tile Height** | The height of one diamond. `0` means half the width, the 2:1 shape almost every isometric pack is drawn for |
| **Tile Offset X / Y** | Nudges every tile's image, for packs whose images do not end exactly at the diamond's bottom point |

A tile's image stands with its bottom centre on its diamond's lowest point, so a tile taller than its diamond (a wall, or a floor tile drawn as a thick block) rises above it. Changing the layout, size or offset moves the tiles already painted.

**Dropped folders line up on their own.** When you drop a folder of images on the Tilemap panel while the 2D grid is isometric or hex, the tilemap reads where the pack's art stands from the images themselves:

- **Floors** (images that span the full cell width) are usually drawn as a slab whose bottom tip sits some way above the bottom of the image. The most common gap becomes the tilemap's **Tile Offset Y**, so the bottom of each slab sits on the grid and the top face rises above it by the slab's thickness.
- **Walls** (panels whose bottom edge runs along an isometric slope) are usually drawn centred in their image. Each one gets an offset that slides it along its slope until its face runs exactly along one cell edge, standing on the floors' top face. A panel rising to the right stands on its cell's front-right edge; one rising to the left stands on its cell's front-left edge.

So a back-left wall is painted in the row of cells just behind the floor's back-left edge, and a back-right wall in the column just behind its back-right edge, with no offsets to set by hand. The values land in the same **Tile Offset** and per-image offset fields described here, so you can still change them. A folder of a pack drawn some other way can be adjusted with them as below.

Tiles nearer the viewer draw in front of the ones behind them. Each isometric tile carries a **Y Sort** that sorts it by its diamond's centre, so a character with Y Sort walks behind a wall and in front of the floor in front of it.

Packs draw different kinds of tile at different places in their image: a floor centred, a wall lower down and to one side. One **Tile Offset** cannot suit both, so an image-folder palette also has an offset per image. A folder drop fills these in for walls (above); to change one by hand:

1. Click the image in the palette.
2. Set **Offset X / Y** in the row above the thumbnails. Every tile painted with that image moves, and so does the brush ghost.
3. Click the copy button beside the fields to give the same offset to the whole family: every image named the same up to its last `_`, so `Wall_L_32_Brick` sets every `Wall_L_32_*`.

The offset moves only the picture. The tile still sorts by its own cell, so it draws in the same turn as before. Offsets are saved with the tilemap and used by the exported game.

Paint the walls in the cells just behind the floor: a back-left wall in the row behind the floor's back-left edge, a back-right wall in the column behind its back-right edge. Each wall has a cell of its own, so where two runs meet both are painted and the corner closes, and each wall sorts behind the floor it stands on.

For a room like the TinyHouse sample scenes, use the pack's 128 px folder (`Floor_Wall_Tiles_128`): one `Wall_L_128` or `Wall_R_128` panel is a full-height wall with its skirting board, and one floor tile is a 4 by 4 patch of the small tiles. The 32 px folder's walls are low blocks meant for raised edges, not room walls.

**Tall walls.** A pack's wall block is usually one tier tall. To raise a wall, paint it on its own paint layer and set that layer's **Tiers** in the Inspector (the Tilemap Paint Layer component): `3` stacks two more copies of every tile on top of it, **Tier Step** world units apart (`20` for the TinyHouse 32 px walls). The extra tiers belong to their tile, so they draw in its depth turn: furniture in front of a tall back wall still draws over all of it. They are rebuilt from the setting rather than saved, and the exported game shows them too.

Solid isometric tiles get diamond-shaped colliders, and touching solid cells merge into one collider as on a square grid.

Switching the 2D view's grid to isometric (see [The 2D view](/docs/r1-alpha8/editor/2d-view)) makes the grid lines match. Set the grid size to the tilemap's tile size. An image dropped into the view while the grid is isometric gets a **Y Sort** at the bottom of its picture, so furniture placed side by side draws nearest-in-front: a nightstand behind a bed's headboard draws behind the bed. To fix a sprite placed before this, add **Y Sort** in the Inspector with **Offset** set to minus half the image's height.

## Hex tilemaps

Set **Layout** to **Hex Pointy** (hexagons with a point at the top, in rows) or **Hex Flat** (a flat top, in columns) to paint hexagons. **Tile Size** is the hexagon's width and **Tile Height** its height point to point (pointy) or flat to flat (flat); `0` means a regular hexagon. Pixel-art hexes are often not regular, so set the height to your tiles' drawn height.

As on an isometric map, a tile's image stands with its bottom centre on the bottom of its hexagon, plus the tile offset and any per-image offset, and each tile sorts by its hexagon's centre so nearer rows draw in front.

Painting, the line and rectangle tools, Fill (which spreads to all six neighbours), Select with copy and paste, and the brush ghost all work on hexagons. A rectangle on a hex map is a slanted block of hexagons, the shape the cells' rows and columns make. Each solid hex cell gets its own hexagonal collider; hexagons do not merge, and the half-cell and slope collision shapes are for square and diamond cells. Terrain autotiling is square and isometric only.

Switch the 2D view's grid to the matching hex shape and set its size to the tile width to see the cells while you paint (the view's grid draws regular hexagons).

## Paint layers

Under the tab strip is the layer list, with the top row drawing on top. Every tilemap starts with just **Base**. Click **Add Layer** to stack more.

The Hierarchy's **New Tile Layer** button (at the bottom of the panel, in the 2D view) does the same from the tree: with a tilemap selected the layer goes on top of its stack, with one of its layers selected it goes directly above that layer, and with nothing tilemap-related selected it starts a new, empty tilemap instead. The new layer becomes the paint target and opens straight into rename.

- **Click a row** to make it the paint target. Strokes only touch the selected layer, so decoration on an upper layer never eats the ground under it.
- **Or select it in the Hierarchy.** Selecting a paint layer there makes it the target, selecting the tilemap targets its Base, and selecting a painted tile targets the layer that tile is on.
- While painting, the status bar shows where strokes go, such as **Painting: Level / Base**.
- The **eye** toggles visibility, and the **lock** protects a layer from painting and erasing.
- The **carets** move a layer up or down the stack, past other layers and past **Base** (the tilemap's own tiles, which move as one block). Each move is one undo step.

Layers are ordinary child entities of the tilemap, listed under it in the Hierarchy in the same order as here, and that order is the [draw order](/docs/r1-alpha8/editor/2d-view#draw-order): dragging a layer in the Hierarchy reorders it here too. They share the tilemap's tileset and settings, and each keeps its own tiles. Y-sorted props sort among themselves within their own layer, so an overhead layer above them always draws over them.

## Picking a brush

The panel shows the active tilemap's atlas in a zoomable, pannable view.

| Action | How |
|---|---|
| Select a tile | Left-click |
| Select a block | Left-drag. Drag the corner handle to grow it. |
| Build a non-rectangular pick | `Ctrl+Click` toggles a cell, `Shift+Click` adds one |
| Zoom | Wheel, or the `-` and `+` buttons |
| Pan | Right-drag |
| Show tile boundaries | The **Grid** switch |

A non-rectangular pick is how you grab a tree's canopy branches beside its narrow trunk without dragging over the bushes between them. Each individually picked cell is tinted so you can see what is selected.

Selecting tiles arms the brush by switching the viewport's **Mode** dropdown to **Paint**. `Tab` toggles Select and Paint while the pointer is over the 2D viewport, and `Esc` drops back to Select.

## Painting

In Paint mode a semi-transparent ghost of the selected block follows the cursor, snapped to the grid, showing exactly what a click will stamp and where.

<!-- screenshot: tilemap_paint.png - the 2D viewport mid-paint with the brush ghost following the cursor -->

| Action | What it does |
|---|---|
| Left-drag | Paint. Interpolated, so a fast drag never skips cells. |
| `Shift` and drag | Fill a rectangle. The press anchors a corner and the ghost previews the fill. |
| `Alt` and left-drag | Erase |
| `Alt` at the press of a `Shift` drag | Rectangle-erase. The region ghosts red. |
| Right-click | Drop the brush and return to Select |
| `Esc` or `Tab` | The same |

Re-painting a cell replaces its tile rather than stacking a second one.

Erasing is deliberately not on right-drag, which stays free for the 2D camera pan. Only a right-click with no movement switches the mode.

There is also a dedicated **Erase** mode in the Mode dropdown, where every left-drag erases and `Shift` and drag rectangle-erases without needing `Alt`.

In Erase mode the cursor outlines in red exactly what a click removes: the outer edge of the picture of the tile under it on the active paint layer, which for a tall wall or a slab reaches well outside its cell. It goes by the picture, not the cell, so pointing anywhere on a wall panel, even one drawn high above its cell, erases that panel; where several overlap, the one in front. Only a tile with a visible pixel under the cursor counts, so over nothing drawn on the active layer nothing is outlined and a click erases nothing; switch the paint layer to erase a tile on another one. Rectangle and line erases still go by cells.

### Tools

The row of buttons under the panel's header picks what a left-drag does. The same tools are on the viewport toolbar whenever the 2D view has a tilemap, plus an **Erase** button that switches to Erase mode, so you can change tool without leaving the view. Picking one switches the viewport to Paint mode, and the toolbar's **Select** button switches it back to selecting. `Shift` still makes any drag a rectangle and `Alt` still erases, whatever the tool. While painting, `B` picks the Brush and `I` the Picker.

| Tool | What it does |
|---|---|
| Brush | Paint where you drag (the table above). |
| Line | Drag from one cell to another; release paints the straight line between them. The ghost shows the line as you drag. With `Alt`, it erases along the line. |
| Rectangle | Drag a box; release fills it, the same as `Shift` and drag. |
| Fill | Click a tile to replace every connected tile of the same kind with the brush. Click an empty cell inside the painted area to fill the connected empty cells, such as the floor inside a room's walls. Objects act as walls. An empty cell outside the painted area has no edge to stop at, so that fill is refused with a Console line. Fills are capped like rectangles. In Erase mode, or with `Alt` held, the click clears the connected tiles instead. |
| Picker | Click a painted tile, or an object, to make it the brush. The tool then goes back to Brush. |
| Select | Drag a box of cells on the layer you are painting, then copy, cut, paste or delete them (below). |
| Terrain | Paint the picked terrain; edges and corners pick themselves. See [Terrains](#terrains-autotile). |

### Copying and pasting part of a level

With **Select** (`M` while painting), drag a box over the cells you want. A tile is in the box when its cell is; an object counts by its top-left cell. Then:

| Key | What it does |
|---|---|
| `Ctrl+C` | Copy the tiles in the box |
| `Ctrl+X` | Copy them and clear the cells |
| `Delete` | Clear the cells |
| `Ctrl+V` | Pick up the copy: an outline follows the cursor, and each click stamps it there with its top-left on the cell you click, replacing what was under it |
| `Esc` | Put the copy down, then a second press clears the box |

A pasted tile is the copied one moved: its frame, flips, tint, Y Sort and collider come with it. Each cut, delete and stamp is one undo step. While the box or the copy is up, these keys act on tiles, not on selected entities.

The last three buttons turn and mirror the brush (on the viewport toolbar they show only while painting): **Rotate** turns it a quarter clockwise (also the `Z` key while painting), and **Flip X** and **Flip Y** mirror it. The ghost shows the result. They stay set until you change them, so a run of corners can be laid without re-flipping each one. Single tiles are turned and mirrored; a multi-tile object is mirrored as a whole but not turned, since its footprint and y-sort pivot would move. Each fill and each line is one undo step.

While Paint mode is on, the 2D selection tools stand down, so painting never accidentally moves a sprite. Painting is edit-mode only.

## Terrains (autotile)

A terrain is a set of tiles that draw one kind of ground, such as grass, water or a cliff, each marked with the neighbours it is drawn for. Paint with the terrain and every cell shows the right edge, corner or fill on its own, and its neighbours adjust as you go, so a blob of painted cells comes out with proper borders.

### Setting up a terrain

The **Terrains** row sits under the tool row.

1. Click **+ Terrain**. It is picked, and editing turns on.
2. Name it, and pick its mode:
   - **Corners and sides** matches all eight neighbours. It suits the common 47-tile layout and its smaller versions, such as a 3 by 3 block plus four inner corners.
   - **Sides only** matches the four sides. It suits a 16-tile layout.
3. Add its tiles. The quick way: turn editing off (the pencil), select the terrain's 3 by 3 block in the palette (outer corners, edges and fill), and click **Assign from block** (the four-squares button). Every tile in the block gets the neighbours its place in the block implies. Any rectangle of at least 2 by 2 works the same way.
4. For tiles outside the block, such as inner corners, edit them by hand with editing on (the pencil). Each palette tile reads as a 3 by 3 grid:
   - Click its **middle** to add the tile to the terrain or remove it.
   - Click an **edge or corner** to toggle whether the tile joins the neighbour on that side.

The terrain's tiles are drawn over the palette in blue: a dot on each tile in the terrain, and a mark on each side and corner it joins. While editing, palette clicks set the terrain rather than picking a brush.

### Painting

Click a terrain's chip to pick it. That also selects the **Terrain** tool (the mountains button, also on the viewport toolbar). Then:

| Action | What it does |
|---|---|
| Left-drag | Paint the terrain. Cells and their neighbours re-pick their tiles as you go. |
| `Alt` and left-drag, or Erase mode | Remove cells; the cells around them close up. |

A green outline shows the cell under the cursor, red while erasing. Each drag is one undo step.

When no tile matches a cell exactly, the closest one is used, and a wrong side counts for more than a wrong corner. So a terrain with only its 3 by 3 block still paints sensibly; inner corners show as plain fill until you add tiles for them.

When several tiles match equally, they are variants (two grass fills, say), and each cell picks one by its position, so repainting keeps the same variant in the same place.

A tile belongs to a terrain when it shows one of the terrain's tiles, so tiles you painted by hand join in too. Multi-tile objects are never part of a terrain and are left alone. Terrains are saved on the Tilemap Layer component and shared by all of its paint layers; strokes write to the paint layer you have selected.

## Multi-tile objects

Select more than one tile in the palette and painting stamps a **single composite entity**. A tree or a house is one sprite, not a loose pile of cells.

Because it is a single entity, a multi-tile object:

- selects, moves, rotates and scales as one;
- erases as one, so erasing anywhere on it removes the whole object;
- saves and ships as one.

A single-cell selection still paints ordinary per-cell tiles, so normal tilemapping is unchanged.

## Randomise

Filling an area with a single tree gives you an obviously tiled grid. **Randomise**, the dice button in the viewport toolbar, turns that into a natural scatter. It is the fast way to lay down a forest, a field of rocks or scattered foliage.

The workflow is select, then randomise, so it works on tiles you have already placed.

1. Paint or rectangle-fill a block of trees. A plain solid grid is fine.
2. Switch to **Select** and select them, by rubber-band drag or `Ctrl+Click`.
3. Click the dice.

Each selected tile moves to a random cell within the selection's own bounding box. There are no knobs. The first press opens a solid block into an uneven scatter with gaps and clusters, and nothing spills outside the area you selected.

Click again for a completely different layout. Repeat presses reshuffle the same tiles within the same area rather than thinning the field further, so you can keep clicking until you like it.

Only real painted tiles are touched, so anything else in a mixed selection is left alone.

## Tile collision

Mark tiles as solid in the palette and every painted copy of them collides. Walls, cliffs, water edges, without placing a single collider by hand.

1. Select the solid tiles in the palette.
2. Click the **wall** button in the panel header. The marked cells tint red.

Clicking it again with the same cells selected unmarks them.

That is the whole authoring step. The engine grows merged static colliders under the layer: contiguous solid tiles are merged into rectangles, so a 20-tile wall is one collider rather than twenty, and moving bodies never snag on seams.

Colliders regenerate whenever you paint, erase or change the solid set, and on every scene load and in the exported game, so nothing extra is saved.

The solid set lives on the Tilemap Layer component, so it applies to every tile of that layer, past and future. Mark a wall once and every wall you ever paint is solid.

### Tile shapes and one-way tiles

A solid tile collides as its whole cell unless you give it a shape. Pick a single solid tile in the palette and two controls appear beside the wall button:

- **Shape**: Full, Top half, Bottom half, Left half, Right half, or one of four slopes. Slope up right is a floor ramp climbing to the right, Slope up left climbs to the left, and the two ceiling slopes are the same turned upside down.
- **One-way** (the up-arrow button): the tile can be stood on from above and passed through from below and the sides, for platforms you jump up onto.

In the palette, a half is tinted over that half only, a slope shows a faint cell with its slope line across it, and a one-way tile has an amber bar along its top.

A tile you painted turned or mirrored gets its shape turned or mirrored with it, so one slope tile serves both directions. One-way tiles always block from above.

Tiles of the same shape still merge: full cells into blocks, top and bottom halves along a row, left and right halves down a column. A row of one-way tiles becomes one platform, so nothing catches on the seams between them. Slopes are one collider each.

### Object collision

Multi-tile objects are not covered by the solid set. They get a collision shape, authored in the palette.

1. Pick the object in the palette.
2. Click the **wall** button. A green collision box appears over the selection, covering the whole footprint.
3. Drag its handles to resize, or drag inside it to move. Shrink it down to the trunk base.
4. Pick a **shape** in the dropdown beside the wall button: Box, Circle or Capsule.
5. Paint. Every stamped object carries that shape as a real Collision Shape component.

The box is remembered per palette region and saved with the scene, so re-picking the same tree later recalls its collider and every future stamp gets it.

Objects painted before the box existed keep the collider they were stamped with. Reshape those individually with the Inspector's collider **Edit** toggle, or re-stamp them.

Stamped objects also come with **Y Sort** already on, pivoting at their bottom edge, so a character with Y Sort at their feet walks behind the canopy and in front of the trunk with no extra setup. See [The 2D View](/docs/r1-alpha8/editor/2d-view#y-sorting).

## Selecting painted tiles

Switch the Mode dropdown back to **Select** and the normal 2D picking tools return.

`Ctrl+Click` toggles individual tiles in and out of a multi-selection, which is how you gather scattered tiles to move or delete together. `Shift+Click` adds without toggling. Dragging a rubber band over empty space box-selects.

Selection is pixel-perfect, so clicking a fully transparent part of a tile falls through to whatever is behind it.

## How tiles are saved

Every painted tile is a named child of the tilemap, `Tile (x, y)` for a single cell and `Object (x, y)` for a composite, saved with the scene like any sprite.

The tileset is stored as a project-relative path, so projects stay portable across machines.
