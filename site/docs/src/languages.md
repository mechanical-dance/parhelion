# Languages and debugging

`make` installs language servers, linters and a debugger for these, and skips what you already have:

| Language | Tools | |
|---|---|---|
| Rust | rust-analyzer | |
| Python | ty, ruff | |
| TypeScript, JavaScript, JSON, HTML, CSS, YAML, Bash | A language server each | Need Node.js |
| Go | gopls | Needs Go |
| C, C++ | clangd | |
| TOML, Markdown | taplo, marksman | |
| Debugging Rust, C and C++ | lldb-dap | On Linux, install your distribution's `lldb`, version 18 or newer |

After installing Node.js or Go, run `make tools` to add theirs.

To see what Parhelion finds for a language:

```sh
ph --health rust
```

Helix's documentation says [how to add another language](https://docs.helix-editor.com/languages.html).

## A project with its own Rust toolchain

If the project has a `rust-toolchain.toml`, that toolchain needs rust-analyzer too. Run this inside the project:

```sh
rustup component add rust-analyzer
```

On a large workspace, see [Large projects](large-projects.md).

## Debugging

1. Build your program, with `cargo build` for Rust.
2. Move to a line and press Space `G` `b` to set a breakpoint.
3. Type `:debug-start binary target/debug/your-program`.
4. When it stops, Space `G` `v` shows the variables. `:debug-eval` followed by an expression shows its value.

The Space `G` menu also has `c` to continue, `n` to step over, `i` to step in, `o` to step out and `t` to end. It stays open until you press Escape, so press Escape before typing a `:` command.
