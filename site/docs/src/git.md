# Git

F2 opens [lazygit](https://github.com/jesseduffield/lazygit) in your theme's colors. Every key goes to it, Escape too. Press F2 to hide it. [lazygit's own documentation](https://github.com/jesseduffield/lazygit#readme) explains its keys, and `?` lists them.

![lazygit in the Git panel](../media/git.png)

## Commit

1. Press Cmd+K, or type `:git-commit`. A commit message opens, with the changed files ticked below it.
2. Write the message, and untick what you want to leave out.
3. `:w` commits. `:bc` cancels.

## Push, pull and pull requests

| Command | Key | What it does |
|---|---|---|
| `:git-push` | Cmd+Shift+K | Push the branch, and set its upstream the first time |
| `:git-pull` | Cmd+T | Pull, and read the open files again |
| `:git-pr` | | Write a pull request, filled in from the branch's commits. `:w` pushes and creates it |
| `:git-blame-line` | | Show who last changed the line |

`:git-pr` uses GitHub's [gh](https://cli.github.com). Run `gh auth login` once first.

## Log

Shift+F2 opens the log: branches, commits with their graph, and the details of a commit. Tab moves between the three columns.

Enter checks out the branch, opens the commit's details, or, on a changed file, opens it at the change. `r` reloads.
