# The Project Launcher

Start Renzora and the first thing you see is the launcher. It is where you make a new project or open one you were working on, and where you can install plugins and take updates before any project is open.

The window has three parts, over an animated sky of drifting light:

- **The top bar**, with a link for each section: Projects, Templates, Plugins, Updates and the Changelog. Each section fills the window, and a link glides the launcher to it; there is no scrolling. A dot on **Updates** means a new build is out. On the right are the language button, showing the language in use (click it to pick another), and your renzora.com account.
- **The section** in the middle, its cards frosted glass that blurs the sky behind them. A long list, such as the plugins, the versions on Updates or the changelog, scrolls inside its section with its own scrollbar; the launcher as a whole does not scroll.
- **The bottom strip**, with the frame rate and links to the website, the docs, YouTube, Discord and GitHub, with the project's star count in brackets.

## Projects

The page you land on. Its heading is the name of the project in focus, with when it was last saved and where its folder is above it. A project is a folder on your disk that holds your game: its scenes, models, textures, scripts and settings.

Below the heading are two rows of the projects you have opened, newest first, as many as the window is wide. The tiles swell as the cursor comes near them, the closest the most. When there are more, the last place is an **All projects** tile, which lays every project out; press **Show less** to come back. A tile shows a picture of the project's main scene, taken from the viewport the last time you saved it, so you can spot a project at a glance. A project you have never saved shows a glyph in its own colour instead.

The project in focus wears a white ring. Its picture fills the window behind everything else, at full size (the editor saves a full-size copy of the viewport each time you save the main scene, so a project you have not saved since updating shows a softer picture until you do), and its name becomes the page's heading, beside the Renzora version it was made with.

- Point at a tile to bring it into focus: the heading and the picture follow the cursor.
- Click a tile to open the project.
- The **Left** and **Right** arrow keys move the focus along your projects, and **Enter** opens the focused one.
- Hover a tile for its **x** button, which removes the project from the row. It does not delete anything on disk.
- A project whose folder has moved or been deleted shows a warning sign and is marked **Missing**.

Centred under the rows are the two ways to start that are not a tile:

| Button | What it does |
|---|---|
| **New project** (the coloured button) | Pick or make an empty folder. It becomes your project, named after the folder, and opens straight away. |
| **Open project** (the outlined button) | Pick a project's `project.toml` file, for a project that is not in the rows yet. |

To start from a finished project instead of an empty one, go to **Templates**.

## Templates

A template is a whole project, already made. Pick one, pick an empty folder, and the template is copied there as your own project and opened. From then on it is no different from a project you started yourself.

Templates come from the Marketplace, three across in a list that scrolls. Each card shows the template's picture, cropped from the middle to fill the card rather than stretched (a colour band stands in until it has downloaded, or when the template has none), with who made it in its corner. Below the picture the card says what the template is, shows the price if it is not free, and **Use this template** starts it. Free templates need no account; a paid one needs you signed in. While one downloads, its card shows how many megabytes have arrived.

## Plugins

Plugins add features to the editor: new tools, new panels, new kinds of content. This page lists the official plugins, and the search box beside the heading reaches the whole Marketplace catalogue. The chips under the heading narrow the list to **All**, **Installed**, or installed plugins with an **Update**.

The plugins are a list, one per row. Each row shows the plugin's icon, its name, who made it and its version, a short description, its price (or **Free**) and how many times it has been downloaded. At its right end is one button:

| Button | Meaning |
|---|---|
| **Install** | Not installed yet. Free plugins install without an account. |
| **Update** | Installed, and a newer version is out. |
| **Installed** (a green tick) | Installed and up to date. Nothing to press. |
| **Needs newer engine** | The newest version needs a newer Renzora than you have. Update Renzora first. |
| **Sign in** | A paid plugin, and you are not signed in. |

Plugins are loaded when Renzora starts, so an install finishes with a **Restart now** button. Restarting from the launcher costs you nothing, because no project is open yet, which is why this page is here.

You can also browse and install plugins from inside the editor, through the **Marketplace** button. See [The Marketplace](/docs/r1-alpha9/marketplace/marketplace).

## Updates

The same updater as **Help > Check for Updates** in the editor, as a page. The banner shows the version you have beside the one on offer, with the button that downloads it and then installs it. Below it, the **Settings** card is where you pick the channel, turn on **Dev mode** (which adds the Nightly channel) and choose where Renzora is installed. The **Every build** card beside it lists each version the channel offers, one per row, with how many there are; pick one to install it, older ones included, which is how you roll back. Updating restarts Renzora, which is why it is done here, before a project is open. See [Keeping it up to date](/docs/r1-alpha9/getting-started/installation#keeping-it-up-to-date).

## Changelog

Every release of Renzora, newest first. Each card shows the release date and commit, the tag, and its first few changes with their kind (**feat**, **fix**, **perf** and so on). Click a card to open the release on GitHub, or **All releases** for the full list. The one you are running is tagged **This build**, and nightlies are marked as such.

## Your account

The right of the top bar is your renzora.com account. Signed out, it is a **Sign in** button, which opens the sign-in panel (you can also create an account or reset your password from it); signing in here carries over into the editor. Signed in, it shows your username and picture; hover it to sign out.

You only need an account to buy paid items from the Marketplace and to publish your own. Everything free works without one.

## Language

The language button in the top bar shows the language in use and picks the language for the whole editor. It opens a panel of every language Renzora ships with, each under its own name with a badge showing its code, and a search box that finds one by name or code (typing **de** or **deutsch** both find German). The one in use is ticked. The change is instant and is remembered next time; press **Esc** or click outside the panel to close it without changing anything.

## The Rust strip

If Rust is not installed on your computer, a strip across the top of the launcher offers to install it. Your scripts and Marketplace plugins are compiled on your machine, so you will want it. See [Rust](/docs/r1-alpha9/getting-started/installation#rust).

## Opening a project

While a project loads, the launcher's ribbons become the progress bar: they light up in their colours from left to right as the load goes on, still dim lavender ahead of it, with a soft glow where the two meet. Above them is the project's name; below, the percentage and the step the editor is on (reading the scene, loading textures, processing models), followed by how many megabytes have been read and the file it is working on.

Everything on this screen is the loader's real progress. The fill and the percentage are the share of the loading work that is finished, counted in the same steps that decide when the editor opens, so 100% and the editor appearing are the same moment. Nothing is timed or estimated: if one step takes a while, the bar holds still for that while.

## The background

The ribbons of light behind the launcher and the loading screen drift slowly. To hold them still, set **Settings > Renderer > Launcher Effects** to **Reduced**.

### Seasonal themes

At some times of year the launcher and the loading screen dress up. The sky and the ribbons change colour, and something drifts across them:

| Season | When | What you see |
|---|---|---|
| New Year | 31 December to 2 January | Fireworks over a gold and midnight blue sky |
| Valentine's Day | 8 to 14 February | Rising hearts over rose and plum |
| Easter | Palm Sunday to Easter Monday | Painted eggs and falling petals in pastel colours |
| Halloween | 15 to 31 October | Jack-o'-lanterns, and bats circling the moon |
| Christmas | 1 to 30 December | Falling snow under red, gold and green ribbons |

To turn this off, or to see a season at any time of year, use **Settings > Renderer > Seasonal Theme**. The choice shows the next time the launcher or a loading screen opens. On the desktop the date is taken in UTC, so a season can start or end a few hours off your own midnight.

## What's next

Click **New Project**, then follow [Your First Scene](/docs/r1-alpha9/getting-started/first-scene).
