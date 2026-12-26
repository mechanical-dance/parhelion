# Files

F1 opens the project's files, with icons, Git's status and a mark for problems. If you start `ph` with a folder, they are open already.

| Key | What it does |
|---|---|
| Enter | Open the file, or open and close the folder |
| Right / Left | Open the folder / close it, or go to its parent |
| n f / n d | New file / new folder |
| r | Rename |
| d | Delete, into the Trash |
| y | Copy the path |
| O, or right click | A menu with all of these, and: open in a split, copy the full path or the name, reveal in Finder, open a terminal here |

The rest of the keys are in [Keys](keys.md#files).

Deleting uses the `trash` command. Recent versions of macOS have it. On Linux, install `trash-cli`.

## Files that Git ignores

They are listed too. `:toggle-git-ignored` hides them until you quit. To hide them always:

```toml
[editor.file-tree]
hide-git-ignored = true
```
