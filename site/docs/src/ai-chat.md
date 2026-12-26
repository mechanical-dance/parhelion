# AI chat with omp

The AI Chat panel runs [omp](https://omp.sh), a coding agent for the terminal, and connects it to the editor. `make` installs omp if you don't have it.

## Your first chat

1. Open a project with `ph .` and press **F5**.
2. The first time, omp's setup asks you to sign in to a provider and choose a model. You can use a subscription, an API key, or a model on your own computer.
3. Type what you want and press Enter. Shift+Enter starts a new line.

Good first requests:

```text
Explain what the function under my cursor does.
```

```text
Fix the errors in this file, then run the tests.
```

Read the changes in the editor as they happen: `u` undoes an edit omp made to an open file.

To leave the chat, press F5 again to hide it, click in the editor to leave it open, or press Cmd+Shift+[ to move on. Escape goes to omp and stops what it is doing.

## What omp can do in the editor

| It can | |
|---|---|
| See where you are | Your file, cursor, selection and open files |
| Read open files | Including edits you haven't saved |
| Edit them in place | Each edit is one undo step |
| Save | When you ask, or as part of an edit |
| Open a file at a line | To show you something |
| Read the problems | For one file or every open file |
| Arrange the panels | Show, hide and resize them |

When omp changes a file on disk with its own tools, Parhelion reloads it if you have no unsaved edits in it.

omp also reads files and runs commands in your project. [Tool approvals](https://omp.sh/docs/approvals) describes how to make it ask first.

## Models and sign-in

| Type in the chat | |
|---|---|
| `/login` | Sign in to a provider |
| `/model` | Choose the model |
| `/setup` | Run the first setup again |

With a hosted model, the code omp reads goes to that provider. With a model on your own computer, through Ollama or LM Studio for example, it stays there. See [What leaves your machine](https://omp.sh/docs/privacy) and [Custom & local models](https://omp.sh/docs/custom-models).

## Learn omp

- [Quickstart](https://omp.sh/docs/quickstart)
- [Using omp](https://omp.sh/docs/using)
- [Best practices](https://omp.sh/docs/best-practices)
- [Providers](https://omp.sh/docs/providers)
- [Sessions](https://omp.sh/docs/sessions): go back to an earlier chat
- [Context files](https://omp.sh/docs/context-files): tell it about your project
- [Slash commands](https://omp.sh/docs/slash) and [keybindings](https://omp.sh/docs/keybindings)
- [Troubleshooting](https://omp.sh/docs/troubleshooting)

If F5 says "omp was not found", run `make panels` in the folder you cloned Parhelion into, or [install omp yourself](https://omp.sh/docs/install).
