# Getting Help

Stuck? Here is where to look, roughly in the order worth trying.

## Ask on Discord

The Renzora Discord is the quickest way to an answer: **[discord.gg/9UHUGUyDJv](https://discord.gg/9UHUGUyDJv)**. Ask a question, share a screenshot of what you are seeing, or show off what you are making. The people who build the engine are there too.

You can also reach it from the editor through **Menu > Help > Discord**, and from the strip along the bottom of the launcher.

## Check the Console

Most problems leave a message. Open the **Console** tab in the bottom panel (`Ctrl+Space` if the bottom panel is hidden).

![The Console tab with its level pills along the top](/docs/r1-alpha8/images/console-panel.png)

- Errors are red and warnings are yellow. The pills along the top (**Info**, **Success**, **Warn**, **Error**) show how many of each there are; click one to hide or show that kind.
- The **Filter messages** box narrows the list to lines containing what you type.
- Click a line to see the whole message on the right, with its own **Copy** button.
- The copy button in the toolbar copies everything currently shown. Paste that into Discord or a bug report rather than retyping it.
- **Follow** jumps back to the newest message after you scroll up.

If a script fails to compile, the compiler's error appears here, naming the file and line.

The Console keeps the most recent 100 messages. If you need more history, raise **Console Log Limit** in **Settings > General**.

## Read the docs

**Menu > Help > Documentation** opens these docs in your browser, at [renzora.com/docs](https://renzora.com/docs).

The docs are written for one version of Renzora at a time. The version picker on the docs site lets you switch: **r1-alpha8** is current, and older versions are kept as archives. If something here does not match what you see, check that the docs version matches your editor. **Menu > Help > About Renzora Engine** shows which version you are running.

The docs have two tracks. These **Making Games** pages cover using the editor. The **Engine Development** pages, further down the docs sidebar, go into how the engine works inside.

## Report a bug

Bugs are tracked on GitHub, at **[github.com/renzora/engine/issues](https://github.com/renzora/engine/issues)**. Click **New issue** and choose **Bug Report**; the form asks for everything that helps:

- **What happened**, and what you expected instead.
- **Steps to reproduce it**, as short as you can make them.
- **Your system**: operating system and graphics card.
- **Your Renzora version**, from **Menu > Help > About Renzora Engine**. On a nightly build this includes the date, which tells us exactly which build you have.
- **Console output**: copy it from the Console as above.

If the editor crashed, attach the crash report too. The editor writes it to `.renzora/crashes/last_crash.txt` in your home folder. A game you exported writes `crash.log` next to its executable instead.

Not sure whether it is a bug or something you are doing wrong? Ask on Discord first. Ideas for new features are welcome too: choose **Feature Request** instead.

**Menu > Help > GitHub** opens the engine's GitHub page.

## Watch

The Renzora YouTube channel has videos of the engine in action: **Menu > Help > YouTube**, or [youtube.com/@renzoragame](https://youtube.com/@renzoragame).
