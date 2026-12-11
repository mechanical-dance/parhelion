;; The file tree's context menu (Shift+O in the tree) and the file operations
;; behind it: rename, delete, copy path, reveal in Finder, open a terminal.

(require "parhelion/ide/picker.scm")
(require "parhelion/ide/panel.scm")
(require "parhelion/file-tree.scm")
(require "helix/editor.scm")
(require "helix/misc.scm")
(require "helix/components.scm")
(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))
(require-builtin steel/process)

(provide file-tree-menu
         file-tree-rename
         file-tree-delete
         file-tree-copy-path
         file-tree-copy-relative-path)

(define (sh-quote s)
  (string-append "'" (string-replace s "'" "'\\''") "'"))

;; Run a shell command; returns (exit-ok? . output).
(define (sh! cmd)
  (define out
    (~> (command "sh" (list "-c" (string-append "{ " cmd "\n} 2>&1 && echo ::ok")))
        with-stdout-piped
        spawn-process
        Ok->value
        wait->stdout
        Ok->value))
  (define ok (ends-with? (trim-end out) "::ok"))
  (cons ok (trim (if ok (trim-end-matches (trim-end out) "::ok") out))))

(define (parent-of path)
  (trim-end-matches path (string-append "/" (file-name path))))

(define (relative path)
  (define root (file-tree-root))
  (if (starts-with? path (string-append root "/"))
      (substring path (+ (string-length root) 1) (string-length path))
      path))

(define (open-doc-for path)
  (let loop ([docs (editor-all-documents)])
    (cond
      [(null? docs) #false]
      [(equal? (editor-document->path (car docs)) path) (car docs)]
      [else (loop (cdr docs))])))

(define (with-selected f)
  (define path (file-tree-selected-path))
  (if path (f path) (set-status! "Select a file in the tree first")))

;; ---------------------------------------------------------------- operations

(define (copy! text)
  (set-register! #\+ (list text))
  (set-status! (string-append "Copied: " text)))

;;@doc
;; Copy the absolute path of the selected tree entry
(define (file-tree-copy-path)
  (with-selected copy!))

;;@doc
;; Copy the selected tree entry's path relative to the project root
(define (file-tree-copy-relative-path)
  (with-selected (lambda (path) (copy! (relative path)))))

;;@doc
;; Rename the selected file or directory. An open file is renamed through its
;; buffer, so the buffer follows it.
(define (file-tree-rename)
  (with-selected
   (lambda (path)
     (push-component!
      (prompt (string-append "Rename " (file-name path) " to: ")
              (lambda (result)
                (define name (trim result))
                (define target (string-append (parent-of path) "/" name))
                (cond
                  [(or (equal? name "") (equal? target path)) void]
                  [(path-exists? target) (set-status! (string-append "Already exists: " (relative target)))]
                  [else (rename! path target)])))))))

(define (rename! path target)
  (define doc (and (is-file? path) (open-doc-for path)))
  (if doc
      ;; :move renames on disk and repoints the buffer. Run it in the editor
      ;; window, then come back to the tree.
      (let ([tree-view (editor-focus)])
        (helix.static.jump_view_right)
        ;; Show it in the editor window; with only the tree open, in a new split.
        (if (equal? (editor-focus) tree-view)
            (editor-switch! doc)
            (editor-switch-action! doc (Action/Replace)))
        (helix.move target)
        (editor-set-focus! tree-view))
      (let ([result (sh! (string-append "mkdir -p "
                                        (sh-quote (parent-of target))
                                        " && mv -n "
                                        (sh-quote path)
                                        " "
                                        (sh-quote target)))])
        (unless (car result)
          (set-status! (string-append "Rename failed: " (cdr result))))))
  (file-tree-refresh!)
  (set-status! (string-append "Renamed to " (relative target))))

;;@doc
;; Delete the selected file or directory, after a y/n prompt. It goes to the
;; Trash when the `trash` command exists.
(define (file-tree-delete)
  (with-selected
   (lambda (path)
     (define what (string-append (relative path) (if (is-dir? path) "/ and everything in it" "")))
     (push-component!
      (prompt (string-append "Delete " what "? y/n: ")
              (lambda (result)
                (when (starts-with? (string-downcase (trim result)) "y")
                  (define q (sh-quote path))
                  (define out
                    (sh! (string-append "if command -v trash >/dev/null 2>&1; then trash "
                                        q
                                        "; else rm -rf "
                                        q
                                        "; fi")))
                  (file-tree-refresh!)
                  (set-status! (if (car out)
                                   (string-append "Deleted " (relative path))
                                   (string-append "Delete failed: " (cdr out)))))))))))

(define (reveal! path)
  (sh! (string-append "open -R " (sh-quote path))))

(define (terminal-here! path)
  (define dir (if (is-dir? path) path (parent-of path)))
  (panel-term-in-dir! dir (string-append "Shell: " (file-name dir))))

(define (open-in-split! path)
  (define tree-view (editor-focus))
  (helix.static.jump_view_right)
  (if (equal? (editor-focus) tree-view)
      (file-tree-open-path! path)
      (helix.vsplit path)))

;; ---------------------------------------------------------------- menu

;;@doc
;; Context menu for the selected tree entry (Shift+O in the tree)
(define (file-tree-menu)
  (with-selected
   (lambda (path)
     (define dir? (is-dir? path))
     (picker-open!
      (string-append (file-name path) (if dir? "/" ""))
      (append
       (if dir?
           (list (picker-item "Expand / Collapse" "⏎" file-tree-activate))
           (list (picker-item "Open" "⏎" file-tree-activate)
                 (picker-item "Open in Split" "" (lambda () (open-in-split! path)))))
       (list (picker-item "New File…" "n f" create-file)
             (picker-item "New Directory…" "n d" create-directory)
             (picker-item "Rename…" "r" file-tree-rename)
             (picker-item "Delete…" "d" file-tree-delete)
             (picker-item "Copy Path" "" (lambda () (copy! path)))
             (picker-item "Copy Relative Path" "y" (lambda () (copy! (relative path))))
             (picker-item "Copy Name" "" (lambda () (copy! (file-name path))))
             (picker-item "Reveal in Finder" "" (lambda () (reveal! path)))
             (picker-item "Open in Terminal" "" (lambda () (terminal-here! path)))
             (picker-item "Expand All One Level" "E" unfold-all-one-level)
             (picker-item "Collapse All" "F" fold-all)
             (picker-item "Refresh" "R" file-tree-refresh!)))))))
