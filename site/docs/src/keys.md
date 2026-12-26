# Keys

Space `?` lists every command with its key, in the editor. This page has the keys Parhelion adds; all of Helix's keys work too, and are in [its documentation](https://docs.helix-editor.com/keymap.html).

On a Mac, the function keys and Cmd keys work in every terminal once you set up [Parhelion's keys](hammerspoon.md). Without them, use fn with the function keys and a terminal that passes Cmd on, such as kitty or Ghostty. On Linux, Cmd is the Super key and Option is Alt.

To change a key, see [Configuration](configuration.md#change-a-key).

## Everywhere (Normal, Select and Insert)

| Key | Command |
|---|---|
| F1 | Files panel |
| F2 | Git panel |
| Shift+F2 | Log panel |
| F3 | Terminal panel |
| F4 | Problems panel |
| F5 | AI Chat panel |
| Cmd+Shift+] | Next panel |
| Cmd+Shift+[ | Previous panel |
| Ctrl+Shift+Left/Right/Up/Down | Resize the focused panel |
| Cmd+] | Next file |
| Cmd+[ | Previous file |
| Cmd+S | Save |
| Cmd+W | Close the file |
| Cmd+/ | Toggle comments |
| Cmd+Option+L | Reformat |
| Cmd+Shift+K | Push |
| Cmd+Shift+T | New terminal |
| Cmd+Shift+A | Find Action |
| Cmd+D | Duplicate line |
| Option+Shift+Up / Option+Shift+Down | Move the line up / down |
| Cmd+- | Fold the block at the cursor |
| Cmd+= | Expand the block at the cursor |
| Cmd+Shift+- (Cmd+_) | Fold all |
| Cmd+Shift+= (Cmd++) | Expand all |
| Cmd+K | Commit |
| Cmd+T | Pull |

## Normal and Select only

| Key | Command |
|---|---|
| Cmd+F | Find in the file |
| Space t | Theme list |
| Space m | Markdown viewer |
| z a / Z a | Toggle the fold at the cursor |
| z f / Z f | Fold the block |
| z o / Z o | Expand the block |
| z M / Z M | Fold all |
| z R / Z R | Expand all |

## Insert only

| Key | Command |
|---|---|
| Cmd+F | Find in the file |
| Cmd+K | Commit |
| Option+Left, or Option+B | A word left |
| Option+Right, or Option+F | A word right |
| Ctrl+A | To the start of the line |
| Ctrl+E | To the end of the line |

## Files

F1. See [Files](files.md) for the context menu and mouse behavior.

| Key | Action |
|---|---|
| Enter / o | Open (replace) |
| j / Down, k / Up | Move the selection |
| Page Down/Page Up, Ctrl+D/Ctrl+U | Page / half-page |
| g / Home | First row |
| G / End | Last row |
| l / Right | Open a folder, or step into a file |
| h / Left | Close a folder, or go to its parent |
| Tab | Toggle the folder under the cursor |
| E | Expand one level |
| F | Fold all |
| R | Refresh |
| r | Rename |
| d | Delete (through `trash`) |
| y | Copy path |
| n, then f or d | New file / new folder |
| O | Open the context menu |
| Esc | Back to the editor |

## Git

F2 runs lazygit; every key goes to it, including Esc while it's running. See
[Git](git.md).

## Log

Shift+F2. See [Git](git.md#log).

| Key | Action |
|---|---|
| j / Down, k / Up | Move the selection |
| Page Down/Page Up | Page |
| g / Home, G / End | First / last |
| h / Left, l / Right | Previous / next column |
| Tab / Shift+Tab | Next / previous column |
| Enter | Check out a branch, open a commit's details, or open the file a line is about |
| r | Reload |
| Esc | Back to the editor |

## Terminal

F3. Every key goes to the running program except these (see
[Terminal](terminal.md)):

| Key | Action |
|---|---|
| Esc | Back to the editor, once the program has exited or never started |
| Enter | Close a finished terminal, or clear a "failed to start" message |
| Up/k, Down/j, Page Up, Page Down | Scroll a finished terminal's scrollback |
| Ctrl+Shift+arrow | Resize the split under focus |
| Cmd+D | Split to the right |
| Cmd+Shift+D | Split below |
| Cmd+W | Close the current split/terminal |
| Cmd+] / Cmd+[ | Next / previous split (or file, without splits) |

## Problems

F4. See [Problems](problems.md).

| Key | Action |
|---|---|
| j / Down, k / Up | Move the selection |
| Page Down/Page Up | Page |
| g / Home, G / End | First / last |
| Enter | Jump to the problem |
| a | Apply the fix |
| f | Fix the whole file |
| i | Ignore the diagnostic |
| Tab / Shift+Tab | Fold / fold all |
| p | Switch scope: open files vs. whole project |
| r | Rescan (while a project scan is active) |
| O | Open the context menu |
| Esc | Back to the editor |

## AI Chat

F5 runs omp. No splits. See [AI chat with omp](ai-chat.md).

| Key | Action |
|---|---|
| Enter | Send |
| Shift+Enter | New line |
| Cmd+Shift+] / Cmd+Shift+[ | Move to the next/previous panel |

## Markdown viewer

Space m. See [Markdown viewer](markdown.md).

| Key | Action |
|---|---|
| q / Esc | Close the viewer |
| j / Down, k / Up | Move the cursor |
| Ctrl+D / Ctrl+U | Half page |
| Ctrl+F / Ctrl+B, Page Down / Page Up | Full page |
| g / Home | Top |
| G / End | Bottom |
| Tab | Fold the block at the cursor |
| Shift+Tab | Fold all |
| / | Search (Enter runs it, Esc cancels) |
| n / N | Next / previous match |

## Theme list

Space t. See [Themes](themes.md).

| Key | Action |
|---|---|
| Enter | Choose the highlighted theme |
| Down / Tab / Ctrl+N | Next theme |
| Up / Shift+Tab / Ctrl+P | Previous theme |
| Esc / Ctrl+C | Close, restoring the theme that was active before |
