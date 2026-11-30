# Browsing & Installing Assets

Need a chair, a sound effect, or a ready-made script for your game? The Renzora marketplace is full of community-made assets, and you can drop the ones you own straight into your project.

## Two ways to browse

You can shop the same catalog in two places:

- **On the website** — visit [renzora.com/marketplace](/marketplace) to browse, preview, buy, and read reviews.
- **Inside the editor** — click the **storefront icon** in the top bar, just right of the gear. The marketplace opens over your work, so you can browse, preview, and install without leaving your project or giving up a panel to it.

The Assets panel's **Import** button has a **Search Marketplace…** row that opens the same thing — "I need a tree" is one question whether the answer is on your disk or in the store.

Press **Escape**, click outside it, or click the storefront icon again to close it. It's an overlay rather than a dock panel because browsing is somewhere you go and come back from: the grid wants the whole window, and you don't want it competing for space with the viewport it exists to fill.

### Opening a listing from the website in the editor

On Windows and Linux, with the editor installed, the **Download** and **Download plugin** buttons on a listing page open that listing in the editor instead of downloading a file. Your browser may ask first whether to open Renzora. Installing from the editor picks the right build of a plugin for your engine, which a downloaded file can't do.

- **With a project open**, the listing opens in the Marketplace.
- **In the launcher**, a plugin opens on the **Plugins** page, ready to install. Any other kind of asset waits until you open a project, because it installs into one.
- **With the editor already running**, the link goes to that window and brings it to the front. It doesn't start a second editor.

Each editor you start registers itself to open these links, so they go to whichever editor you started last. If the editor isn't installed, or doesn't answer within a second or two, the button downloads as usual. If the page says the listing opened in Renzora but nothing happened, use **Download it here** under the button. On macOS the buttons always download for now.

Links have the form `renzora://marketplace/<slug>`, where the slug is the last part of the listing's address on renzora.com. A link can only show a listing, so nothing is installed until you press **Install** yourself.

![The in-editor Marketplace: a left column with your account and categories, a search/sort toolbar, and a grid of asset cards each with a download button.](/assets/previews/marketplace.png)

> To install assets you own, sign in to your renzora.com account in the editor. The **left column** shows who you're signed in as and your **balance** (in credits: 10 credits = $1.00); signed out, it shows a **Sign In** button that opens the sign-in window. You can still look around the store while signed out — free assets install without an account, but paid downloads and your personal library need you signed in.

## The left column

Down the left side of the marketplace you'll find:

