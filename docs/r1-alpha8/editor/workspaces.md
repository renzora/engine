# Workspaces and Panels

The editor is made of **panels** (the Viewport, Hierarchy, Inspector, Assets and so on) arranged in **workspaces**. A workspace is a layout set up for one kind of job. Switching workspace swaps the whole arrangement in one click, and every panel can be moved, resized, stacked or torn off into its own window.

![The editor in the Scene workspace](/docs/r1-alpha8/images/editor-overview.jpg)

## The top bar

From left to right:

| Item | What it does |
|---|---|
| Menu (three lines) | The main menu: File, Edit, View, Help, Import, Export Project, Settings and your account |
| Save (floppy disk) | Save the open scene (`Ctrl+S`) |
| Gear | Open [Settings](/docs/r1-alpha8/editor/settings) (`Ctrl+,`) |
| Wrench | The Companion: a profiler and the progress of background work |
| Scene switcher | Your project and the open scene, such as `my_game / main`. See [Scenes](/docs/r1-alpha8/editor/hierarchy#scenes). |
| Magnifier | The command palette (`Ctrl+P`) |
| Workspace ribbon | One tab per workspace |
| Play | Run your game. See [Playing your game](/docs/r1-alpha8/editor/play-mode). |
| Marketplace | Browse and install assets and plugins (see [Marketplace](/docs/r1-alpha8/marketplace/marketplace)) |

When an update is ready, a small chip appears in the top bar to say so. Clicking the Renzora mark opens **About**.

![The top bar](/docs/r1-alpha8/images/top-bar.png)

### The command palette

Press `Ctrl+P`, or click the magnifier, to search for anything by name. The palette has three tabs:

- **Commands**: every editor action, with its shortcut beside it.
- **Entities**: every object in the open scene. Pick one to select it.
- **Settings**: jump straight to a setting.

![The command palette on its Commands tab](/docs/r1-alpha8/images/command-palette.png)

## Built-in workspaces

| Workspace | What it is laid out for |
|---|---|
| Scene | Building levels: Viewport, Code Editor and Game tabs in the middle, Hierarchy above Inspector on the right |
| UI | Designing game UI: Hierarchy and a UI palette, the UI canvas, and the Inspector |
| Scripting | Writing code: Hierarchy above Problems and Console, the Code Editor in the middle, a Viewport and a shader preview on the right (see [Code Editor](/docs/r1-alpha8/editor/code-editor)) |
| Animation | Animating characters: animation tools, a stage, and an animation inspector (see [Animating](/docs/r1-alpha8/animation/animating)) |
| Materials | Building materials: a preview, the material's settings and its node graph (see [Materials](/docs/r1-alpha8/world/materials)) |
| Particles | Building particle effects: a preview, the emitter's settings and its graph (see [Particles](/docs/r1-alpha8/world/particles)) |
| Terrain | Building terrain from a graph (see [Terrain](/docs/r1-alpha8/world/terrain)) |

Plugins from the Marketplace can add workspaces of their own.

![The Scripting workspace with a Rust script open in the Code Editor](/docs/r1-alpha8/images/scripting-workspace.png)

## The workspace ribbon

The row of workspace tabs in the top bar:

| What you do | What happens |
|---|---|
| Click a workspace | Switch to it |
| Drag a workspace | Move it along the ribbon |
| Right-click a workspace | **Rename** or **Remove** it (you cannot remove the last one) |
| Click **+** | Add a new, empty workspace named "Workspace 2", "Workspace 3" and so on |
| Drop a panel tab on the ribbon | Make a new workspace holding that panel |

A new, empty workspace shows an **Add Panel** button. Click it to pick the first panel.

## Arranging panels

| What you do | What happens |
|---|---|
| Click a tab | Show that panel |
| Drag a tab onto another panel | Stack it as a tab there, or drop it on an edge to split the space |
| Drag the line between two panels | Resize them |
| Click **+** at the end of a tab bar | Add a panel that is not already there, from a searchable list |
| Click a tab's **x** | Close that panel |
| Right-click a tab | **Undock** or **Close panel** |

Side panels keep their size in pixels when you resize the editor window, so the viewport is what grows and shrinks.

### Floating windows

To give a panel its own window (handy on a second monitor), hold `Ctrl` and drag its tab out, use the small grip that appears on a tab when you hover it, or right-click the tab and choose **Undock**.

A floating window is a full panel area of its own: you can stack and split tabs inside it, and drag tabs between it and the main window. Floating windows are remembered with the rest of your layout.

## The bottom panel

The bottom panel is shared by every workspace, so your Assets and Console are always one keypress away. Its tabs are **Assets**, **Timeline**, **Console**, **Mixer** and **Shapes**.

![The bottom panel open on Assets, with the Panels dropdown at its top right](/docs/r1-alpha8/images/assets-panel.png)

| What you do | What happens |
|---|---|
| `Ctrl+Space` | Open or close it |
| Click the chevron at the bottom of the window | Open it again at the height it had |
| Drag its top edge | Resize it. Drag it nearly shut and it closes. |
| **Overlay** / **Layout** button | Overlay floats it over the workspace; Layout gives it its own space so the panels above shrink to fit |

The bottom panel starts closed the first time you open the editor.

### Panel sets

You can keep several sets of bottom-panel tabs and swap between them, for example one for building levels and one for sound. The dropdown at the top right of the bottom panel (named **Panels** to begin with) lists your sets: pick one to switch, choose **New Panel Set** to add one, or **Remove This Set**. Sets can be renamed and reordered.

## Your layout is saved

Everything above (workspaces, panel positions, floating windows, the bottom panel and its sets) is saved for you automatically, so the editor opens the way you left it.

To undo your changes, open **Menu > View**:

| Item | What it resets |
|---|---|
| Reset Layout | The workspace you are in |
| Reset Workspace | Every workspace, back to the built-in set. The bottom panel is kept. |
| Reset Global Docks | The bottom panel and its sets |
| Reset to Defaults | A dialog to pick what to reset: workspaces and panels, editor settings, viewport and camera, keyboard shortcuts |

## Other panels

Use the **+** on any tab bar to add these where you want them:

| Panel | What it shows |
|---|---|
| History | Your undo and redo steps; click one to go back to it |
| Problems | Errors in your scripts and shaders |
| Camera Preview | What the selected camera sees |
| Viewport 2, 3, 4 | Extra viewports (see [The Viewport](/docs/r1-alpha8/editor/viewport#more-than-one-viewport)) |
| Navmesh | Navigation mesh tools (see [Navigation](/docs/r1-alpha8/gameplay/navigation)) |
| Network, Net Settings | Multiplayer traffic and settings (see [Multiplayer](/docs/r1-alpha8/gameplay/multiplayer)) |
