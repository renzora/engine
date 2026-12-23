# Editor Tour

A quick walk around the editor so you know what you are looking at. Every area has its own page with the detail; this one is the map.

![The editor in the Scene workspace with a 3D scene open](/docs/r1-alpha8/images/editor-overview.jpg)

## The layout at a glance

| Area | Where | What it is for |
|---|---|---|
| Top bar | Across the top | The menu, saving, Settings, which scene you are editing, the workspaces, and **Play**. |
| Viewport | Middle | Your scene, live. Click things to select them and drag to move them. |
| Hierarchy | Top left | A list of everything in the scene. |
| Assets | Below the Hierarchy | The files in your project. |
| Tool tabs | Below the Viewport | Timeline, Console, Mixer, Shapes, Tilemap and Sprite Anim. |
| Inspector | Right | The settings of whatever you have selected. |
| Bottom panel | Along the bottom | Empty to begin with: a place for panels you want in every workspace. |
| Status bar | The very bottom | Save state, language, theme, and live readouts such as frame rate and memory. |

The editor window is an ordinary window: move it, resize it and maximize it the way you would any other.

## The top bar

![The top bar](/docs/r1-alpha8/images/top-bar.png)

**Left side**

- **Menu** opens the main menu (see below).
- The **floppy disk** saves the scene you are editing.
- The **gear** opens Settings.
- The **scene switcher** names the project and the scene you are editing, for example `my_game / main`. Click it to jump to another open document or another scene in the project.

**Middle**

