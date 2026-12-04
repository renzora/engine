# Installation

Download Renzora, unzip it, run it. There is no installer.

## What you need

| | |
|---|---|
| Windows | Windows 10 or 11, 64-bit (x64 or ARM64) |
| macOS | macOS 11 Big Sur or newer, Apple Silicon or Intel |
| Linux | x86_64 or ARM64, glibc 2.28 or newer (Ubuntu 20.04, Debian 10, Fedora 29 and later), Wayland or X11. See [Installing on Linux](/docs/r1-alpha8/getting-started/linux). |
| Graphics | A GPU with Vulkan, Metal or DirectX 12 drivers |
| Internet | Needed once to install Rust (about 400 MB), which compiles your scripts. See [below](#rust). |

## Download

Get the build for your computer from [renzora.com/download](https://renzora.com/download), or from the [releases page on GitHub](https://github.com/renzora/engine/releases). Each release has one zip per platform, named after it: `windows-x64.zip`, `macos-arm64.zip`, `linux-x64.zip` and so on.

**Windows.** Extract the zip anywhere you like and run `renzora.exe`.

**macOS.** Extract the zip and drag **Renzora Engine** into your Applications folder. Releases are signed and notarized by Apple, so it opens with a normal double-click.

**Linux.** Extract the zip, make the `.AppImage` inside it executable, and run it:

```sh
chmod +x Renzora*.AppImage
./Renzora*.AppImage
```

On most desktops that is all. [Installing on Linux](/docs/r1-alpha8/getting-started/linux) covers each distro, NixOS, the Steam Deck, and what to do if it does not start.

## The first launch

The first time you start Renzora after installing or updating, it has a little setting up to do: it unpacks the tools it uses to compile scripts and plugins, then restarts itself. This takes a few seconds and only happens once per version.

Then you land on the [Project Launcher](/docs/r1-alpha8/getting-started/project-launcher).

## Rust

Your game's scripts are written in Rust and compiled on your own computer, and so are plugins from the Marketplace. That needs the Rust compiler.

If it is not installed, the launcher shows a strip across the top saying so, with an **Install Rust** button. Press it and Renzora installs the exact version it needs from rust-lang.org. It takes a few minutes, and you can keep using Renzora while it runs. The strip turns green when it is done, and disappears on its own the next time you start.

If you skip it, nothing breaks until a project actually has a script to compile. At that point the editor asks again.

Already have Rust installed through rustup? Renzora uses it and only adds the version it needs.

## Keeping it up to date

Renzora checks for a newer version when it starts. When one is waiting, a chip appears in the top bar and **Help > Check for Updates** names the version instead.

Open **Help > Check for Updates** (or the **Updates** page in the launcher) to see the **Software Update** dialog. It walks you through **Download**, then **Install & Restart**. The download is checked against its published checksum before anything is touched, and if something goes wrong while files are being replaced, your existing install is put back.

| Option | What it does |
|---|---|
| Channel | **Auto** follows what you are running, **Stable** offers releases only, **Nightly** offers daily builds. |
| Install to | Where the update goes. Starts as the folder Renzora is running from, which is almost always right. |
| Skip This Version | Stops the top bar nagging about this version. The next one asks again. |

Nightly builds need **Dev Mode** turned on (there is a switch under the channel picker). They carry the newest fixes and the newest bugs, so use one if you want to try something that just landed, and do not ship a game on one.

If any of your installed plugins have newer versions, the dialog lists them too, with an **Update plugins** button.

## What's next

- [The Project Launcher](/docs/r1-alpha8/getting-started/project-launcher): make or open a project.
- [Your First Scene](/docs/r1-alpha8/getting-started/first-scene): build something.
