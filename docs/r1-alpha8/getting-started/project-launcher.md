# The Project Launcher

Start Renzora and the first thing you see is the launcher. It is where you make a new project or open one you were working on, and where you can install plugins and take updates before any project is open.

The window has three parts:

- **The rail** down the left, headed *Dashboard*, with one row per page. Your renzora.com account and the language picker sit at the bottom of it.
- **The page** in the middle.
- **The status strip** along the bottom, with links to the website, YouTube, Discord and GitHub.

## Projects

The page you land on. A project is a folder on your disk that holds your game: its scenes, models, textures, scripts and settings.

| Button | What it does |
|---|---|
| **New Project** | Pick or make an empty folder. It becomes your project, named after the folder, and opens straight away. |
| **New from Template** | Jumps to the Templates page, to start from a finished project instead of an empty one. |
| **Open Project** | Pick a project's `project.toml` file. |

Below the buttons, **Recent Projects** shows every project you have opened, newest first. Each card shows a picture of the project's main scene, taken from the viewport the last time you saved it, so you can spot a project at a glance. A project you have never saved shows a folder icon instead.

- Click a card to open that project.
- The **x** on a card removes it from the list. It does not delete anything on disk.
- A project whose folder has moved or been deleted is greyed out and marked `(missing)`.
- The search box filters the cards by name or folder path.

## Templates

A template is a whole project, already made. Pick one, pick an empty folder, and the template is copied there as your own project and opened. From then on it is no different from a project you started yourself.

Templates come from the Marketplace, so the page has thumbnails, descriptions and a search box. Free templates need no account; a paid one needs you signed in. While one downloads, its card shows how many megabytes have arrived.

## Plugins

Plugins add features to the editor: new tools, new panels, new kinds of content. This page lists the official plugins, and the search box reaches the whole Marketplace catalogue.

Each listing has one button:

| Button | Meaning |
|---|---|
| **Install** | Not installed yet. Free plugins install without an account. |
| **Update** | Installed, and a newer version is out. |
| **Installed** | Installed and up to date. |
| **Needs newer engine** | The newest version needs a newer Renzora than you have. Update Renzora first. |
| **Sign in** | A paid plugin, and you are not signed in. |

Plugins are loaded when Renzora starts, so an install finishes with a **Restart now** button. Restarting from the launcher costs you nothing, because no project is open yet, which is why this page is here.

You can also browse and install plugins from inside the editor, through the **Marketplace** button. See [The Marketplace](/docs/r1-alpha8/marketplace/marketplace).

## Updates

The same updater as **Help > Check for Updates** in the editor, as a page: the version you have, the versions on offer, and the button that installs one. Updating here is the safest moment to do it, because there is no open scene to lose. See [Keeping it up to date](/docs/r1-alpha8/getting-started/installation#keeping-it-up-to-date).

## Changelog

Every release of Renzora, newest first, with its notes and a link to the release on GitHub. The one you are running is tagged **This build**, and prereleases are marked as such.

## Your account

The bottom of the rail is your renzora.com account. Signed out, it is a **Sign in** button; signing in here carries over into the editor. Signed in, it shows your picture and username.

You only need an account to buy paid items from the Marketplace and to publish your own. Everything free works without one.

## Language

The last row of the rail picks the language for the whole editor. It opens a searchable list of every language Renzora ships with. The change is instant and is remembered next time.

## The Rust strip

If Rust is not installed on your computer, a strip across the top of the launcher offers to install it. Your scripts and Marketplace plugins are compiled on your machine, so you will want it. See [Rust](/docs/r1-alpha8/getting-started/installation#rust).

## The background

The animated scene behind the launcher can be turned down in **Settings > Renderer > Launcher Effects** if it is heavy on your machine: **Full**, **Reduced**, or **Auto**, which reduces it on ultrawide and 4K-plus displays.

## What's next

Click **New Project**, then follow [Your First Scene](/docs/r1-alpha8/getting-started/first-scene).
