# Assets and Importing

The **Assets** panel shows the files in your project: models, textures, sounds, materials, scripts and scenes. In the Scene workspace it sits under the Hierarchy.

![The Assets tab: folder tree on the left, the grid on the right, the toolbar along the top](/docs/r1-alpha9/images/assets-panel.png)

## Finding your way around

| Part | What it does |
|---|---|
| Left pane | Your project's folders as a tree. The small switch at its top picks between **Project**, **Recent** and **Favourites**. |
| Up one folder | Go to the parent folder |
| Breadcrumb | The path of the folder you are in. Click any part to jump there. |
| Search | Find files in the current folder by name |
| List view / Grid view | Show files as rows or as picture tiles |
| Sort | Order by **Name**, **Type**, **Size** or **Date Modified**, ascending or descending |
| Footer | How many items there are and how many are selected, and a slider for the tile size |

Click a file to select it, and `Ctrl+A` selects every file in the folder.

To mark a file you use a lot, right-click it and choose **Favorite**. It then shows up under **Favourites**.

## Opening a file

Double-click a file to open it where it belongs:

| File | Opens in |
|---|---|
| Scene (`.bsn`) | The viewport, as the open scene |
| Rust script, shader | The [Code Editor](/docs/r1-alpha9/editor/code-editor) |
| Material | The Materials workspace (see [Materials](/docs/r1-alpha9/world/materials)) |
| Particle effect | The Particles workspace (see [Particles](/docs/r1-alpha9/world/particles)) |

## Using a file in your scene

Drag it out of the panel:

- A **model** into the viewport places it on the surface under the cursor.
- A **material** onto an object in the viewport, or onto its row in the [Hierarchy](/docs/r1-alpha9/editor/hierarchy), applies it.
- A **script** onto a Hierarchy row attaches it.
- A **scene** onto the Hierarchy adds it to the open scene.
- Any file onto an Inspector box that says **Drag asset here** fills that slot.

## Making new files

Click **Import** in the toolbar, or right-click empty space in the panel. Under **Create Asset** you can make:

| Item | Makes |
|---|---|
| Material | A PBR material |
| Rust Script | A new script (see [Rust scripts](/docs/r1-alpha9/gameplay/rust-scripts)) |
| UI Template | A UI markup file for game UI |
| Scene | An empty `.bsn` scene |
| Plugin | A plugin in the project's `plugins/` folder, from a template (see [Native Plugins](/docs/r1-alpha9/extending/native-plugins#making-one)) |

Other parts of the editor add their own entries here, such as a Sprite Material, a Particle Effect and terrain graph presets. **New Folder** makes a folder.

The new file is created in the folder you are in, ready to be named.

## The right-click menu

Right-click a file for:

| Item | What it does |
|---|---|
| Open in ... | Open it in the editor it belongs to |
| Rename | Rename it in place |
| Duplicate | Make a copy beside it |
| Favorite / Unfavorite | Add it to, or take it off, your Favourites |
| Copy Path | Copy its path within the project |
| Reveal in Explorer | Show it in your system's file manager |
| New | The Create Asset list and **New Folder** |
| Delete | Delete it. If it is part of a selection, the whole selection goes. |

## Importing

You can bring files into your project three ways:

- **Drag them** from your file manager and drop them anywhere on the editor.
- **Menu > File > Import Files…** or **Import Folder…**
- The **Import** button in the Assets toolbar, which offers **Files** (from disk), **Folder** (a whole folder) and **Marketplace** (browse assets in the [Marketplace](/docs/r1-alpha9/marketplace/marketplace)).

![The Import window: Files, Folder and Marketplace above the Create Asset rows](/docs/r1-alpha9/images/assets-import-menu.png)

### What you can import

| Kind | Formats |
|---|---|
| 3D models | `.gltf`, `.glb`, `.obj`, `.stl`, `.ply`, `.fbx`, `.usd`, `.usda`, `.usdc`, `.usdz`, `.abc`, `.dae`, `.bvh`, `.blend` |
| Images | `.png`, `.jpg`, `.jpeg`, `.bmp`, `.tga`, `.webp`, `.hdr`, `.exr`, `.ktx2`, `.dds`, `.svg`, `.svgz` |
| Audio | `.wav`, `.ogg`, `.mp3`, `.flac` |
| Fonts | `.ttf`, `.otf` |
| Renzora files | scenes (`.bsn`), materials, particle effects |

Models are converted to `.glb` as they come in, so every model in your project is in one format. Everything else is copied as it is. Importing a `.blend` file needs Blender installed on your computer.

### The import window

When you import models, a window opens so you can check them before they go in.

The tabs on the left let you look through what is coming in:

| Tab | What it shows |
|---|---|
| Files | The files you are importing, with **Add files** and **Add folder** to bring in more |
| Scene | Each model's tree of parts |
| Meshes | Every mesh in the models |
| Materials | Every material in the models |
| Destination | Where the files go: a **Folder per file**, or **All in one folder** |

The middle shows a preview, with switches for an environment, lights and a grid so you can see the model the way it will look.

The column on the right holds the options:

| Option | What it does |
|---|---|
| Scale | How big the model comes in. **Auto** works out a sensible size. |
| Up axis | Which way is up in the file: **Auto**, **Y-Up** or **Z-Up** |
| Hierarchy | Keep the parts **As authored**, make **One node per mesh**, or **Combine meshes** into one |
| Flip UVs, Generate normals | Fixes for models whose textures are upside down or whose shading looks wrong |
| Extract | Which parts to bring in: **Skeleton + skin**, **Animations**, **Textures**, **Materials** |
| Optimize | Reorder the mesh data so it draws faster: **Vertex cache**, **Overdraw**, **Vertex fetch** |

### Import settings

Under **Settings > Editor > General > Import**:

| Setting | What it does |
|---|---|
| Drop Import | Whether dropping files on the editor imports them |
| Render Thumbnails | Draw a picture tile for each model and material |
