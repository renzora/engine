# Platforms

Renzora games run on Windows, Linux, macOS and the web today. This page says what you need to export to each one, and what to expect when you get there. For the export window itself, see [Exporting your game](/docs/r1-alpha9/shipping/exporting).

![The export window's + menu, listing every platform](/docs/r1-alpha9/images/export-add-preset.png)

## At a glance

| Platform | Ready to ship | What you get |
|---|---|---|
| **Windows (x64)** | Yes | A `.exe` |
| **Windows (ARM64)** | Yes | A `.exe` for ARM laptops |
| **Linux (x64)** | Yes | A program, or a single `.AppImage` |
| **Linux (ARM64)** | Yes | The same, for ARM boards and desktops |
| **macOS (x64)** | Yes | A `.app` for Intel Macs |
| **macOS (ARM64)** | Yes | A `.app` for Apple Silicon Macs |
| **Web (WASM)** | Yes | A `.zip` with an `index.html` you upload to a web server |
| **Android**, **iOS** | Experimental | No ready-made template is published; see [Mobile](#mobile) |
| **Fire TV**, **Apple TV** | No | Listed, but nothing can be built for them yet |

## What each build needs

It depends on two things: the packaging mode, and whether the platform is the one you are sitting at.

| You want | Lean build (for release) | Quick modes (for testing) |
|---|---|---|
| **The platform you are on** | Nothing extra. Rust is installed for you if missing | Nothing extra |
| **Another desktop platform** | **Docker**, running | The runtime template for that platform (one click: **Download**) |
| **The web** | Nothing extra. The web tools are fetched for you if missing | The web template (one click: **Download**) |

Why Docker? Building a Mac program on Windows, for example, needs Apple's linker and libraries, which only exist in a prepared container. The editor talks to Docker for you; it only needs to be installed and started. If it is not, the **Before you export** list says so and offers **Install Docker**.

Runtime templates come from the engine's releases on GitHub and are stored in your user folder, one set per engine version, so every export reuses them.

## Windows

- A Lean build is a single `.exe` with no libraries beside it. On x64 it does not need the Visual C++ runtime installed either.
- Only a Lean build can give the `.exe` file your own icon; the quick modes show the engine's icon in File Explorer (your icon still shows on the game window).
- **Compress binary with UPX** works for Windows (x64) if you have UPX installed.

## Linux

- Turn on **Wrap as an AppImage** to get one file players can download and run. Without the `appimagetool` program, you get the runnable folder instead.
- A Lean build made on your own Linux machine needs at least the version of the system C library (glibc) that your machine has. If that is newer than what the editor's own releases need, the export log warns you, because the game may not start on older distributions.
- **Compress binary with UPX** works for Linux (x64).

## macOS

- **Wrap as a .app bundle** is on by default, and you want it: a bare program opens a terminal window and has no icon.
- Apple Silicon refuses to run unsigned programs, so every Mac export is signed as its last step. Without an Apple developer account this is a free local signature: the game runs on your Mac and on Macs it reaches by USB stick or a store client, but a copy downloaded in a browser has to be opened once with right-click, **Open**.
- With an Apple Developer ID, set `RENZORA_CODESIGN_IDENTITY` before starting the editor to sign with it, and add `RENZORA_NOTARY_KEY`, `RENZORA_NOTARY_KEY_ID` and `RENZORA_NOTARY_ISSUER` to notarize, which lets the game open with a normal double-click anywhere.
- Signing needs a Mac. A Mac game exported from Windows or Linux is not signed, and the export log says so.
- To send a `.app` to someone, compress it with Finder (or `ditto -c -k --keepParent`). Some other zip tools drop the signature.

## Web

- The export is a `.zip` holding the game, its assets and an `index.html`. Unzip it onto any web server and open the page.
- The game runs on WebGPU, so players need a browser that supports it.
- **Lean recompile** is the mode to ship: the prebuilt template makes every player download the whole engine. It is also the only web mode that can include plugins.
- A Lean web build fetches three tools the first time: the web target for Rust, `wasm-bindgen`, and `binaryen`. If `binaryen` cannot be downloaded, the export still works but the game is larger.
- Opening `index.html` straight from your disk usually does not work; browsers want it served from a web server.

## Mobile

Android and iOS appear in the export window, but no ready-made runtime template is published for them, so their presets read **No template yet**. If you have a template (an `.apk` for Android, a zipped `.app` for iOS), use **Install from file...** and the export packs your game into it:

- **Android** produces an `.apk`, signed with a debug key the editor makes for you. That is enough to install on your own device; a store release needs your own key.
- **iOS** produces an `.ipa`. Signing and submitting it is done with Apple's tools on a Mac.

To try your project on your own Android phone, you need no template: see [Playing on an Android device](/docs/r1-alpha9/editor/play-mode#playing-on-an-android-device).

How to build those templates is covered in [Export templates](/docs/r1-alpha9/packaging/export-templates).

## Dedicated servers

On desktop platforms, **Include dedicated server** on the Output tab adds a server to the export: a `server.rpak` with the visual assets left out, and a `server.bat` or `server.sh` that starts the same game program as a server. See [Multiplayer](/docs/r1-alpha9/gameplay/multiplayer).

## Going deeper

- [Cross-compiling](/docs/r1-alpha9/setup/cross-compiling): the Docker toolchains behind other-platform builds.
- [Export templates](/docs/r1-alpha9/packaging/export-templates): where templates come from and how to make your own.
- [Export system](/docs/r1-alpha9/packaging/export-system): how an export is put together.
