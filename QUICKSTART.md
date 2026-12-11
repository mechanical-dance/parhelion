# Parhelion quickstart

(Also as a web page: [QUICKSTART.html](./QUICKSTART.html).)

Parhelion is a fork of the [Helix](https://helix-editor.com) editor. It runs in a
terminal, edits with Helix's keys, and gets Rust smarts (go to definition,
references, rename, diagnostics) from rust-analyzer. This guide gets you from
nothing to browsing and debugging a large Rust repository.

## Will it help with a repo that crashes other IDEs?

It depends on what is crashing.

- **The IDE itself** (RustRover's JVM running out of heap, VS Code's window or
  extension host dying): Parhelion avoids this. The editor is one native
  program that uses tens of megabytes, whatever the repo size.
- **rust-analyzer** (the language server VS Code, Zed and Neovim also use):
  Parhelion runs the same server, so it can hit the same limits. The settings in
  [Taming rust-analyzer](#taming-rust-analyzer-on-a-big-repo) are what fix that.
  If the server does die, the editor keeps running: highlighting, file search,
  text search and the syntax-based symbol list all work without it, and
  `:lsp-restart` brings it back.

## 1. Install

You need git, a C compiler (Xcode Command Line Tools on macOS, `build-essential`
or similar on Linux) and [rustup](https://rustup.rs).

```sh
git clone https://github.com/mechanical-dance/parhelion ~/code/parhelion
cd ~/code/parhelion
make
```

The repo pins its own Rust version, and rustup downloads it on the first build.
The build takes a few minutes. It installs one binary, `ph`, into
`~/.cargo/bin`, which accepts every Helix flag (`ph --help`). It also links
`~/.config/helix/runtime` to the checkout, where the IDE panels and grammars
live. At the end, `make` tells you if `~/.cargo/bin` isn't on your PATH, or if
the optional tools are missing: [lazygit](https://github.com/jesseduffield/lazygit)
for the Git panel and [omp](https://omp.sh) for the AI Chat panel.

If you already use Helix, your `~/.config/helix` works as is. If it has its own
`runtime` folder, `make` leaves it alone and tells you to move it aside.

To update later, run `make update` in the same folder.

## 2. Add rust-analyzer

```sh
rustup component add rust-analyzer
ph --health rust
```

`--health rust` should show rust-analyzer as found.

If your project has its own `rust-toolchain.toml`, rust-analyzer has to be
installed for that toolchain too, or it fails with "Unknown binary
'rust-analyzer'". Run this inside the project:

```sh
rustup component add rust-analyzer
```

rustup picks the project's toolchain from there. You can also add
`"rust-analyzer"` to the `components` list in that file.

## 3. Open the project

```sh
cd /path/to/your/repo
ph .
```

The first time you open a repo, Parhelion asks whether to trust it. Trusting
allows the project's own `.helix/` settings to load. rust-analyzer starts either
way. On a big workspace, indexing takes a while, and the spinner in the status
bar shows progress. You can browse in the meantime.

New to Helix's keys? Run `ph --tutor` (about 15 minutes). Helix selects first,
then acts: `w` selects a word, then `d` deletes it. Press `:` for commands,
`:w` to save, and `:q` to quit.

## 4. Find your way around

Space means the space bar, pressed in normal mode (press Escape to get there).

| Keys | What it does |
|---|---|
| Space f | Find a file by name |
| Space / | Search text across the repo (ripgrep-style) |
| Space s | Symbols in this file |
| Space S | Symbols across the workspace |
| g d | Go to definition |
| g r | Find references |
| g i | Go to implementations |
| g y | Go to type definition |
| Ctrl-o / Ctrl-i | Jump back / forward |
| Space k | Show type and docs under the cursor |
| Space a | Code actions (quick fixes, imports) |
| Space r | Rename a symbol everywhere |
| ] d / [ d | Next / previous error or warning |
| Space d / Space D | Problems in this file / the whole workspace |

In any picker, type to filter, use the arrow keys to move, press Enter to open,
and Escape to close.

The IDE panels are on the function keys, in normal and insert mode. Each key
opens its panel, moves to it, or hides it.

| Key | Panel |
|---|---|
| F1 | Project tree |
| F2 | Git (lazygit) |
| Shift+F2 | Git log |
| F3 | Terminal |
| F4 | Problems: errors and warnings in open files |
| F5 | AI Chat (omp) |
| Ctrl+Shift+arrows | Make the panel bigger or smaller |

On a Mac keyboard the function keys may need the fn key held down.

## Taming rust-analyzer on a big repo

Put settings for one repo in `.helix/languages.toml` at its root, then run
`:workspace-trust` once and `:lsp-restart`. To apply them everywhere, put the
same block in `~/.config/helix/languages.toml` instead.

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

### When something goes wrong

| Command | Use |
|---|---|
| `:lsp-restart` | Restart rust-analyzer after a crash or a settings change |
| `:lsp-stop` | Stop it, and keep editing without it |
| `:log-open` | Open the editor's log, with rust-analyzer's errors |
| `ph -v .` | Start with more detail in the log (`-vv` for even more) |
| `ph --health rust` | Check which binaries Parhelion finds |

The log lives at `~/.cache/helix/helix.log`.

## 5. Debugging (optional)

Parhelion speaks the Debug Adapter Protocol and uses `lldb-dap` for Rust.

**macOS** (it comes with the Xcode Command Line Tools, but not on your PATH):

```sh
mkdir -p ~/.local/bin && ln -sfn "$(xcrun -f lldb-dap)" ~/.local/bin/lldb-dap
```

Make sure `~/.local/bin` is on your PATH.

**Linux:** install your distribution's LLDB package (version 18 or newer). If
the binary is named with a version, like `lldb-dap-18`, link it as `lldb-dap`
somewhere on your PATH.

`ph --health rust` should now show the debug adapter as found.

**Show Rust values readably.** Without this, a `Vec` or `String` shows up as raw
pointers. Write a small init file that loads Rust's own LLDB formatters:

```sh
mkdir -p ~/.config/lldb
echo "command script import \"$(rustc --print sysroot)/lib/rustlib/etc/lldb_lookup.py\"" > ~/.config/lldb/rust-init
```

Then add this to `~/.config/helix/languages.toml`:

```toml
[[language]]
name = "rust"

[language.debugger]
name = "lldb-dap"
transport = "stdio"
command = "lldb-dap"

[[language.debugger.templates]]
name = "binary"
request = "launch"
completion = [ { name = "binary", completion = "filename" } ]
args = { program = "{0}", initCommands = [ "command source ~/.config/lldb/rust-init" ] }

[[language.debugger.templates]]
name = "attach"
request = "attach"
completion = [ "pid" ]
args = { pid = "{0}", initCommands = [ "command source ~/.config/lldb/rust-init" ] }
```

Rerun the `echo` line when you change Rust versions.

**Use it:**

1. `cargo build`
2. Move to a line and press Space G b to set a breakpoint.
3. `:debug-start binary target/debug/<your-binary>`
4. When it stops, press Space G v to see the variables, or run
   `:debug-eval <expression>`.
5. Space G then c continues, n steps over, i steps in, o steps out, and
   t ends the session.

The Space G menu stays open until you press Escape, and it ignores other keys
while it is open, so press Escape before typing a `:` command.

## More

- [Helix documentation](https://docs.helix-editor.com/): Parhelion's editing,
  keys and config work as described there.
- [rust-analyzer configuration](https://rust-analyzer.github.io/book/configuration.html):
  every setting. Drop the `rust-analyzer.` prefix when you put one in
  `languages.toml`.
- The IDE panels come with the editor. To start without them, run
  `PARHELION_IDE=0 ph`.