- Your **account** — "Signed in as …" and your current **balance** in credits, or a **Sign In** button when you're signed out.
- **Upload Asset** — a shortcut for publishing your own work (coming soon).
- **Updates**: the plugins you have installed that have a newer version published, with an amber count beside it when there are any. See [Plugin updates](#plugin-updates) below.
- The **category** list — click one to filter the grid; **All** clears the filter.

## Finding what you need

Both views give you the basics: a **search box**, the **categories** in the left column, and a **sort** dropdown (newest, most popular, or by price low/high).

The website adds a few more options when you want to narrow things down — filter by **price** (free or paid), **minimum star rating**, **license**, or a **tag**, and switch between grid and list views.

Categories aren't fixed — the list is set by Renzora and can grow over time, so check back as new types of assets appear.

## Previewing a theme live

For **theme** assets, each card has a **Preview** button. Click it and Renzora downloads the theme and applies it to the editor right away — no install, no commitment — so you can see your panels, colors, and accents in the real UI. A banner across the top of the tab shows what you're previewing with two choices: **Install Theme** to keep it (this opens the normal install prompt) or **Stop** to snap straight back to the theme you had.

## Buying an asset

Purchases are paid from your renzora.com balance, which you top up from the [Wallet page](/wallet). Prices on the website are in US dollars; the editor shows the same prices in credits (10 credits = $1.00). See [Wallet & Payments](./credits) for the details.

On an asset's page, the button changes to match your situation:

- **Free asset** → **Download for Free**
- **Paid asset** → enter a promo code (if you have one) and **Buy for $X**
- **Already owned** → **Download** and **Show in Library**

Buying adds the asset to your **Library** so you can install it any time. If your balance is too low, add funds first.

## Where assets land in your project

When you install an asset, Renzora puts its files in the right folder for you. A few common examples:

| Asset type | Goes into |
|---|---|
| 3D models | `models/` |
| Textures | `textures/` |
| Audio (music, SFX) | `audio/` |
| Scripts | `scripts/` |
| Scenes | `scenes/` |
| UI themes | `themes/` |

Anything that doesn't match a known type lands in a general `assets/` folder. You don't have to memorize this — the editor sorts it out automatically.

## Installing into your project

### Straight from a card (easiest)

Every asset card has a **Get** (free) or **Buy** (paid) button. Click it and Renzora opens an **install prompt** that works like installing a plugin from file — it shows you what's being installed and asks **where to put it**:

1. Pick a destination from the **folder tree**, which mirrors your project's own folders. It defaults to the conventional folder for that asset type (see the table above), but you can drop the files anywhere — for example into a specific subfolder of `models/`.
2. Read the short note (Renzora only downloads and writes files into the folder you choose — only install assets from sources you trust).
3. Click **Download & Install**.

The asset downloads in the background and a notice confirms where it landed. A paid asset you're not signed in for sends you to the sign-in window first.

### Plugins: from the dashboard, before you open a project

A plugin is the one category that does not install into a project. It extracts into the engine's own `plugins/` directory and is compiled straight away, while you carry on working, then loaded at **startup**. So installing one from inside the editor always ends with "it loads when the editor restarts", and the restart goes straight into the editor with nothing left to build.

The splash [dashboard](/docs/r1-alpha8/getting-started/dashboard) has a **Plugins** page for exactly that: search the plugin listings, install, and press **Restart now**. Free plugins install without an account; a paid one needs you signed in, which the page offers. Installing from the Marketplace panel inside the editor still works and puts the files in the same place — the dashboard just puts the restart next to the install.

### Starter templates: the category that *is* a project

Every other category is a **part** of a project and installs into the one you
have open. **Starter Templates** are the exception: a starter is a whole project,
so it lands in a folder you choose and is a project from that moment — openable,
in your recents, indistinguishable from one you made yourself. There is no
install location for them and nothing cached on your machine.

The natural place to use one is therefore the dashboard, before any project is
open: its [Templates](/docs/r1-alpha8/getting-started/dashboard#templates) page
browses this category and creates the project for you.

Publishing one is the easy half: a starter is just a project folder. Zip it —
`project.toml`, `scenes/`, and whatever assets and scripts go with them — and
whatever settings your project had are the settings someone else's copy starts
with. The download refuses a folder that already contains a `project.toml`, so
it can never land on top of existing work.

### From your Library

1. Open the **My Library** panel. It lists everything you own and shows which folder each asset installs into.
2. Click **Install** on the asset you want.

If a new asset doesn't show up right away, reopen (or rescan) your project so the editor notices the new files.

### Manually

Prefer to do it by hand? You can:

1. Click **Download** on the [website Library](/library) or the asset's page. Multi-file assets offer a single **Download All (.zip)**.
2. Unzip and drop the files into the matching project folder (see the table above).
3. Reload your project so it picks up the new files.

## Previewing before you buy

On the website, click any asset card to open its page, where you can see images, play audio, and watch video. For 3D models, materials, textures, and particle effects, a **Live Preview (BETA)** renders the asset right in your browser so you can spin it around before deciding. Each page also shows the star rating, downloads, tags, and the publish/updated dates.

## What a card says you already have

Hovering a card shows its action button, and that button knows whether you have the asset already. For plugins, which are the one category the editor tracks by identity rather than by files in your project, there are three answers:

| Card | Button | Corner badge |
|---|---|---|
| Not installed | **Get** / **Install** in green, or the price in gold | none |
| Installed and current | **Installed**, grey, and does nothing | a green tick |
| Installed, newer version published | **Update**, amber | an amber arrow |

The badge is drawn on the artwork and does *not* hide when the cursor leaves, so you can tell at a glance which of a shelf of plugins you already have.

If the newer version needs a newer editor than the one you're running, the pill reads **Update editor** and opens the software updater instead, because installing the plugin would only fetch the release you already have.

## Plugin updates

Shortly after the editor starts it asks the marketplace what has been published for the plugins you have installed. If anything is out of date you get a single toast saying so, and the sidebar's **Updates** row picks up an amber count.

Clicking **Updates** shows those plugins as ordinary cards, so updating one is the same install you did the first time: click **Update**, choose the destination, and it replaces the version on disk. As with any plugin install, the new code loads at the **next** startup: the version you are running is mapped into the editor and cannot be withdrawn, so the old copy is set aside and cleaned up on the next launch. The install notice offers **Restart Editor** when you are ready.

The same list appears in three other places, so you can act on it wherever you happen to notice it:

- **Help ▸ Check for Updates**: under the engine's own versions, because "am I up to date?" is one question. An update waiting on a newer editor is fixed by the thing directly above it.
- **Settings ▸ Editor ▸ Plugins**: an amber line above the plugin grid, and an amber badge on each stale plugin's card.
- **Export ▸ Plugins**: an export ships the plugin directory exactly as it sits on disk, so this is the last chance to notice before a stale one is baked into a build you hand to players.

To stop the editor volunteering the news, turn off **Settings ▸ Editor ▸ Plugins ▸ Plugin Update Reminders**. That silences the startup toast only; all four views still answer when you open them, because opening them is asking.

## Updating and removing

- **Update**: for a plugin, use the **Updates** view above. For anything else, click **Install** again to re-download the latest version into your project.
- **Remove** — delete the installed files from your project folder.

## Rating and reviews

If you're signed in, own the asset (or it's free), and aren't the creator, you can leave a review on its page:

1. Pick **1–5 stars** with the star picker.
2. Optionally add a title and a few words, then **Submit Review**.

There's also a quick star widget for a rating-only vote, plus a **Comments** thread for questions and discussion.

## Related

- [Publishing Assets](./publishing) — list and sell your own work.
- [Wallet & Payments](./credits) — your balance, pricing and payouts.
