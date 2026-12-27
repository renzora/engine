# Settings

Settings holds both your project's options (window size, boot scene, graphics quality) and your own editor preferences (theme, fonts, camera feel). Changes apply straight away; there is no Apply button.

Open it with `Ctrl+,`, the gear in the top bar, or **Menu > Settings**.

![The Settings window, with the grouped sidebar and its search box on the left](/docs/r1-alpha9/images/settings-window.png)

The sidebar on the left lists the pages in groups. Type in its search box to find a setting by name.

## Project

These are saved with your project and shape the game you export.

### Project

| Setting | What it does |
|---|---|
| Name | Your project's name |
| Boot Scene | The scene your game starts on |
| Game UI Font | The default font for your game's UI |
| Game Language | The language your game starts in |
| Game UI Theme | The default look of your game's UI |
| Hidden Objects Stay Hidden in Game | When on, objects you hid with the Hierarchy's eye stay hidden in the game too |
| Show Scene While Loading | Off (the default): while a scene loads, only global scenes are drawn, so models never pop in. On: the level shows as it arrives, for a see-through loading screen |

### Window

| Setting | What it does |
|---|---|
| Width, Height | The game window's starting size |
| Resizable | Whether players can resize the window |
| Mode | Windowed, Fullscreen or Borderless |
| VSync | Sync to the screen's refresh rate |
| Frame Rate Limit | Cap the frame rate |
| Render Resolution | **Stretch Mode**, **Width**, **Height** and **Aspect Mode**: draw the game at a fixed size and scale it to the window, which suits pixel art |

### Rendering

| Setting | What it does |
|---|---|
| Mode | **Forward** or **Deferred** rendering |
| Graphics Quality | **Low**, **Medium** or **High**. New projects start on Medium. The editor's viewport follows this too, so what you see is what ships. |
| Render Scale | Draw the game's 3D at a lower resolution and scale it up, to run faster |
| Game Graphics Backend | Which graphics API the exported game uses |
| Physics | The physics backend for 3D and for 2D |
| Image Filter | For 2D: **Linear** (smooth) or **Nearest** (crisp, for pixel art) image scaling |

## Appearance

### Interface

| Section | Settings |
|---|---|
| Fonts | **UI Font**, **Code Font** and **Font Size** (10 to 24) |
| Language | The editor's language |
| Display | **UI Scale** (75% to 300%) and **Scroll Speed** |
| Hierarchy | **Parent Stacking** (keep parents pinned while you scroll), **Toggle on Click** (clicking a row opens its branch) and **Indent Spacing** (how far rows are indented) |
| Inspector | **Default Expand** and **Rail Sweep** (see [Inspector](/docs/r1-alpha9/editor/inspector#settings-that-change-the-inspector)) |
| General | **Boilerplate** in new files, and what happens **After Dragging From The Bottom Panel** |

The built-in UI fonts are Inter (the default), System UI, Roboto, Open Sans and Noto Sans. Code fonts are JetBrains Mono, Fira Code and Source Code Pro.

If a UI Scale makes the editor hard to use, press `Ctrl+0` to go back to 100%.

The language button in the status bar (it reads **English**) switches the editor's language too.

### Theme

Renzora comes with a **Dark** and a **Light** theme. Pick one under **Active Theme**, or from the theme button at the right end of the status bar.

Below the picker, every colour of the editor is listed in groups: Semantic Colors, Surfaces, Text, Widgets, Panels, Syntax Tokens (the code editor's colours) and Editor Chrome, then the styles of individual widgets. Click a swatch to change it, and the editor updates as you go. Click **Save** to keep your changes as a theme of your own.

Your themes are saved in your project's `themes/` folder, so they travel with the project.

![Settings > Appearance > Theme, with the Active Theme dropdown and the colour rows](/docs/r1-alpha9/images/settings-theme.png)

## Editor

These are your own preferences, kept on your computer rather than in the project.

| Page | What it holds |
|---|---|
| General | **Developer** (Dev Mode, Console Log Limit), **Import** (Drop Import, Render Thumbnails), and **Scenes** (what to do when a scene is changed outside the editor) |
| Renderer | **Graphics Backend** (needs a restart), **Launcher Effects** (Auto, Full or Reduced), **Seasonal Theme** (dress the launcher for the time of year, see [The Project Launcher](/docs/r1-alpha9/getting-started/project-launcher#seasonal-themes)), and **Throttle When Unfocused** (slow the editor down while you are in another app) |
| Auto-Save | Turn auto-save on or off, and how often it saves (300 seconds by default) |
| Plugins | Which plugins load, in two groups: **This Project**, whose switches are saved with the project, and **All Projects**, whose switches are yours. Each card can move its plugin to the other group, and **Trust** runs a project plugin you had not agreed to. When the project's scripts need a language plugin, such as Lua, that only you have, **Add to project** copies it in. Changes take effect after a restart. |
| Viewport | **Grid** (Show Grid, Show Subgrid, Axis Gizmo, 2D grid colour, 2D cursor coordinates) and **Labels** (names over objects, where to show them, their size, colour and how far away they fade) |
| Camera | Move speed, look, orbit, pan and zoom sensitivity, Invert Y, and more |
| Gizmos | What the viewport draws: colliders, bounding boxes, skeletons, lights, cameras, how see-through a gizmo is while dragging, and whether the gizmo sits at an object's base |
| Scripting | **Embed Game in Editor** (see [Playing your game](/docs/r1-alpha9/editor/play-mode)), and the Code Editor's options (see [Code Editor](/docs/r1-alpha9/editor/code-editor)) |

## Controls

| Page | What it holds |
|---|---|
| Input | Your game's **input actions**: name an action such as "jump", then bind keys, mouse buttons and gamepad inputs to it. Scripts read actions by name. See [Input](/docs/r1-alpha9/gameplay/input). |
| Shortcuts | Every editor shortcut, grouped. Click one to change it. See [Shortcuts](/docs/r1-alpha9/editor/shortcuts). |

## Plugins

Installed plugins that have settings of their own get a page each, in a **Plugins** group at the bottom of the sidebar.

## Starting over

**Menu > View > Reset to Defaults** opens a dialog where you tick what to reset: workspaces and panels, editor settings, viewport and camera, and keyboard shortcuts.
