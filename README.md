# Parhelion

A terminal IDE built on [Helix](https://helix-editor.com). It has Helix's modal editing, syntax trees and language servers, and puts a file tree, Git, a terminal, a problems list and an AI chat around the code.

**[Website](https://mechanical-dance.github.io/parhelion/)** · **[Quickstart](https://mechanical-dance.github.io/parhelion/docs/quickstart.html)** · **[Documentation](https://mechanical-dance.github.io/parhelion/docs/)** · **[Keys](https://mechanical-dance.github.io/parhelion/docs/keys.html)**

![Opening files, panels and the terminal in Parhelion](site/media/tour.webp)

## Install

You need git, a C compiler and [rustup](https://rustup.rs), on macOS or Linux.

```sh
git clone https://github.com/mechanical-dance/parhelion ~/code/parhelion
cd ~/code/parhelion
make
```

`make` builds the editor, `ph`, and installs what it works with if you don't have it: language servers, linters, a debugger, [lazygit](https://github.com/jesseduffield/lazygit) and [omp](https://omp.sh). [Installing](https://mechanical-dance.github.io/parhelion/docs/install.html) has the details and the opt-outs.

Then open a project with `ph .`, or learn the keys with `ph --tutor`.

### On a Mac, set up the keys

macOS keeps the function keys, and most terminals keep the Cmd keys. Parhelion ships with a [Hammerspoon](https://www.hammerspoon.org) script that hands them over while the editor has focus, in any terminal. **We recommend it to everyone on macOS.** `make` offers it, or run:

```sh
make keys
```

You can change every key in one small file. [Mac keys with Hammerspoon](https://mechanical-dance.github.io/parhelion/docs/hammerspoon.html)

## What it does

### Panels

F1 Files, F2 Git, F3 Terminal, F4 Problems, F5 AI Chat. The same key opens a panel and hides it. Drag a border or press Ctrl+Shift+arrows to resize. Each project remembers its layout.

![Resizing panels and terminal splits](site/media/resize.webp)

### A real terminal

Run your shell, tests or any terminal program beside the code. Cmd+D splits it to the right, Cmd+Shift+D below.

![Running tests and splitting the terminal](site/media/terminal.webp)

### Themes

Space `t` lists over 200 themes and previews each one as you move.

![Previewing themes](site/media/themes.webp)

### Git

lazygit on F2, a log with the branch graph on Shift+F2, and commit messages and pull requests written in the editor.

![lazygit in the Git panel](site/media/git.png)

### And

- **Problems:** errors and warnings for the open files or the whole project, with fixes.
- **AI chat:** omp can see your open files and problems, and edit in place where `u` undoes it. Use a hosted model or one on your computer. [omp quickstart](https://mechanical-dance.github.io/parhelion/docs/ai-chat.html)
- **Folding**, a **Markdown viewer** and **Find Action**, which searches everything Parhelion can do.

## Helix

Parhelion follows [helix-editor/helix](https://github.com/helix-editor/helix). Helix's keys, themes and settings work, and its [documentation](https://docs.helix-editor.com/) applies. Settings are in `~/.config/parhelion`, so both can be installed.

Parhelion's own code is in `helix-term/src/ide/`; changes in Helix's files are marked `// ph:`. The website and its documentation are in [site](./site).

Licensed under the MPL-2.0, as Helix is. See [LICENSE](./LICENSE).
