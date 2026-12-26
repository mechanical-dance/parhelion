# Panels

Files open on the left, AI Chat on the right, and Git, the log, the terminal and problems below.

![Resizing the panels and terminal splits](../media/resize.webp)

## Open and close

| Key | Panel |
|---|---|
| F1 | [Files](files.md) |
| F2 | [Git](git.md) |
| Shift+F2 | [Git log](git.md#log) |
| F3 | [Terminal](terminal.md) |
| F4 | [Problems](problems.md) |
| F5 | [AI Chat](ai-chat.md) |

One rule covers all of them: a closed panel opens, an open one takes focus, and the one you are in closes. The keys work in every mode.

On a Mac, F1 to F12 need fn unless you set up [Parhelion's keys](hammerspoon.md).

## Move between them

- Cmd+Shift+] and Cmd+Shift+[ go to the next and previous panel. The editor is one of the stops.
- Clicking a panel or the editor moves there.
- Escape goes back to the editor from Files, Problems and the log. In Git, the terminal and the chat, it goes to the program inside.

A light around the panel shows which one has focus.

## Resize

Press Ctrl+Shift+arrows to move the edge of the panel you are in, or drag its border.

Parhelion remembers which panels were open and how big they were, for each project.

In a window smaller than 40 columns by 14 rows, panels don't open.
