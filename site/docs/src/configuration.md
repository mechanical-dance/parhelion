# Configuration

Settings are in `~/.config/parhelion/config.toml` and `languages.toml`, in Helix's format. A project's own `.helix/` folder works too, once you trust it. This page covers what Parhelion adds; [Helix's documentation](https://docs.helix-editor.com/configuration.html) has everything else.

`:config-open` opens the file, and `:config-reload` applies your changes.

## Change a key

```toml
[keys.normal]
Cmd-g = ":git-commit"
F6 = "terminal_panel"

[keys.insert]
Cmd-g = ["normal_mode", ":git-commit"]
```

Space `?` shows the names of all commands. [Remapping](https://docs.helix-editor.com/remapping.html) in Helix's documentation has the full format. If your terminal keeps the key for itself, also add it to the [Hammerspoon keys](hammerspoon.md#your-own-keys).

## Settings Parhelion adds

| Setting | Default | |
|---|---|---|
| `outro` under `[editor]` | `true` | Play a short animation when you quit |
| `hide-git-ignored` under `[editor.file-tree]` | `false` | Leave out what Git ignores in the Files panel |

## Different defaults

These are Helix's settings with another default. Your `config.toml` wins.

```toml
[editor]
line-number = "relative"
cursorline = true
color-modes = true
gutters = ["spacer", "diagnostics", "line-numbers", "spacer", "diff"]
kitty-keyboard-protocol = "enabled"

[editor.cursor-shape]
insert = "bar"

[editor.statusline]
left = ["mode", "git-branch", "git-changes", "problems", "language-server"]
right = ["selections", "position", "position-percentage", "file-type", "file-encoding"]
```

## Theme keys

A theme can set these for the panels. Without them, Parhelion works them out from the theme's other colors.

| Key | Colors |
|---|---|
| `ph.soft`, `ph.faint` | Quieter text |
| `ph.mark` | Marks in the gutter |
| `ph.bar`, `ph.float` | Backgrounds of bars and floating windows |
| `ph.edge`, `ph.shadow` | Borders and shadows |
| `ph.ring.0` to `ph.ring.5` | The light around the panel that has focus |

[parhelion-glory](https://github.com/mechanical-dance/parhelion/blob/main/runtime/themes/parhelion-glory.toml) is an example.

## Where things are

| What | Where |
|---|---|
| Settings and your own themes | `~/.config/parhelion/` |
| Your Mac keys | `~/.config/parhelion/hammerspoon.lua` |
| Panel layouts and the last theme | `~/.local/share/parhelion/` |
| Log | `~/.cache/parhelion/parhelion.log` |

`XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_CACHE_HOME` move them.
