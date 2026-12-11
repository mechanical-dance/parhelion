# Parhelion

An opinionated fork of [Helix](https://github.com/helix-editor/helix) that
turns it into a terminal IDE. Same modal editing, same tree-sitter and LSP
core, plus the things you miss after leaving IntelliJ: tool-window panels, an
embedded terminal, git, a problems list, a project tree, and an AI chat that
can see and edit what you have open.

It is built on [mattwparas's Steel plugin branch](https://github.com/mattwparas/helix),
so most of the IDE is written in Scheme on top of the editor rather than
patched into it. The fork carries the editor-side changes that layer needs.

The name: a parhelion is a sun dog, the bright spot that appears beside the
sun when light bends through ice crystals. A helix, refracted.

## What you get

**Panels, like IntelliJ tool windows**

- A bottom panel and a right panel, each with tabs. The bottom one runs the
  full width of the screen; the right one sits above it, beside the editor.
- Function keys open, focus and hide tabs: F1 file tree, F2 Git (lazygit),
  Shift+F2 Log, F3 Terminal, F4 Problems, F5 AI Chat.
- Cmd+Shift+] and Cmd+Shift+[ move focus round the tree, the editor and the
  panels. The focused panel's title bar lights up in the accent colour.
- Resize with Ctrl+Shift+arrows or by dragging a border. Sizes are remembered
  between sessions.

**A real terminal in the editor**

- Panel tabs are proper terminal sessions (a pty and a VT parser in a native
  Steel library), so lazygit, a shell, or any TUI runs inside the editor, with
  scrollback and bracketed paste.

**AI Chat with editor tools**

- F5 runs an agent (omp) in the right panel. It gets tools to read the editor's
  state, read and edit open buffers (each edit is one undo step), save, open
  files, list diagnostics, and show, hide and resize the panels.
- Edits made by the agent's own file tools are reloaded into open buffers.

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

**IntelliJ keys**

- Cmd+Shift+A Find Action, Cmd+/ comment, Cmd+D duplicate line,
  Alt+Shift+Up/Down move line, Cmd+Alt+L reformat, Cmd+S save,
  Cmd+W close, Cmd+F find, Cmd+K commit. They work in insert mode too.
  Terminals don't pass Cmd keys, so a Hammerspoon script turns them into kitty
  keyboard-protocol escapes while the editor has focus.

**Smaller things**

- A status bar that runs as one left-aligned line with a divider between parts.
- The commandline row doubles as the border above the bottom panel.
- Window resize commands (Ctrl-w r, then h/j/k/l).

## Where things live

This repository is the editor. The IDE layer (the Steel cogs, the terminal
library, the theme and keymap) lives in my config repository, not here, and is
installed into `~/.config/helix`. The config directory, the `helix-*` crate
names and the runtime layout are unchanged from Helix, so upstream merges stay
cheap and existing Helix config works as is.

Editor-side changes in this fork, on top of the Steel branch:

| Change | Why |
|---|---|
| `editor-document-diagnostics`, `editor-set-view-gutters!` | The Problems tab; a tree without line numbers |
| `editor-document-reset-modified!` | The tree never shows `[+]` |
| `editor-document-replace!` | The AI chat edits a buffer that is not focused, as one undo step |
| `editor-view-ensure-cursor-in-view!` | Scroll a view back to its cursor from Scheme |
| Commandline row as a border | No blank row between the editor and the bottom panel |
| `statusline.divider` | The one-line status bar |
| Window resize commands | Ported from upstream PR #14559 |
| Split layout kept inside its container | A wide panel can no longer push a window off screen and crash the render |
| Steel engine lock counts its callers | Two overlapping script calls could leave the editor frozen at full CPU |

## Building

New here? [QUICKSTART.md](./QUICKSTART.md) (also as [HTML](./QUICKSTART.html)) covers install, rust-analyzer on a large repo, and debugging.


```sh
cargo install --path helix-term --locked --features steel
```

That installs `ph`. It takes every Helix flag and argument unchanged
(`ph --health`, `ph -c file`, `ph file:12:3`, and so on). Link `hx` to it if
you want the old name: `ln -sf ph ~/.cargo/bin/hx`. Then fetch and build the
grammars with `ph --grammar fetch && ph --grammar build`, and point
`~/.config/helix/runtime` at this checkout's `runtime/`.

## Upstream

Parhelion tracks [mattwparas/helix](https://github.com/mattwparas/helix)
(Helix plus Steel), which tracks
[helix-editor/helix](https://github.com/helix-editor/helix). For the editing
model, keymap and language support, the
[Helix documentation](https://docs.helix-editor.com/) applies as written. For
the plugin API see [STEEL.md](./STEEL.md).

Licensed under the MPL-2.0, as Helix is. See [LICENSE](./LICENSE).
