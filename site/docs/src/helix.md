# Parhelion and Helix

Parhelion is a fork of [Helix](https://github.com/helix-editor/helix) and follows it. Its own code is in `helix-term/src/ide/`, and changes in Helix's files are marked `// ph:`.

## The same

- Modes, movement, selections, multiple cursors and every other Helix key
- `config.toml`, `languages.toml`, themes and `.helix/` folders
- Languages, language servers and debugging
- Command-line flags

The [Helix documentation](https://docs.helix-editor.com/) applies to all of it.

## Added

- [Panels](panels.md) for files, Git, a terminal, problems and an AI chat
- [Folding](editing.md#folding), a [Markdown viewer](markdown.md) and a [theme list with previews](themes.md)
- [Keys](keys.md) on Cmd, Option+Shift and the function keys
- [Commands](commands.md) for Git, terminals and problems

## Different

- The program is `ph`, and its settings are in `~/.config/parhelion`. Helix can stay installed beside it.
- A few [settings have other defaults](configuration.md#different-defaults).