- The **magnifier** opens the command palette (`Ctrl+P`): type to find any action or tool.
- The **workspace tabs** (Scene, UI, Scripting and so on). See [Workspaces](#workspaces).

**Right side**

- **Play** starts your game. While it runs the button reads **Stop**. The small arrow beside it lets you play the scene you have open instead of the game's first scene, or run **Simulate**, which runs physics and scripts on the scene you are editing and puts everything back when you stop. `F5` plays and stops.
- **Marketplace** opens the store, where you find plugins, models, materials and more. See [The Marketplace](/docs/r1-alpha8/marketplace/marketplace).
- When an update is waiting, a chip appears here too. Click it to update.

## The menu

Click **Menu** in the top-left corner.

![The main menu with the File submenu open](/docs/r1-alpha8/images/menu-file.png)

Your account is at the top. Below it are four rows that open submenus when you hover them:

| Menu | What is in it |
|---|---|
| **File** | New Project, Open Project, Recent Projects, New Scene, Open Scene, Save, Save As, Import Files, Import Folder, New Plugin, Install Plugin |
| **Edit** | Undo, Redo |
| **View** | Zoom In, Zoom Out, Reset Zoom, Fit All, Isolation Mode, Reset Layout, Reset Workspace, Reset Global Docks, Reset to Defaults |
| **Help** | Documentation, YouTube, Discord, GitHub, Check for Updates, About Renzora Engine |

Under those are three shortcuts you will use a lot: **Import** (files or a whole folder), **Export Project**, and **Settings**. Last comes **Sign in**, or **My Library** and **Sign out** when you are signed in.

Leaving a project (New Project, Open Project, or picking a recent one) closes everything you have open, so the editor asks first if anything is unsaved.

## Workspaces

The tabs in the middle of the top bar are workspaces. Each one arranges the panels for a particular job, and switching is instant.

| Workspace | For |
|---|---|
| **Scene** | Building and arranging your level. Where you start. |
| **UI** | Laying out menus and HUDs. |
| **Scripting** | Writing code. |
| **Animation** | Animating characters and objects. |
| **Materials** | Designing surfaces with a node graph. |
| **Particles** | Fire, smoke, sparks and other effects. |
| **Terrain** | Building landscapes. |

Plugins can add more workspaces. You can also make your own: press **+** at the end of the tabs, drag tabs to reorder them, and right-click a tab to rename or remove it. Changes to a workspace's layout are remembered. If you make a mess of one, **Menu > View > Reset Workspace** puts it back. See [Workspaces](/docs/r1-alpha8/editor/workspaces).

## The viewport

The big view in the middle is your scene. In the Scene workspace it shares its spot with three other tabs: **Code Editor**, for your scripts, **Game**, where your game appears when you press Play, and **Docs**, this manual.

![A selected crate with the move gizmo on it](/docs/r1-alpha8/images/viewport-move-gizmo.jpg)

- **Click** something to select it. A gizmo appears on it; drag its coloured handles to move, rotate or scale it.
- **Hold the right mouse button and drag** to look around. While holding it, `W` `A` `S` `D` fly, `Q` and `E` go down and up, and `Shift` goes faster.
- **Scroll** to zoom. **Middle-drag** (or `Alt` + left-drag) orbits around what you are looking at.
- Press **`F`** to frame whatever is selected.

The strip along the top of the viewport holds the tools: Select (`Q`), Move (`W`), Rotate (`E`) and Scale (`R`), undo and redo, snapping, and the view and shading options. See [The Viewport](/docs/r1-alpha8/editor/viewport).

## The Hierarchy

Everything in your scene, as a list. Things can be nested inside other things, so a model keeps its parts together and a lamp can carry its light with it.

![The Hierarchy panel](/docs/r1-alpha8/images/hierarchy-panel.png)

- **Add Entity** opens a searchable list of everything you can add: shapes, lights, cameras and more.
- **Click** a row to select it. **Drag** a row onto another to nest it.
- **Right-click** a row for Rename, Duplicate, Delete, and more.
- The **eye** hides something while you edit; the **lock** stops it being clicked or dragged in the viewport by accident.

In an empty scene the Hierarchy offers a few starters instead, so you are never looking at a blank panel. See [The Hierarchy](/docs/r1-alpha8/editor/hierarchy).

## The Inspector

Select something and the Inspector shows all of its settings, grouped into sections. Change a value and you see the result immediately.

![The Inspector showing a selected crate](/docs/r1-alpha8/images/inspector-overview.png)

With nothing selected, the Inspector shows the scene itself: its name, how many things are in it, and the world's sky, sun and fog settings.

The **Add** button at the top of the Inspector attaches a new component, which gives the selected thing a new ability. See [The Inspector](/docs/r1-alpha8/editor/inspector).

## Assets and the tool tabs

**Assets**, under the Hierarchy, holds the files in your project: models, textures, materials, scripts, scenes. Drag them into the viewport. See [Assets](/docs/r1-alpha8/editor/assets).

Under the viewport is a row of tool tabs:

| Tab | What it is |
|---|---|
| **Timeline** | For animation. See [Animating](/docs/r1-alpha8/animation/animating). |
| **Console** | Messages from the editor and your game, including script errors. See [The Console](/docs/r1-alpha8/editor/console). |
| **Mixer** | Sound volumes. See [Audio](/docs/r1-alpha8/world/audio). |
| **Shapes** | Ready-made shapes: click one to add it, or drag it into the viewport. |
| **Tilemap** | Painting 2D tile maps. |
| **Sprite Anim** | Building 2D sprite animations. |

## The bottom panel

One panel along the bottom, shared by every workspace. It starts empty: drag any tab into it to have that panel in every workspace. `Ctrl+Space` shows or hides it.

## Panels everywhere

Every panel lives in a tab, and every tab can be moved. Drag a tab to dock it somewhere else, or press the **+** beside a row of tabs to add another panel there. **Menu > View > Reset Layout** undoes any rearranging.

## Shortcuts to learn first

| Keys | Does |
|---|---|
| `Ctrl+S` | Save the scene |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `F5` | Play / stop |
| `Ctrl+P` | Command palette |
| `Ctrl+Space` | Show or hide the bottom panel |
| `Q` `W` `E` `R` | Select, move, rotate, scale |
| `F` | Frame the selection |
| `Delete` / `Ctrl+D` | Delete / duplicate the selection |

The full list is in [Keyboard Shortcuts](/docs/r1-alpha8/editor/shortcuts), and you can change any of them in **Settings > Shortcuts**.

## What's next

- [Your First Scene](/docs/r1-alpha8/getting-started/first-scene) puts all of this to use.
- [Core Concepts](/docs/r1-alpha8/getting-started/concepts) explains the words you will keep meeting.
