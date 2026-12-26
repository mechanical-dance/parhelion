# Commands

Type `:` in normal mode, then the command. These are the ones Parhelion adds; [Helix's commands](https://docs.helix-editor.com/commands.html) work too.

| Command | What it does |
|---|---|
| `:git-commit` | Write a commit: saving the buffer commits. |
| `:git-push` | Push the branch, setting its upstream the first time. |
| `:git-pull` | Pull the branch and read the open files again. |
| `:git-pr` | Write a pull request: saving the buffer runs `gh pr create`. |
| `:git-blame-line` | Show who last changed the line. |
| `:term [command]` | Run a command in a new terminal; without one, open a shell. |
| `:term-new` | Open another terminal. |
| `:term-next` | Go to the next terminal. |
| `:term-previous` | Go to the previous terminal. |
| `:term-close` | Close the current terminal, ending its program. |
| `:toggle-git-ignored` | Hide or show what Git ignores in the file tree, until Parhelion quits or reloads its config. |
| `:scan-project` | List the problems of the whole project in the Problems panel, asking the running language servers. |
| `:ignore-diagnostic` | Silence the diagnostic at the cursor with the language server's disable/ignore code action. |
| `:fix-all` | Apply every language server's fix-all action (`source.fixAll`) to the file, then format it. |

`:term` takes the rest of the line as the command, so `:term cargo test --workspace` works without quotes.

`:git-pr` needs GitHub's [gh](https://cli.github.com). Run `gh auth login` once first.
