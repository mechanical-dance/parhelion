# Troubleshooting

| Command | Use |
|---|---|
| `:lsp-restart` | Restart the language server after a crash or a settings change |
| `:lsp-stop` | Stop it, and keep editing without it |
| `:log-open` | Open the editor's log, with the language server's errors |
| `ph -v .` | Start with more detail in the log (`-vv` for even more) |
| `ph --health <language>` | Check which tools Parhelion finds for a language |

The log lives at `~/.cache/parhelion/parhelion.log`.

## The Git panel won't start

lazygit isn't installed, or isn't on your PATH. Run `make panels` in the folder you cloned Parhelion into, then press F2 again.

## The AI Chat panel says "omp was not found"

omp isn't installed, or isn't on the PATH your login shell uses. Run `make panels`, then press F5 again.

## A function key or Cmd key does nothing

On a Mac, the system and the terminal keep them. Set up [Parhelion's keys](hammerspoon.md), which also has [its own checks](hammerspoon.md#if-a-key-does-nothing).

## "A little more room, please"

The window is smaller than 40 columns by 14 rows, and a panel doesn't fit. Make it bigger.

## rust-analyzer says "Unknown binary 'rust-analyzer'"

The project has its own Rust toolchain without it. See [Languages](languages.md#a-project-with-its-own-rust-toolchain).

## rust-analyzer runs out of memory on a large repo

See [Large projects](large-projects.md) for settings that cut its memory use,
roughly in order of how much they help.
