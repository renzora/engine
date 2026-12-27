# Playing Your Game

Press **Play** to try your game while you build it. It runs the real game, exactly as players will get it, without leaving the editor.

## Play and Stop

| To | Do |
|---|---|
| Start the game | Click **Play** in the top bar, or press `F5` |
| Stop it | Click **Stop**, press `F5` again, press `Esc`, or close the game window |

The caret beside **Play** offers three ways to run:

| Choice | What it does |
|---|---|
| Play Game | Start from the **boot scene**, the way a player would |
| Play Current Scene | Start from the scene you have open, handy for testing one level |
| Simulate | Run physics on your scene inside the editor, without starting the game |

You can also start any scene straight from the scene switcher: each scene has its own **Play this scene** button (see [Scenes](/docs/r1-alpha9/editor/hierarchy#scenes)).

## Before you press Play

**Your scene needs a camera.** The game shows the world through a camera, so Play is greyed out until the scene has one. Add one with **Add Entity**, or start from a starter scene, which always includes one. If a scene has several, right-click the one you want in the Hierarchy and choose **Camera > Set as Default Camera**.

**Play saves the open scene.** The game is a separate program that reads your scene from disk, so Play saves it first. This happens even with auto-save turned off.

**Scripts are compiled first.** If a Rust script has changed, Play waits for it. The status bar shows **Compiling** and the script's name while it works, or one name and a count when there are several. If a script has an error, it is listed in the Problems panel (see [Code Editor](/docs/r1-alpha9/editor/code-editor#problems)).

## Where the game appears

By default the game appears inside the editor, in the **Game** panel next to the Viewport.

![The top bar while the game runs, reading Playing with Restart and Stop](/docs/r1-alpha9/images/play-mode-bar.png)

While it runs:

- The other panels step aside so the game has the room. Your layout comes back exactly as it was when you stop.
- The top bar reads **Playing**, with **Restart** (start the game over) and **Stop**.
- Your mouse and keyboard go to the game while you click inside it.

To have the game open in a window of its own instead, turn off **Settings > Scripting > Embed Game in Editor**. Embedding is available on Windows; on other systems the game always opens in its own window.

While the game runs in its own window, the editor's viewport pauses and says **Paused while the game runs in its own window**, so the two are not fighting over your graphics card.

![The game running in its own window](/docs/r1-alpha9/images/play-game-window.jpg)

## Changes you make while playing

The game is a copy of your project, started from what is saved on disk. Editing the scene in the editor while the game runs does not change the running game; press **Restart** (or Stop and Play) to see your changes.

Anything the game does to its world, such as objects moving or being destroyed, never touches your scene.

## Simulate

**Simulate** runs physics on the scene you are editing, inside the editor, so you can watch things fall and settle without starting the whole game. Press **Stop** and every object goes back to where it was.

See [Physics](/docs/r1-alpha9/gameplay/physics).

## Messages from the game

Everything the game logs shows up in the editor's [Console](/docs/r1-alpha9/editor/console), under the **Runtime** category, so you can read your script's output while you play.

## Testing multiplayer

A game that uses multiplayer can start a server and extra players from Play. See [Multiplayer](/docs/r1-alpha9/gameplay/multiplayer).
