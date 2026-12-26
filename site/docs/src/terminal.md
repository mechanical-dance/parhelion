# Terminal

F3 opens a terminal with your own shell. It keeps running while the panel is hidden.

![Running a project's tests in the terminal, then splitting it](../media/terminal.webp)

Every key goes to the program inside, Escape too. Only the function keys, Cmd keys and Ctrl+Shift+arrows stay with Parhelion. Press F3 to go back to your code.

## Splits

| Key | What it does |
|---|---|
| Cmd+D | Split to the right |
| Cmd+Shift+D | Split below |
| Cmd+] / Cmd+[ | Next / previous split |
| Cmd+W | Close the split |
| Ctrl+Shift+arrows | Resize the split |

You can also click a split to go to it, and drag the line between two.

## Several terminals

| Key or command | What it does |
|---|---|
| Cmd+Shift+T, or `:term-new` | Open another shell |
| `:term cargo test` | Run a command in a terminal of its own |
| `:term-next` / `:term-previous` | Switch |
| `:term-close` | Close, ending what runs in it |

When a command has finished, its output stays. Up and Down scroll through it, and Enter closes it.
