# Themes

Press Space then `t`. Parhelion previews each theme as you move through the list. Type to filter it. Enter keeps the theme, for next time too, and Escape goes back to the one you had.

![Moving through the theme list while the editor previews each theme](../media/themes.webp)

Parhelion starts with its own theme, `parhelion-glory`. To always start with a certain one, set it in `~/.config/parhelion/config.toml`. It then wins over what you pick in the list:

```toml
theme = "catppuccin_mocha"
```

A terminal without true color gets Helix's `base16_default`.

## Make your own

Put a theme in `~/.config/parhelion/themes/`. The format is [Helix's](https://docs.helix-editor.com/themes.html), and Helix themes work as they are: Parhelion works out the colors of its panels from them. To set those yourself, use the [theme keys Parhelion adds](configuration.md#theme-keys).
