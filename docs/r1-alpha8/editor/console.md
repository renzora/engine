# The Console

The Console shows the messages the editor and your game write as they run: what loaded, what was saved, warnings, errors, and anything your scripts log. When something does not work, look here first.

It is a tab in the bottom panel (`Ctrl+Space` opens the panel), and in the Scripting workspace it sits under the Hierarchy.

![The Console tab with the level pills and their counts along the top](/docs/r1-alpha8/images/console-panel.png)

## Reading messages

Each line has a level, shown by its colour:

| Level | Means |
|---|---|
| Info | Something happened, for your information |
| Success | Something finished as it should |
| Warn | Something looks wrong but the editor carried on |
| Error | Something failed |

A message that repeats straight after itself is folded into one line rather than filling the Console.

A long message is cut off at the panel's edge; click it to read the whole thing.

## Narrowing it down

Along the top of the Console:

| Control | What it does |
|---|---|
| Level pills | **Info**, **Success**, **Warn** and **Error**, each with a count. Click one to hide or show that level. |
| Filter messages | Show only lines containing what you type |
| Categories | Pick which sources to show. It reads **All categories** until you hide some; **Show all** brings them back. |
| Shown / total | How many lines pass your filters, out of how many there are |
| Copy | Copy what is shown to the clipboard |
| Clear | Empty the Console |
| Follow | Keep scrolling to the newest line as messages arrive |

## Details of one message

Click a line to open its details on the right:

- The full text, with a **Copy** button.
- A chip for each object the message mentions. Click a chip to select that object.
- How many times the message was seen, and the frame it arrived on.

Click the line again, or the **x**, to close the details.

## Messages from your game

While your game is playing, everything it logs, including your scripts' output, appears in the editor's Console under the **Runtime** category. When the game starts, the Console says it has connected. See [Playing your game](/docs/r1-alpha8/editor/play-mode).

## Commands

The bar at the bottom of the Console takes commands. Type `/` to see them:

| Command | What it does |
|---|---|
| `/clear` | Empty the Console |
| `/help` | List the commands |

While the suggestion list is open, `Tab` completes, `Up` and `Down` choose, and `Esc` closes it.

## How much it keeps

The Console keeps the most recent 100 messages by default. Change this with **Console Log Limit** under **Settings > Editor > General > Developer**.
