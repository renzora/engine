# The Code Editor

The Code Editor is where you write your game's Rust scripts, shaders and UI templates without leaving Renzora. It sits as a tab beside the Viewport in the Scene workspace, and fills the middle of the **Scripting** workspace.

![The Scripting workspace with a Rust script open in the Code Editor](/docs/r1-alpha8/images/scripting-workspace.png)

To learn how scripts work, see [Rust scripts](/docs/r1-alpha8/gameplay/rust-scripts).

## Opening files

- Double-click a script or shader in the [Assets](/docs/r1-alpha8/editor/assets) panel.
- Right-click a file and choose **Open in Code Editor**.
- Drag a file from the Assets panel onto the Code Editor.

Each open file gets a tab along the top. A dot on a tab means it has unsaved changes. Press `Ctrl+S` to save. Closing a tab with unsaved changes asks whether to save them first.

Each open file keeps its own undo history, cursor, scroll position and folds, so you can switch tabs and carry on where you left off.

### Following the selection

When you select an object, the Code Editor shows that object's scripts and UI templates as its tabs, so the code you are working on always matches the object you picked. Tabs with unsaved changes stay open when you switch.

## The toolbar

| Button | What it does |
|---|---|
| - / + | Make the text smaller or bigger (`Ctrl+-` and `Ctrl+=`; `Ctrl+0` resets) |
| Minimap | Show the whole file in miniature down the right edge. The outlined band, in your theme's accent colour, marks what is on screen; click or drag the minimap to move there. It hides itself when the panel is too narrow to spare the room |
| Whitespace | Show spaces and tabs as faint marks |
| Word Wrap | Wrap long lines to the panel's width instead of scrolling sideways |
| Compile | Shown for shader files: save and rebuild the shader straight away |
| Build Plugin | Shown for files of a plugin in your project: save and compile the plugin |
| Restart to Load | Shown once a plugin has been built: save everything and restart the editor, back in this project, with the new version |

## Writing code

The editor helps as you type:

- **Colours** for Rust, shaders (`.wgsl`, `.wesl`, `.glsl`), `.toml`, `.json`, `.html`, `.sql`, shell scripts and Renzora scenes (`.bsn`).
- **Brackets and quotes close themselves** when you type the opening one.
- **New lines keep their indent**.
- **Tab** indents by four spaces, and **Backspace** in the indent takes a whole tab back.
- **Folding**: click the arrow beside a block's first line to hide it.
- **Typing in other languages** through your system's input method works, including Chinese, Japanese and Korean.

The editor takes your typing only after you click in it. Click anywhere else, such as the Viewport, and the keys go there instead, so you can fly the camera with `WASD` while a script stays open beside it.

| To | Press |
|---|---|
| Go to a line | `Ctrl+G` |
| Comment or uncomment lines | `Ctrl+/` |
| Delete the line | `Ctrl+Shift+K` |
| Move the line up or down | `Alt+Up` / `Alt+Down` |
| Duplicate the line | `Alt+Shift+Up` / `Alt+Shift+Down` |
| Undo / redo | `Ctrl+Z` / `Ctrl+Y` (or `Ctrl+Shift+Z`) |

The full list is on the [Shortcuts](/docs/r1-alpha8/editor/shortcuts#in-the-code-editor) page.

## Saving

Saving a Rust script rebuilds it in the background, so you can keep working. If you press Play while a script is still building, Play waits for it, and the status bar shows **Compiling** with the file's name.

Saving a file of a plugin in your project's `plugins/` folder rebuilds that plugin the same way, and Play waits for it too. The game uses the new version at once; the editor needs **Restart to Load**. To make a plugin, use **File > New Plugin** (see [Native Plugins](/docs/r1-alpha8/extending/native-plugins#making-one)).

## Problems

An error in a Rust file is marked in red on its line, with the message beside it. The **Problems** panel lists every error in your scripts and plugins. Click a row to jump to the file and line. In the Scripting workspace it sits under the Hierarchy, beside the Console.

## Code Editor settings

Under **Settings > Scripting**, in the **Code Editor** section:

| Setting | What it does |
|---|---|
| Auto-close pairs | Close brackets and quotes as you type the opening one |
| Trim on save | Remove spaces at the ends of lines when you save |
| Minimap | Show the minimap |
| Whitespace markers | Show spaces and tabs |
| Word Wrap | Wrap long lines |
| Build Plugins on Save | Compile a plugin in the background when you save one of its files |

The fonts are set under **Settings > Appearance > Interface** (**Code Font**), and the code colours are part of the theme (**Syntax Tokens**, see [Settings](/docs/r1-alpha8/editor/settings#theme)).
