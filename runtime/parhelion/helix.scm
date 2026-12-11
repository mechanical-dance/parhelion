;; Parhelion's IDE layer, bundled with the editor and loaded before your own
;; ~/.config/helix/helix.scm. Everything provided here is a typable command
;; (:file-tree-toggle-cmd, :ide-git-tab, ...); the default keys for them are in
;; helix-term/src/keymap/ide.toml. Set PARHELION_IDE=0 to start without it.
;;
;; To build on it from your own config, require its modules by these paths,
;; e.g. (require "parhelion/ide/actions.scm").

(require "parhelion/file-tree.scm")
(require-builtin helix/core/keymaps as helix.keymaps.)
(require "parhelion/keymaps.scm")
(require "parhelion/labelled-buffers.scm")

;; Tree-local keys (Tab, o, E, F, n) apply only inside the tree window
(helix.keymaps.#%add-extension-or-labeled-keymap
 FILE-TREE
 (helix.keymaps.helix-string->keymap (value->jsexpr-string FILE-TREE-KEYBINDINGS)))

;;@doc
;; Open the file tree sidebar and focus it
(define (file-tree-open)
  (create-file-tree)
  (focus-file-tree!)
  (size-file-tree!))
(provide file-tree-open)

;;@doc
;; Toggle the file tree sidebar
(define (file-tree-toggle-cmd) (file-tree-toggle))
(provide file-tree-toggle-cmd)

(provide fold-directory unfold-all-one-level open-file-from-picker create-file create-directory fold-all)

;;@doc
;; In the file tree: open the selected file, or fold or unfold the directory
(define (file-tree-activate-cmd) (file-tree-activate))
;;@doc
;; Re-read the file tree from disk
(define (file-tree-refresh) (file-tree-refresh!))
(provide file-tree-activate-cmd file-tree-refresh)

(require "parhelion/ide/tree-menu.scm")
(provide file-tree-menu file-tree-rename file-tree-delete file-tree-copy-path file-tree-copy-relative-path)

(require "parhelion/caret.scm")
(provide caret-word-right caret-word-left caret-line-start caret-line-end)

(require "parhelion/ide/ide.scm")
(provide ide-close ide-git-tab ide-shell-tab ide-problems-tab ide-log-tab ide-chat-tab term term-new panel-hide
         panel-hide-right panel-focus
         panel-next-tab panel-prev-tab panel-grow panel-shrink panel-close-tab)

;; Cmd+Shift+] / Cmd+Shift+[: move focus round the areas in screen order,
;; file tree, editor, right panel, bottom panel, skipping any that is closed.
(require (only-in "parhelion/ide/panel.scm" panel-state panel-show-side! panel-focus-editor!))
(require (prefix-in helix.static. "helix/static.scm"))
(define (focus-area-step! step)
  (define panels (car (panel-state)))
  (define (shown? side)
    (let ([p (assoc side panels)]) (and p (list-ref p 1))))
  (define (has-focus? side)
    (let ([p (assoc side panels)]) (and p (list-ref p 3))))
  (define ring
    (filter (lambda (x) x)
            (list (and (file-tree-visible?) 'tree) 'editor (and (shown? 'right) 'right) (and (shown? 'bottom) 'bottom))))
  (define here
    (cond
      [(has-focus? 'right) 'right]
      [(has-focus? 'bottom) 'bottom]
      [(file-tree-focused?) 'tree]
      [else 'editor]))
  (define n (length ring))
  (define i (let loop ([r ring] [k 0]) (cond [(null? r) 0] [(equal? (car r) here) k] [else (loop (cdr r) (+ k 1))])))
  (define after (list-ref ring (modulo (+ i step n) n)))
  (cond
    [(equal? after 'tree)
     (panel-focus-editor!)
     (focus-file-tree!)]
    [(equal? after 'editor)
     (panel-focus-editor!)
     (when (file-tree-focused?) (helix.static.jump_view_right))]
    [else (panel-show-side! after #true)]))

;;@doc
;; Move focus to the next area: file tree, editor, right panel, bottom panel
(define (ide-focus-next) (focus-area-step! 1))
;;@doc
;; Move focus to the previous area
(define (ide-focus-prev) (focus-area-step! -1))
(provide ide-focus-next ide-focus-prev)

(require "parhelion/ide/edit.scm")
(provide line-duplicate line-move-up line-move-down line-join line-comment ide-format ide-save
         toggle-format-on-save toggle-soft-wrap toggle-inlay-hints toggle-whitespace
         toggle-relative-numbers)

(require "parhelion/ide/git.scm")
(provide git-commit git-push git-pull git-pr git-blame-line git-statusline)

(require "parhelion/ide/actions.scm")
(provide ide-actions ide-actions-add!)
