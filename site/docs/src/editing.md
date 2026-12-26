# Editing and folding

Editing works as it does in Helix. `ph --tutor` teaches it, and the [Helix documentation](https://docs.helix-editor.com/) has the details. Parhelion adds keys that also work while you type:

| Key | What it does |
|---|---|
| Cmd+S / Cmd+W | Save / close the file |
| Cmd+F | Find in the file |
| Cmd+/ | Comment the line |
| Cmd+D | Duplicate the line |
| Option+Shift+Up / Down | Move the line |
| Cmd+Option+L | Reformat |
| Cmd+[ / Cmd+] | Previous / next file |
| Cmd+Shift+A | Find Action: search everything Parhelion can do |

## Folding

A small mark beside the line number shows a block that can fold. Click it, or:

| Key | What it does |
|---|---|
| z a | Fold or expand the block |
| z f / z o, or Cmd+- / Cmd+= | Fold / expand the block |
| z M / z R, or Cmd+Shift+- / Cmd+Shift+= | Fold / expand everything |

![A file with folded blocks](../media/folding.png)

## Right click

A right click in the code opens a menu: go to the definition, find references, show documentation, quick fix, rename, comment, fold, copy and paste. A right click on a file's tab closes it, closes the others or copies its path.
