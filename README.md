# Parhelion

An opinionated fork of [Helix](https://github.com/helix-editor/helix) that
turns it into a terminal IDE. Same modal editing, same tree-sitter and LSP
core, plus the things you miss after leaving a graphical IDE: tool-window panels, an
embedded terminal, git, a problems list, a project tree, and an AI chat that
can see and edit what you have open.

It is built on [mattwparas's Steel plugin branch](https://github.com/mattwparas/helix),
so most of the IDE is written in Scheme on top of the editor rather than
patched into it. The fork carries the editor-side changes that layer needs.


## What you get

**Panels**

- A bottom panel and a right panel, each with tabs. The bottom one runs the
  full width of the screen; the right one sits above it, beside the editor.
- Function keys open, focus and hide tabs: F1 file tree, F2 Git (lazygit),
  Shift+F2 Log, F3 Terminal, F4 Problems, F5 AI Chat.
- Cmd+Shift+] and Cmd+Shift+[ move focus round the tree, the editor and the
  panels. The focused panel's title bar lights up in the accent colour.
- Resize with Ctrl+Shift+arrows or by dragging a border. Sizes are remembered
  between sessions.

**A real terminal in the editor**

- Panel tabs are proper terminal sessions (a pty and a VT parser built into
  the editor), so lazygit, a shell, or any TUI runs inside the editor, with
  scrollback and bracketed paste.

**AI Chat with editor tools**

- F5 runs an agent harness (omp) in the right panel. It gets tools to read the editor's
  state, read and edit open buffers (each edit is one undo step), save, open
  files, list diagnostics, and show, hide and resize the panels.
- Edits made by the agent's own file tools are reloaded into open buffers.
- Any model omp supports: sign in with `/login` (Anthropic, OpenAI and others),
  or run one locally with Ollama, LM Studio or llama.cpp, which omp finds on its
  own.

**Git**

- lazygit in a tab, a Log tab with the branch graph and commit details, commit
  and PR buffers, push, pull, blame, and branch and change count in the status
  bar.

**Project tree**

- A file tree on the left with icons, folding, a context menu (new, rename,
  delete, copy path, reveal, open in terminal) and mouse support. It remembers
  its width and reopens with the rest of the session.

**Problems**

- Diagnostics of every open file, grouped by file. Enter jumps to the line.

**Mappable Keybinds**

- Cmd+Shift+A Find Action, Cmd+/ comment, Cmd+D duplicate line,
  Alt+Shift+Up/Down move line, Cmd+Alt+L reformat, Cmd+S save,
  Cmd+W close, Cmd+F find, Cmd+K commit. They work in insert mode too.
  Terminals don't pass Cmd keys, so [a Hammerspoon script](./contrib/hammerspoon/init.lua) turns them into kitty
  keyboard-protocol escapes while the editor has focus.
- Window resize commands (Ctrl-w r, then h/j/k/l).

## Building

New here? [QUICKSTART.md](./QUICKSTART.md) (also as a [web page](https://mechanical-dance.github.io/parhelion/QUICKSTART.html)) covers install, the editing basics, the panels, themes, debugging and
rust-analyzer on a large repo. No editor experience needed.


From the repo root, run:

```sh
make
```

That builds and installs `ph` into `~/.cargo/bin` and links
`~/.config/helix/runtime` to this checkout's `runtime/`, where the IDE layer,
grammars and queries live. It also fetches and builds the grammars, installs
the language servers, linters and debugger you're missing (`make tools` on its
own), and asks before installing lazygit and omp (`make panels`). It tells you
if `~/.cargo/bin` is not on your PATH. `make update` pulls and rebuilds;
`make uninstall` removes `ph` and the link.

`ph` takes every Helix flag and argument unchanged (`ph --health`, `ph -c file`,
`ph file:12:3`, and so on). Link `hx` to it if you want the old name:
`ln -sf ph ~/.cargo/bin/hx`. Set `PARHELION_IDE=0` to start without the IDE.

The Git tab runs [lazygit](https://github.com/jesseduffield/lazygit) and the AI
Chat tab runs [omp](https://omp.sh); everything else works without them.

## Upstream

Parhelion tracks [mattwparas/helix](https://github.com/mattwparas/helix)
(Helix plus Steel), which tracks
[helix-editor/helix](https://github.com/helix-editor/helix). For the editing
model, keymap and language support, the
[Helix documentation](https://docs.helix-editor.com/) applies as written. For
the plugin API see [STEEL.md](./STEEL.md).

Licensed under the MPL-2.0, as Helix is. See [LICENSE](./LICENSE).
