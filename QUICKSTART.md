# Parhelion quickstart

(Also as a [web page](https://mechanical-dance.github.io/parhelion/QUICKSTART.html).)

Parhelion is a code editor that runs in your terminal. It is a fork of
[Helix](https://helix-editor.com): it edits with Helix's keys and adds a project
tree, Git, a terminal, a problems list and an AI chat as panels around the
editor. It understands your code (go to definition, find references, rename,
errors as you type) through language servers, which `make` installs for you.

You don't need to have used a terminal editor before. This guide covers
installing, the keys you need on day one, and where to go next.

## 1. Install

You need git, a C compiler (Xcode Command Line Tools on macOS, `build-essential`
or similar on Linux) and [rustup](https://rustup.rs).

```sh
git clone https://github.com/mechanical-dance/parhelion ~/code/parhelion
cd ~/code/parhelion
make
```

The first build takes a few minutes. `make`:

- builds the editor, `ph`, into `~/.cargo/bin`;
- links `~/.config/parhelion/runtime` to the checkout, where the themes and
  syntax grammars live;
- installs the language servers, linters and debugger you don't have yet, for
  Rust, Python, TypeScript and JavaScript, Go (if Go is installed), C and C++,
  Bash, YAML, JSON, HTML, CSS, TOML and Markdown;
- asks before installing [lazygit](https://github.com/jesseduffield/lazygit)
  (the Git panel, with Homebrew) and [omp](https://omp.sh) (the AI Chat panel,
  with its own installer). Answer no and everything else still works.

At the end it tells you what's left to do, such as adding `~/.cargo/bin` or
`~/.local/bin` to your PATH, and lists any tool it couldn't install.

| Command | What it does |
|---|---|
| `make update` | Pull the latest Parhelion and reinstall |
| `make tools` | Install missing language servers again (after installing Node or Go, say) |
| `make panels` | Ask about lazygit and omp again |
| `make uninstall` | Remove `ph` and the runtime link |

Already use Helix? Parhelion keeps its own settings in `~/.config/parhelion`.
Copy your `config.toml` and `languages.toml` there to use them here too.

## 2. Open a project

```sh
cd /path/to/your/project
ph .
```

The project tree opens on the left. Language servers start on
their own, and the status bar shows their progress. If the project has its own
`.helix/` settings, Parhelion asks once whether to trust them.

To learn the editing keys hands-on, run `ph --tutor`. It is Helix's tutor: a
text you edit as you read it. It isn't saved, so nothing you break there matters.

## 3. The basics

### Modes

The same key does different things depending on the mode, which the bottom
left corner shows.

- **Normal** (`NOR`): keys move, select and run commands. You start here.
- **Insert** (`INS`): keys type text. Press `i` to type before the cursor, `a`
  after it, `o` on a new line below.
- **Select** (`SEL`): press `v`, and moving grows the selection.

**Escape always takes you back to normal mode.** When in doubt, press it.

### Save and quit

Press `:` to type a command, then Enter.

| Command | What it does |
|---|---|
| `:w` | Save |
| `:q` | Quit, panels and all (refuses if there are unsaved changes) |
| `:wq` | Save and quit |
| `:q!` | Quit and throw the changes away |

### Move around

The arrow keys, Page Up and Page Down, and the mouse (click and scroll) all
work. Once you're comfortable, these keep your hands on the keyboard:

| Keys | Move |
|---|---|
| h j k l | Left, down, up, right |
| w / b / e | Next word, back a word, end of the word |
| g g / g e | Top / bottom of the file |
| g h / g l | Start / end of the line |
| Ctrl-d / Ctrl-u | Half a page down / up |
| g w | Labels appear on every word: type one to jump there |

### Select, then act

You select first, then say what to do with it: `w` selects to the next word,
then `d` deletes it. `x` selects the line, then `d` deletes the line.

| Keys | What it does |
|---|---|
| x | Select the line (press again to add the next one) |
| % | Select the whole file |
| d | Delete the selection |
| c | Delete the selection and type in its place |
| y / p | Copy / paste after (P pastes before) |
| Space y / Space p | Copy to / paste from the system clipboard |
| u / U | Undo / redo |
| / then n / N | Search the file, then next / previous match |
| * | Search for what's selected |

### Many cursors at once

| Keys | What it does |
|---|---|
| C | Add a cursor on the line below |
| s | Type a pattern: every match inside the selection gets a cursor |
| , | Back to one cursor |

For example, select a few lines with `x x x`, press `s`, type a word and
Enter, then `c` to change every match at once.

### Menus that show you the keys

Press Space, `g`, `m`, `[` or `]` in normal mode and a menu pops up listing
what comes next. You don't have to memorise them: press the first key and read.

- **Space**: files, search, symbols, problems, code actions, clipboard, debugging
- **g**: go to (definition, references, top, bottom, line start and end)
- **m**: matching brackets and surrounding text (`m s (` wraps the selection in parentheses)
- **[ and ]**: previous and next (error, function, change)

## 4. Find your way around a codebase

| Keys | What it does |
|---|---|
| Space f | Find a file by name |
| Space / | Search text across the project |
| Space b | Switch between open files |
| Space s / Space S | Symbols in this file / the whole project |
| g d | Go to definition |
| g r | Find references |
| g i / g y | Go to implementation / type definition |
| Ctrl-o / Ctrl-i | Jump back / forward |
| Space k | Show the type and docs under the cursor |
| Space a | Code actions (quick fixes, imports) |
| Space r | Rename a symbol everywhere |
| z a / z M / z R | Fold or expand the block / fold all / expand all |
| ] d / [ d | Next / previous error or warning |
| Space d / Space D | Problems in this file / the whole project |

In any picker (the pop-up lists), type to filter, use the arrow keys to move,
press Enter to open and Escape to close.

## 5. The panels

The panels are on the function keys, in normal and insert mode. On a Mac
keyboard you may need to hold fn.

| Key | Panel |
|---|---|
| F1 | Project tree |
| F2 | Git (lazygit) |
| Shift+F2 | Git log |
| F3 | Terminal |
| F4 | Problems: errors and warnings in open files |
| F5 | AI Chat (omp) |
| Ctrl+Shift+arrows | Make the focused panel bigger or smaller |

A function key opens its panel and moves you into it. To get back to your code,
**press the same function key again** (it hides the panel) or **click in the
editor**. Escape does it too, except in Git, the terminal and the chat, where it
goes to the program inside. Drag a panel's border to resize it.

In the tree, Enter opens a file or opens and closes a folder, `n` then `f`
makes a new file, `r` renames, and `O` opens a menu with the rest. In Problems,
`p` switches between the open files and the whole project.

**Every command:** Space then `?` lists all commands with their keys. Type to
search.

**Folding:** a small `▾` beside a line number marks a block that can fold. Click
it, or press `z` then `a`.

**Markdown:** Space then `m` shows the file as it reads.

**Git:** `:git-commit` opens a commit message with the changed files ticked;
`:w` commits, `:bc` cancels. `:git-push` and `:git-pull` talk to the
remote. `:git-pr` opens a pull request filled in from the branch's commits:
`:w` pushes and creates it with GitHub's [gh](https://cli.github.com) (run
`gh auth login` once first).

**AI Chat:** the first time, press F5 and type `/login` to sign omp in (or set
an API key such as `ANTHROPIC_API_KEY`). Or run a model locally (Ollama, LM
Studio, oMLX): omp finds it with no sign-in, `/model` picks which model the chat
uses, and your code never leaves your computer. Parhelion lets it see your file, cursor
and selection, read your open files including unsaved edits, edit them in place
(`u` undoes), open a file at a line to show you something, and read the
Problems list.

**Cmd keys on macOS** (Cmd+S save, Cmd+/ comment, Cmd+D duplicate the line,
Cmd+Shift+A Find Action and so on) need a terminal that passes Cmd to programs,
such as kitty or Ghostty. Inside Zellij, the [Hammerspoon script](./contrib/hammerspoon/init.lua)
in this repo passes them on. You never need them: Space `?` has every command.

## 6. Themes

Parhelion starts with its own `parhelion-glory` theme, and over 200 others come
with it. Press Space then `t` for the list: each one previews as you land on it.
Enter keeps it, also for the next time you start.

You can also set one in `~/.config/parhelion/config.toml`:

```toml
theme = "catppuccin_mocha"
```

Quitting plays a short outro in the theme's colors. To turn it off:

```toml
[editor]
outro = false
```

## 7. Languages

`make` installs language servers for the common languages. To see what
Parhelion finds for a language, and what's missing:

```sh
ph --health rust
ph --health python
```

If something shows as missing, install what `make` said it needs (Node.js for
the TypeScript and web servers, Go for gopls), then run `make tools`.

## 8. Debugging

`make` sets up `lldb-dap` for Rust, C and C++, along with Rust's own
formatters, so a `Vec` or `String` shows its contents rather than raw pointers.

1. Build your program (for Rust, `cargo build`).
2. Move to a line and press Space G b to set a breakpoint.
3. `:debug-start binary target/debug/<your-binary>`
4. When it stops, press Space G v to see the variables, or run
   `:debug-eval <expression>`.
5. Space G then c continues, n steps over, i steps in, o steps out, and t ends
   the session.

The Space G menu stays open until you press Escape, so press Escape before
typing a `:` command.

Changed Rust versions? Run `make tools` again to point the formatters at the
new one.

## A big Rust repo

### Will it help with a repo that crashes other IDEs?

It depends on what is crashing.

- **The IDE itself** (RustRover's JVM running out of heap, VS Code's window or
  extension host dying): Parhelion avoids this. The editor is one native
  program that uses tens of megabytes, whatever the repo size.
- **rust-analyzer** (the language server VS Code, Zed and Neovim also use):
  Parhelion runs the same server, so it can hit the same limits. The settings
  below fix that. If the server does die, the editor keeps running:
  highlighting, file search, text search and the syntax-based symbol list all
  work without it, and `:lsp-restart` brings it back.

If your project has its own `rust-toolchain.toml`, rust-analyzer has to be
installed for that toolchain too, or it fails with "Unknown binary
'rust-analyzer'". Run `rustup component add rust-analyzer` inside the project.

### Taming rust-analyzer

Put settings for one repo in `.helix/languages.toml` at its root, then run
`:workspace-trust` once and `:lsp-restart`. To apply them everywhere, put the
same block in `~/.config/parhelion/languages.toml` instead.

Start with these:

```toml
[language-server.rust-analyzer.config]
# Separate build dir, so rust-analyzer and your own cargo builds don't wait on each other.
cargo.targetDir = true
# On save, check only the crate you are in, not the whole workspace.
check.workspace = false
# Fewer threads while indexing the first time: lower peak memory.
cachePriming.numThreads = 2
```

If it still runs out of memory or crashes, try these, roughly in order of
impact:

```toml
[language-server.rust-analyzer.config]
# Load only the crates you are working on instead of the whole workspace.
# This is the biggest lever on a huge workspace.
linkedProjects = ["crates/server/Cargo.toml", "crates/core/Cargo.toml"]

# Skip directories rust-analyzer doesn't need (vendored code, generated code).
files.exclude = ["vendor", "third_party"]

# Turn off the save-time cargo check entirely. Run cargo check yourself.
checkOnSave = false

# Skip cache warm-up altogether. The first lookups are slower instead.
cachePriming.enable = false

# Don't expand one expensive proc macro (example: a crate's huge derive).
procMacro.ignored = { some_crate = ["HeavyDerive"] }
```

Both blocks start with the same header. If you use both, keep one header and
put all the settings under it. The crate and directory names in the second
block are examples: use your own.

Turning off proc macros (`procMacro.enable = false`) also cuts memory a lot,
but anything they generate (serde derives, async-trait and so on) becomes
invisible to completion and go to definition. Use it as a last resort.

## When something goes wrong

| Command | Use |
|---|---|
| `:lsp-restart` | Restart the language server after a crash or a settings change |
| `:lsp-stop` | Stop it, and keep editing without it |
| `:log-open` | Open the editor's log, with the language server's errors |
| `ph -v .` | Start with more detail in the log (`-vv` for even more) |
| `ph --health <language>` | Check which tools Parhelion finds |

The log lives at `~/.cache/parhelion/parhelion.log`.

## More

- [Helix documentation](https://docs.helix-editor.com/): Parhelion's editing,
  keys and config work as described there.
- [rust-analyzer configuration](https://rust-analyzer.github.io/book/configuration.html):
  every setting. Drop the `rust-analyzer.` prefix when you put one in
  `languages.toml`.
