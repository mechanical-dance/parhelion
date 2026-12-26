# Mac keys with Hammerspoon

**Recommended for everyone on macOS.** Two things get in the way of an editor in a Mac terminal:

- The top row changes the brightness and the volume, so F1 to F12 need fn.
- The terminal keeps most Cmd keys for itself: Cmd+T opens a tab, Cmd+W closes one.

Parhelion ships with a script for [Hammerspoon](https://www.hammerspoon.org), a free app that can redirect keys. While Parhelion has focus, F1 to F12 work without fn, and the Cmd keys below go to Parhelion. In every other app, and in the rest of your terminal, nothing changes.

## Set it up

`make` offers it when you install. To do it now, in the folder you cloned Parhelion into:

```sh
make keys
```

It asks first. Then it:

- installs Hammerspoon with Homebrew, if you don't have it;
- adds one line to `~/.hammerspoon/init.lua`, which keeps everything already in there;
- puts a file for your own keys at `~/.config/parhelion/hammerspoon.lua`.

Two steps are left for you:

1. Allow Hammerspoon in System Settings > Privacy & Security > Accessibility.
2. Choose **Reload Config** in Hammerspoon's menu bar menu.

Restart `ph` if it was running. If `~/.hammerspoon/init.lua` is a link, to a dotfiles folder for example, `make keys` leaves it alone and shows you the line to add.

To install Parhelion without the question, use `make KEYS=no`.

## The keys it sends

| Key | In Parhelion |
|---|---|
| Top row | F1 to F12 |
| Cmd+S / Cmd+W | Save / close the file |
| Cmd+F | Find in the file |
| Cmd+K / Cmd+Shift+K / Cmd+T | Commit / push / pull |
| Cmd+Shift+A | Find Action |
| Cmd+/ | Comment the line |
| Cmd+D | Duplicate the line. In the terminal: split to the right |
| Cmd+Shift+D | In the terminal: split below |
| Cmd+Shift+T | New terminal |
| Cmd+Option+L | Reformat |
| Option+Shift+Up / Down | Move the line |
| Cmd+- / Cmd+= | Fold / expand the block. With Shift: all of them |
| Cmd+[ / Cmd+] | Previous / next file, or terminal split |
| Cmd+Shift+[ / Cmd+Shift+] | Previous / next panel |

Cmd+1 to Cmd+9 still switch your terminal's tabs. What Parhelion does with a key is set in its own [configuration](configuration.md).

## Your own keys

Edit `~/.config/parhelion/hammerspoon.lua`, then reload Hammerspoon. Updating Parhelion never touches this file. On the left is what you press, on the right what Parhelion gets:

```lua
return {
  keys = {
    ["cmd 1"] = "f1",           -- Files on Cmd+1
    ["ctrl alt g"] = "cmd k",   -- commit on Ctrl+Option+G
    ["cmd t"] = false,          -- keep Cmd+T for a new terminal tab
  },
  top_row = true,               -- false keeps the media keys
}
```

The modifiers are `ctrl`, `cmd`, `alt` and `shift`. A key is a character, `up`, `down`, `left`, `right`, or `f1` to `f12`. `false` gives a key back to the terminal.

## Which terminals

Any terminal app on macOS: Parhelion itself tells the script which app it runs in and when it has focus.

Inside [Zellij](https://zellij.dev) the script asks Zellij instead. It knows Ghostty, kitty, iTerm2, WezTerm, Alacritty, Terminal and Warp. For another app, add its bundle ID to `terminals` in your file:

```lua
terminals = { "com.example.terminal" },
```

`osascript -e 'id of app "Name"'` prints the ID.

## If a key does nothing

- Check that Hammerspoon is running and allowed under Accessibility.
- Reload Hammerspoon after changing your file. It shows a message if the file has a mistake.
- Set `fkeys.debug = true` in the Hammerspoon console and press the key: the console shows what macOS sent.

## Turn it off

Remove the line that ends in `contrib/hammerspoon/init.lua")` from `~/.hammerspoon/init.lua` and reload. You don't need any of these keys: Space `?` lists every command, and every panel has a command too.
