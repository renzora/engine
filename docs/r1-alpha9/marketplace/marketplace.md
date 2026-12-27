# The Marketplace

The Marketplace is Renzora's store for community-made assets: models, textures, materials, sounds and music, scripts, themes, fonts, particle effects, starter projects and plugins. You can browse it, try things out and install them into your project without leaving the editor. You can also sell or give away your own work there.

The same catalogue is on the website at [renzora.com/marketplace](https://renzora.com/marketplace).

![A shelf of 3D models on the Marketplace home page, ending in See all](/docs/r1-alpha9/images/marketplace-models.png)

## Opening the Marketplace

Click **Marketplace** (the storefront icon) in the editor's top bar, beside the settings gear. It opens over the whole window, because a grid of artwork wants the space. Press **Escape**, click outside it, or click the icon again to close it.

You can also get there from the **Assets** panel: **Import** ▸ **Search Marketplace…**.

## Signing in

You can browse and install free assets without an account. To buy, to see your library, or to publish, sign in to your renzora.com account: open the **☰** menu and choose **Sign In**. Once you are signed in, the Marketplace toolbar shows who you are and your balance.

Your account details (profile, email, password and so on) are under **Settings** ▸ **Account**.

## Finding assets

The Marketplace opens on a home page with a shelf per category. Click **See all** at the end of a shelf, or a category in the left column, to browse just that category; **All** clears it.

The toolbar narrows things down further:

| Control | Choices |
|---|---|
| **Search** | Type a name or keyword |
| **Sort** | Most Downloaded, Top Rated, Newest, Price: Low, Price: High |
| **Price** | Any price, Free, Up to $10, Up to $50, Up to $100 |
| **Rating** | Any rating, or a minimum number of stars |

Results come a page at a time; use **Prev** and **Next** at the bottom.

## Looking closer

Click a card to open its page. It shows a gallery of images (click one to see it full size), a description, the creator, the price and download count, star ratings and a comments thread. Depending on the kind of asset you can also:

- spin a **3D model** or animation around in a live preview,
- try a **material** or shader on a preview shape,
- **listen** to music and sound effects,
- watch a **video**.

When signed in you can rate an asset and post a comment from this page.

### Trying a theme on

Theme cards have a **Preview** button. It applies the theme to the editor right away without installing it, so you can see your real panels in the new colours. A banner at the top offers **Install Theme** to keep it, or **Stop** to go straight back to the theme you had.

## Installing an asset

1. Hover a card and press its button: **Get** for a free asset, or the price for a paid one. You can also use the button on the asset's page.
2. A window shows what is being installed and asks where to put it. The folder tree is your project's own folders, starting at the usual place for that kind of asset (see the table below). Pick any folder you like.
3. Press **Download**. The asset downloads in the background and a notice tells you where it landed.

| Kind of asset | Default folder |
|---|---|
| Models | `models/` |
| Textures | `textures/` |
| Materials | `materials/` |
| Shaders | `shaders/` |
| Audio, music, sound effects | `audio/` |
| Scripts | `scripts/` |
| Scenes | `scenes/` |
| Animations | `animations/` |
| Particle effects | `particles/` |
| Fonts | `fonts/` |
| UI | `ui/` |
| Themes | `themes/` |
| Anything else | `assets/` |

A paid asset you have not bought yet asks you to sign in or buy it first.

### Plugins

A plugin goes into the open project's `plugins/` folder, so it travels with the game and anyone who opens the project has it. Tick **Use in all projects** to install it beside the editor instead, for a tool you want everywhere. With no project open it always goes there. A plugin is prepared while you keep working and loads the **next time the editor starts**; the finished notice offers **Restart Editor**.

Plugins run as part of the editor with full access to it, so only install ones from creators you trust. For the same reason Renzora asks before it runs the plugins of a project it has not seen on your computer before.

You can also install plugins before opening a project, from the **Plugins** page of the [Project Launcher](/docs/r1-alpha9/getting-started/project-launcher), where the restart is right next to the install.

### Starter templates

A starter template is a whole project rather than a part of one. Use the **Templates** page of the [Project Launcher](/docs/r1-alpha9/getting-started/project-launcher): pick a template, pick a folder, and a new project is created there.

### Opening a listing from the website

On Windows and Linux, the download buttons on a renzora.com listing open that listing in your editor instead of downloading a file (your browser may ask first). If the editor is already running, the listing opens in that window. Nothing is installed until you press the install button yourself. On macOS the website downloads the file for now.

## Your Library

Everything you have bought is in the **Library** panel. Add it from the panel menu (it is under **Marketplace**). Each entry shows where it installs and has an **Install** button, so you can put an asset into another project or reinstall it later.

## Keeping plugins up to date

Shortly after the editor starts, it checks whether any of your installed plugins have a newer version. If some do, you get one notice, and the Marketplace's **Updates** row shows an amber count.

Open **Updates** to see those plugins as ordinary cards and press **Update** on each. As with any plugin, the new version loads at the next start. If an update needs a newer editor than yours, the button reads **Update editor** instead.

![The Marketplace's left column, with an amber count on the Updates row above the categories](/docs/r1-alpha9/images/marketplace-categories.png)

Plugin cards also show at a glance what you have: a green tick for installed and current, an amber arrow when an update is out.

The same update list also appears under **☰** ▸ **Help** ▸ **Check for Updates…**, in **Settings** ▸ **Plugins**, and on the export window's **Plugins** tab, so a stale plugin does not slip into a game you ship. To stop the notice at startup, turn off **Plugin Update Reminders** in **Settings** ▸ **Plugins**.

To remove an asset from a project, delete its files from the **Assets** panel like any other file.

## Your wallet

Prices in the editor are shown in US dollars. Purchases are paid from your renzora.com balance.

Open the **Wallet** panel (under **Community** in the panel menu) to see your balance and add funds. **Add funds** offers $5, $10, $25 and $50 packs; payment happens on a secure Stripe page that opens in your browser, so your card details never pass through the editor.

The Wallet panel is also where you can **Donate** to support Renzora's development, from your balance, optionally anonymously and with a message. Donors earn a badge (Bronze, Silver, Gold or Platinum by total given), and the top donors are listed.

Earnings from your own sales, withdrawals and your full transaction history are managed on the website, at [renzora.com](https://renzora.com).

## Publishing your own assets

Anyone with an account can publish. Open the Marketplace and press **Upload Asset** in the toolbar.

### Becoming a creator

The first time, you go through three short steps:

1. **Accept the creator agreement.** Read it, tick the box, and press **Accept & Continue**.
2. **Connect a payment account.** Press **Connect with Stripe** to link your bank, which you need to be paid for sales. You can press **Skip for now** and publish free assets in the meantime.
3. **Start Selling.**

### The publish form

The form has three sections:

| Section | What goes in it |
|---|---|
| **Your file** | The file buyers download (up to 2 GB), a **Cover Image** (1280 x 720 recommended), up to 10 **Screenshots**, an optional **Video Preview URL**, and for music, **Audio Previews** buyers can listen to |
| **Basics** | **Name**, **Category** (and any extra fields that category asks for), **Description**, **Price (USD)** (`0` for free), up to 5 **Tags**, **Minimum Engine Version**, **License**, and a box to say the asset was made with AI assistance |
| **Credit / Attribution** | If you are sharing someone else's work, the **Original Creator Name** and a link. An asset that credits another creator is published as free |

Press **Publish**. Your asset goes live at version 1.0.0, and a link lets you **View your item**. You earn 80% of each sale.

A plugin's source zip can be up to 200 MB. Each creator has 20 GB of storage across all their listings and releases; a file that is the same in several releases counts once.

To edit a listing, publish an update or see how it is selling, use your creator pages on [renzora.com](https://renzora.com).

## Getting help

Questions about a purchase, publishing, or the Marketplace in general: ask on the Renzora Discord, https://discord.gg/9UHUGUyDJv

## Going deeper

- [Publishing plugins](/docs/r1-alpha9/extending/publishing-plugins): preparing a plugin for the Marketplace.
- [Exporting your game](/docs/r1-alpha9/shipping/exporting): which installed plugins ship with your game.
