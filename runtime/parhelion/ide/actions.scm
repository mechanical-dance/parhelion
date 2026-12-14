;; Find Action (Cmd+Shift+A): every IDE command under a plain name, with the
;; key that runs it, in a fuzzy picker. "All commands…" opens Helix's own
;; command palette for everything else.

(require "parhelion/ide/picker.scm")
(require "parhelion/ide/ide.scm")
(require "parhelion/ide/edit.scm")
(require "parhelion/ide/git.scm")
(require "parhelion/file-tree.scm")
(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))

(provide ide-actions
         ide-actions-add!)

;; Name, key hint, thunk. Hints are the bindings in config.toml; Helix's own
;; keys are given where there is no Cmd binding.
(define *actions*
  (list
   ;; Git
   (picker-item "Git: Commit…" "⌘K" git-commit)
   (picker-item "Git: Push" "⌘⇧K" git-push)
   (picker-item "Git: Pull (Update Project)" "⌘T" git-pull)
   (picker-item "Git: Create Pull Request…" "" git-pr)
   (picker-item "Git: Blame Current Line" "" git-blame-line)
   (picker-item "Git: Show Git Tool Window (lazygit)" "F2" ide-git-tab)
   (picker-item "Git: Show Log" "⇧F2" ide-log-tab)
   (picker-item "Git: Changed Files" "" helix.static.changed_file_picker)
   ;; Code
   (picker-item "Code: Reformat File" "⌘⌥L" ide-format)
   (picker-item "Code: Toggle Format on Save" "" toggle-format-on-save)
   (picker-item "Code: Comment Line" "⌘/" line-comment)
   (picker-item "Code: Duplicate Line" "⌘D" line-duplicate)
   (picker-item "Code: Move Line Up" "⌥⇧↑" line-move-up)
   (picker-item "Code: Move Line Down" "⌥⇧↓" line-move-down)
   (picker-item "Code: Join Lines" "J" line-join)
   (picker-item "Code: Show Code Actions" "space a" helix.static.code_action)
   (picker-item "Code: Fix All in File" "" (lambda () (helix.fix-all)))
   (picker-item "Code: Rename Symbol" "space r" helix.static.rename_symbol)
   (picker-item "Code: Show Documentation" "space k" helix.static.hover)
   ;; Navigate
   (picker-item "Navigate: Go to Definition" "g d" helix.static.goto_definition)
   (picker-item "Navigate: Go to Implementation" "g i" helix.static.goto_implementation)
   (picker-item "Navigate: Find Usages" "g r" helix.static.goto_reference)
   (picker-item "Navigate: Go to File…" "space f" helix.static.file_picker)
   (picker-item "Navigate: Go to Symbol in File…" "space s" helix.static.symbol_picker)
   (picker-item "Navigate: Go to Symbol…" "space S" helix.static.workspace_symbol_picker)
   (picker-item "Navigate: Recent Files" "space b" helix.static.buffer_picker)
   (picker-item "Navigate: Back" "C-o" helix.static.jump_backward)
   (picker-item "Navigate: Forward" "C-i" helix.static.jump_forward)
   (picker-item "Navigate: Next Problem" "] d" helix.static.goto_next_diag)
   (picker-item "Navigate: Previous Problem" "[ d" helix.static.goto_prev_diag)
   ;; Find
   (picker-item "Find: Find in File" "⌘F" helix.static.search)
   (picker-item "Find: Find in Files…" "space /" helix.static.global_search)
   ;; View
   (picker-item "View: Toggle Soft Wrap" "" toggle-soft-wrap)
   (picker-item "View: Toggle Inlay Hints" "" toggle-inlay-hints)
   (picker-item "View: Toggle Whitespace" "" toggle-whitespace)
   (picker-item "View: Toggle Relative Line Numbers" "" toggle-relative-numbers)
   (picker-item "View: Project (File Tree)" "F1" file-tree-toggle)
   (picker-item "View: Terminal" "F3" ide-shell-tab)
   (picker-item "View: New Terminal Session" "" term-new)
   (picker-item "View: Problems" "F4" ide-problems-tab)
   (picker-item "View: Problems in Project (LSP)" "space D" helix.static.workspace_diagnostics_picker)
   (picker-item "View: AI Chat" "F5" ide-chat-tab)
   (picker-item "View: Hide Panel" "" panel-hide)
   (picker-item "View: Hide Right Panel" "" panel-hide-right)
   (picker-item "View: Focus Panel / Editor" "" panel-focus)
   (picker-item "View: Next Panel Tab" "" panel-next-tab)
   (picker-item "View: Previous Panel Tab" "" panel-prev-tab)
   (picker-item "View: Grow Panel" "⌃⇧↑" panel-grow)
   (picker-item "View: Shrink Panel" "⌃⇧↓" panel-shrink)
   (picker-item "View: Close Panel Tab" "" panel-close-tab)
   ;; File
   (picker-item "File: Save" "⌘S" ide-save)
   (picker-item "File: Save All" "" (lambda () (helix.write-all)))
   (picker-item "File: Close Tab" "⌘W" ide-close)
   (picker-item "File: Close Other Tabs" "" (lambda () (helix.buffer-close-others)))
   (picker-item "File: Reload All from Disk" "" (lambda () (helix.reload-all)))
   (picker-item "Tools: Restart Language Server" "" (lambda () (helix.lsp-restart)))
   (picker-item "Tools: Reload Config" "" (lambda () (helix.config-reload)))
   (picker-item "All commands…" "space ?" helix.static.command_palette)))

;; For init.scm: add your own entry, e.g.
;;   (ide-actions-add! "Run Tests" "" (lambda () (term "go test ./...")))
(define (ide-actions-add! label hint thunk)
  (set! *actions* (append *actions* (list (picker-item label hint thunk)))))

(define (ide-actions)
  (picker-open! "Find Action" *actions*))
