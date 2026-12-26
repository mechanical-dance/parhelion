# Problems

F4 lists the errors and warnings from the language servers, for the files you have open.

| Key | What it does |
|---|---|
| Enter | Go to the problem |
| a | Fix it |
| f | Fix everything the language server can in the file, then format it |
| i | Ignore it, with a comment in the code where the language server supports that |
| p | Switch between the open files and the whole project |
| r | Scan the project again |
| Tab / Shift+Tab | Fold the file / all files |
| O, or right click | A menu |

`p` asks the running language servers for the whole project's problems. On a big project that takes a moment.

The same from anywhere: `:scan-project`, `:fix-all` and `:ignore-diagnostic`. In the editor, `]d` and `[d` go to the next and previous problem.
