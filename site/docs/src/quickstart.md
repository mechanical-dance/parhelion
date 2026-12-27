# Quickstart

Parhelion is a code editor that runs in your terminal. This page takes you from installing it to editing, opening the panels and picking a theme. You don't need to have used a terminal editor before.

## 1. Install

You need git, a C compiler (Xcode Command Line Tools on macOS, `build-essential` or similar on Linux) and [rustup](https://rustup.rs).

```sh
git clone https://github.com/mechanical-dance/parhelion ~/code/parhelion
cd ~/code/parhelion
make
```

The first build takes a few minutes. `make` also installs the language servers, linters and debugger you don't have yet, and [lazygit](https://github.com/jesseduffield/lazygit) and [omp](https://omp.sh) for the Git and AI Chat panels. At the end it lists anything left to do, such as a folder to add to your PATH. [Installing](install.md) has the details.

**On a Mac, say yes when `make` offers to set up Parhelion's keys.** Without them, macOS and your terminal keep the function keys and most Cmd keys for themselves. Parhelion ships with a Hammerspoon script that hands them over while the editor has focus. We recommend it to everyone; [Mac keys with Hammerspoon](hammerspoon.md) explains it.

## 2. Open a project

```sh
cd /path/to/your/project
ph .
```

The project tree opens on the left. Language servers start on their own, and the status bar shows their progress. If the project has its own `.helix/` settings, Parhelion asks once whether to trust them.

To learn by doing, run `ph --tutor` in an empty folder. It is a text you edit as you read it: Parhelion's panels and AI chat first, then Helix's editing keys. Its exercises make files and a Git repository there; what you type into the tutorial itself isn't saved.

## 3. Edit

The same key does different things depending on the mode, shown in the bottom left corner.

- **Normal** (`NOR`): keys move, select and run commands. You start here.
- **Insert** (`INS`): keys type text. Press `i` to type before the cursor, `a` after it, `o` on a new line below.
- **Select** (`SEL`): press `v`, and moving grows the selection.

**Escape takes you back to normal mode.** When in doubt, press it.

You select first, then say what to do with it: `w` selects to the next word, and `d` deletes it.

| Keys | What it does |
|---|---|
| Arrow keys, or h j k l | Move |
| w / b | To the next word / back a word |
| g g / g e | Top / bottom of the file |
| x | Select the line (again for the next one too) |
| d / c | Delete the selection / replace it |
| y / p | Copy / paste |
| Space y / Space p | The same with the system clipboard |
| u / U | Undo / redo |
| / then n / N | Search, then the next / previous match |

To save, type `:w` and Enter. `:q` quits, `:wq` does both, and `:q!` quits and throws your changes away. The mouse works too.

Press Space, `g`, `m`, `[` or `]` in normal mode and a menu shows what can come next, so there is little to memorise.

## 4. Find your way around

| Keys | What it does |
|---|---|
| Space f | Find a file by name |
| Space / | Search text across the project |
| Space b | Switch between open files |
| g d / g r | Go to the definition / find references |
| Ctrl+O / Ctrl+I | Jump back / forward |
| Space k | Show the type and documentation at the cursor |
| Space a | Quick fixes and imports |
| Space r | Rename a symbol everywhere |
| ] d / [ d | Next / previous error or warning |
| **Space ?** | **Every command, with its keys** |

In any list, type to filter, press Enter to open and Escape to close.

## 5. Open the panels

| Key | Panel |
|---|---|
| F1 | [Files](files.md) |
| F2 | [Git](git.md), and Shift+F2 for the log |
| F3 | [Terminal](terminal.md) |
| F4 | [Problems](problems.md) |
| F5 | [AI Chat](ai-chat.md) |

A function key opens its panel and moves you into it. **Press the same key again to hide it**, or click in the editor to leave it open. Escape also goes back to the editor, except in Git, the terminal and the chat, where it belongs to the program inside.

Press Ctrl+Shift+arrows to resize the panel you are in, or drag its border. [Panels](panels.md) has the rest.

## 6. Pick a theme

Press Space then `t`. The editor previews each theme as you move through the list. Enter keeps it, and Escape goes back to the one you had. See [Themes](themes.md).

## Next

- [All keys](keys.md)
- [Your first chat with omp](ai-chat.md)
- [Languages and debugging](languages.md)
- [Large projects](large-projects.md), if yours is one
- [Troubleshooting](troubleshooting.md)
