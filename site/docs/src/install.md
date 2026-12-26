# Installing

Parhelion runs on macOS and Linux and is built from source.

## What you need

- git
- A C compiler: Xcode Command Line Tools on macOS (`xcode-select --install`), `build-essential` or similar on Linux
- [rustup](https://rustup.rs)

## Install

```sh
git clone https://github.com/mechanical-dance/parhelion ~/code/parhelion
cd ~/code/parhelion
make
```

Keep the folder: the themes and grammars are read from it. The first build takes a few minutes. `make`:

- builds the editor, `ph`, into `~/.cargo/bin`;
- links `~/.config/parhelion/runtime` to the folder's `runtime/`;
- builds the syntax grammars;
- installs the [language servers, linters and debugger](languages.md) you don't have;
- installs [lazygit](https://github.com/jesseduffield/lazygit) (the Git panel) and [omp](https://omp.sh) (the AI Chat panel) if you don't have them;
- on macOS, offers to set up [Parhelion's keys](hammerspoon.md). It asks first. We recommend saying yes.

At the end it tells you if a folder has to be added to your PATH, and lists any tool it couldn't install. Nothing in that list stops the editor from working.

lazygit comes from Homebrew. Without Homebrew, it comes from lazygit's GitHub release, checked against its checksums, into `~/.local/bin`. omp comes from its own installer.

## Leave something out

| Command | |
|---|---|
| `make PANELS=no` | Don't install lazygit and omp |
| `make KEYS=no` | Don't ask about the Mac keys |

## Later

| Command | What it does |
|---|---|
| `make update` | Pull the latest Parhelion and install it |
| `make tools` | Install missing language servers, after installing Node or Go for example |
| `make panels` | Install lazygit and omp if they are missing |
| `make keys` | Set up the Mac keys |
| `make uninstall` | Remove `ph` and the runtime link |

## From Helix

Parhelion keeps its settings in `~/.config/parhelion`, in the same format. Copy your `config.toml` and `languages.toml` there to use them. Helix itself isn't touched, and both can be installed.

`ph` takes every flag and argument that `hx` does, such as `ph --health` and `ph file:12:3`.
