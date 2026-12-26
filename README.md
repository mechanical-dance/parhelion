# Parhelion

An opinionated fork of [Helix](https://github.com/helix-editor/helix) that
turns it into a terminal IDE. Same modal editing, same tree-sitter and LSP
core, plus the things you miss after leaving a graphical IDE: tool-window panels, an
embedded terminal, git, a problems list, a project tree, and an AI chat that
can see and edit what you have open.

It is built directly on Helix, in Rust. Until December 2026 it was built on
the Steel plugin branch; that version is in
[parhelion-steel](https://github.com/mechanical-dance/parhelion-steel).

## What you get

**Panels**

- Files on the left, AI Chat on the right, and Git, Log, Terminal and Problems
  below.
- Function keys open, focus and hide them: F1 Files, F2 Git (lazygit),
  Shift+F2 Log, F3 Terminal, F4 Problems, F5 AI Chat.
- Cmd+Shift+] and Cmd+Shift+[ move between the panels and the editor. A halo
  lights the lines around the panel that has focus.
- Resize with Ctrl+Shift+arrows or by dragging a border. What was open and how
  big it was is remembered for each project.

**A real terminal in the editor**

- A shell, lazygit or any other terminal program runs inside the editor.
- Several terminals by name (`:term <command>`, Cmd+Shift+T), and splits with
  Zellij's keys: Cmd+D to the right, Cmd+Shift+D below.

**AI Chat with editor tools**

- F5 runs an agent harness (omp) in the right panel. It gets tools to read the
  editor's state, read and edit open buffers (each edit is one undo step), save,
  open files, list diagnostics, and show, hide and resize the panels.
- Any model omp supports: sign in with `/login` (Anthropic, OpenAI and others),
  or run one locally (Ollama, LM Studio, oMLX), which omp finds on its own.

**Git**

- lazygit, a log with the branch graph and commit details, commit and pull
  request buffers, push, pull, blame, and the branch and change count in the
  status bar.

**Files**

- Every file on disk, with icons, Git's state and problems beside the names, a
  context menu (new, rename, delete, copy path, reveal, open in terminal) and
  mouse support.

**Problems**

- Diagnostics of the open files or, with `p`, the whole project. Enter jumps to
  the line, and `a` shows the fixes for it.

**In the code**

- Folding, from the syntax tree or the indentation. A small mark beside the line
  number shows what can fold; click it, or use `z a`, Cmd+- and Cmd+=.
- A Markdown viewer (Space m) and a theme list with previews (Space t).

**Keys**

- Helix's keys work as they do in Helix. On top of them: Cmd+Shift+A Find Action,
  Cmd+/ comment, Cmd+D duplicate line, Alt+Shift+Up/Down move line, Cmd+Alt+L
  reformat, Cmd+S save, Cmd+W close, Cmd+F find, Cmd+K commit, Cmd+Shift+K push,
  Cmd+T pull, Cmd+[ and Cmd+] switch files. They work in insert mode too.
- Zellij doesn't pass Cmd keys on, so [a Hammerspoon script](./contrib/hammerspoon/init.lua)
  writes them into the editor's pane while it has focus.

## Building

New here? [QUICKSTART.md](./QUICKSTART.md) (also as a [web page](https://mechanical-dance.github.io/parhelion/QUICKSTART.html)) covers install, the editing basics, the panels, themes, debugging and
rust-analyzer on a large repo. No editor experience needed.


From the repo root, run:

```sh
make
```

That builds and installs `ph` into `~/.cargo/bin` and links
`~/.config/parhelion/runtime` to this checkout's `runtime/`, where the themes,
grammars and queries live. It also fetches and builds the grammars, installs
the language servers, linters and debugger you're missing (`make tools` on its
own), and asks before installing lazygit and omp (`make panels`). It tells you
if `~/.cargo/bin` is not on your PATH. `make update` pulls and rebuilds;
`make uninstall` removes `ph` and the link.

`ph` takes every Helix flag and argument unchanged (`ph --health`, `ph -c file`,
`ph file:12:3`, and so on). Link `hx` to it if you want the old name:
`ln -sf ph ~/.cargo/bin/hx`.

The Git panel runs [lazygit](https://github.com/jesseduffield/lazygit) and the AI
Chat panel runs [omp](https://omp.sh); everything else works without them.

Settings live in `~/.config/parhelion/` (`config.toml`, `languages.toml`,
`themes/`), in the same format as Helix's. A project's own `.helix/` folder works
as it does in Helix.

## Upstream

Parhelion tracks [helix-editor/helix](https://github.com/helix-editor/helix).
Its own code is in `helix-term/src/ide/`; changes to Helix's files are marked
`// ph:`. For the editing model, keymap and language support, the
[Helix documentation](https://docs.helix-editor.com/) applies as written.

Licensed under the MPL-2.0, as Helix is. See [LICENSE](./LICENSE).
