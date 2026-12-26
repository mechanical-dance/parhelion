# Large projects

## Will Parhelion help with a repo that crashes other IDEs?

It depends on what is crashing.

- **The IDE itself** (a JVM-based IDE running out of heap, an editor's window
  or extension host dying): Parhelion avoids this. The editor is one native
  program that uses tens of megabytes, whatever the repo size.
- **rust-analyzer** (the language server other editors also use): Parhelion
  runs the same server, so it can hit the same limits. The settings below fix
  that. If the server does die, the editor keeps running. Highlighting, file search, text search and the syntax-based symbol list work without it, and `:lsp-restart` brings it back.

If your project has its own `rust-toolchain.toml`, rust-analyzer has to be
installed for that toolchain too (`rustup component add rust-analyzer`
inside the project), or it fails to start. See [Languages and
debugging](languages.md).

## Taming rust-analyzer

Put settings for one repo in `.helix/languages.toml` at its root, then run
`:workspace-trust` once and `:lsp-restart`. To apply them everywhere, put the
same block in `~/.config/parhelion/languages.toml` instead (see
[Configuration](configuration.md#where-things-are)).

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

Turning off proc macros entirely (`procMacro.enable = false`) also cuts
memory a lot, but anything they generate (serde derives, async-trait and so
on) becomes invisible to completion and go to definition. Use it as a last
resort.

See [rust-analyzer's own configuration
reference](https://rust-analyzer.github.io/book/configuration.html) for every
setting. Drop the `rust-analyzer.` prefix when you put one in
`languages.toml`.
