;; IntelliJ-style line edits, formatting and view toggles.
;;
;;   line-duplicate      Cmd+D       copy the caret's line below it
;;   line-move-up/down   Alt+Shift+↑/↓  swap the caret's line with its neighbour
;;   line-join           join the next line onto this one
;;   line-comment        Cmd+/       toggle a comment on the line or selection
;;   ide-format          Cmd+Alt+L   format the document now
;;   ide-save            Cmd+S       save; formats only if format-on-save is on
;;   toggle-format-on-save, toggle-soft-wrap, toggle-inlay-hints,
;;   toggle-whitespace, toggle-relative-numbers
;;
;; The line commands work on the primary caret and keep its column, in normal and
;; insert mode alike.

(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))
(require "helix/editor.scm")
(require "helix/misc.scm")
(require "helix/configuration.scm")
(require-builtin helix/core/text as text.)

(provide line-duplicate
         line-move-up
         line-move-down
         line-join
         line-comment
         ide-format
         ide-save
         format-on-save?
         toggle-format-on-save
         toggle-soft-wrap
         toggle-inlay-hints
         toggle-whitespace
         toggle-relative-numbers)

;; ---------------------------------------------------------------- helpers

(define (doc-text)
  (editor->text (editor->doc-id (editor-focus))))

(define (set-caret! pos)
  (helix.static.set-current-selection-object! (helix.static.range->selection (helix.static.range pos
                                                                                                pos))))

(define (select-chars! from to)
  (helix.static.set-current-selection-object! (helix.static.range->selection (helix.static.range from
                                                                                                to))))

;; Number of real lines: a trailing newline does not start another one.
(define (line-count text)
  (define n (text.rope-len-lines text))
  (define len (text.rope-len-chars text))
  (if (and (> n 1) (= (text.rope-line->char text (- n 1)) len))
      (- n 1)
      n))

(define (line-start text line)
  (text.rope-line->char text line))

;; Index just past the line, newline included (or the end of the text).
(define (line-end text line)
  (if (< (+ line 1) (text.rope-len-lines text))
      (text.rope-line->char text (+ line 1))
      (text.rope-len-chars text)))

(define (line-string text line)
  (text.rope->string (text.rope->slice text (line-start text line) (line-end text line))))

(define (strip-newline s)
  (cond
    [(ends-with? s "\r\n") (substring s 0 (- (string-length s) 2))]
    [(ends-with? s "\n") (substring s 0 (- (string-length s) 1))]
    [else s]))

(define (caret-line+col)
  (define text (doc-text))
  (define pos (cursor-position))
  (define line (text.rope-char->line text pos))
  (cons line (- pos (line-start text line))))

;; Replace chars [from, to) with `str`. A no-op for an empty range, which is
;; how replace-selection-with behaves, so callers never pass one.
(define (replace-chars! from to str)
  (select-chars! from to)
  (helix.static.replace-selection-with str))

;; Insert mode keeps collecting edits until Esc. Line edits call this before
;; and after, so undo takes back the edit alone and not the typing around it.
(define (checkpoint!)
  (when (equal? (editor-mode) (string->editor-mode "insert"))
    (helix.static.commit_undo_checkpoint)))

;; ---------------------------------------------------------------- line edits

;;@doc
;; Duplicate the caret's line below it, like IntelliJ's Cmd+D
(define (line-duplicate)
  (checkpoint!)
  (define lc (caret-line+col))
  (define line (car lc))
  (define text (doc-text))
  (define s (line-string text line))
  (define body (strip-newline s))
  (define has-nl (not (equal? body s)))
  ;; Replace the line with two copies of it. Its own newline, or none on the
  ;; last line, stays at the end.
  (if (equal? s "")
      void
      (begin
        (replace-chars! (line-start text line)
                        (line-end text line)
                        (string-append body "\n" body (if has-nl "\n" "")))
        (define text2 (doc-text))
        (set-caret! (+ (line-start text2 (+ line 1)) (min (cdr lc) (string-length body))))
        (checkpoint!)))
  void)

;; Swap lines `upper` and `upper + 1`, then put the caret on `target` at `col`.
(define (swap-lines! upper target col)
  (checkpoint!)
  (define text (doc-text))
  (define a (line-string text upper))
  (define b (line-string text (+ upper 1)))
  (define a-body (strip-newline a))
  (define b-body (strip-newline b))
  (define tail (if (equal? b b-body) "" "\n"))
  (replace-chars! (line-start text upper)
                  (line-end text (+ upper 1))
                  (string-append b-body "\n" a-body tail))
  (define text2 (doc-text))
  (define target-len
    (string-length (strip-newline (line-string text2 target))))
  (set-caret! (+ (line-start text2 target) (min col target-len)))
  (checkpoint!))

;;@doc
;; Move the caret's line up one, like IntelliJ's Alt+Shift+Up
(define (line-move-up)
  (define lc (caret-line+col))
  (when (> (car lc) 0)
    (swap-lines! (- (car lc) 1) (- (car lc) 1) (cdr lc)))
  void)

;;@doc
;; Move the caret's line down one, like IntelliJ's Alt+Shift+Down
(define (line-move-down)
  (define lc (caret-line+col))
  (when (< (+ (car lc) 1) (line-count (doc-text)))
    (swap-lines! (car lc) (+ (car lc) 1) (cdr lc)))
  void)

;;@doc
;; Join the next line onto the caret's line
(define (line-join)
  (checkpoint!)
  (define lc (caret-line+col))
  (when (< (+ (car lc) 1) (line-count (doc-text)))
    (define text (doc-text))
    (set-caret! (line-start text (car lc)))
    (helix.static.join_selections)
    (define text2 (doc-text))
    (set-caret! (+ (line-start text2 (car lc)) (cdr lc)))
    (checkpoint!))
  void)

;;@doc
;; Toggle a comment on the caret's line or the selected lines
(define (line-comment)
  (checkpoint!)
  (helix.static.toggle_comments)
  (checkpoint!)
  void)

;; ---------------------------------------------------------------- format

(define *format-on-save* #true)

(define (format-on-save?)
  *format-on-save*)

;;@doc
;; Format the document now with its language server or formatter
(define (ide-format)
  (helix.format)
  void)

;;@doc
;; Save the document. It is formatted first only while format-on-save is on.
(define (ide-save)
  (if *format-on-save*
      (helix.write)
      (helix.write "--no-format"))
  void)

;;@doc
;; Turn format-on-save on or off for this session
(define (toggle-format-on-save)
  (set! *format-on-save* (not *format-on-save*))
  (set-status! (if *format-on-save* "Format on save: on" "Format on save: off"))
  void)

;; ---------------------------------------------------------------- view toggles
;;
;; A toggle reaches the editor's config after the command returns, so the status
;; is worked out from the value read before toggling.

(define (option key)
  (get-config-option-value key))

(define (on-off v)
  (if v "on" "off"))

;;@doc
;; Toggle soft wrap
(define (toggle-soft-wrap)
  (define new (not (equal? (option "soft-wrap.enable") #true)))
  (helix.set-option "soft-wrap.enable" (if new "true" "false"))
  (set-status! (string-append "Soft wrap: " (on-off new)))
  void)

;;@doc
;; Toggle inlay hints
(define (toggle-inlay-hints)
  (define new (not (option "lsp.display-inlay-hints")))
  (helix.set-option "lsp.display-inlay-hints" (if new "true" "false"))
  (set-status! (string-append "Inlay hints: " (on-off new)))
  void)

;;@doc
;; Toggle rendering of whitespace characters
(define (toggle-whitespace)
  (define new (if (equal? (option "whitespace.render") "all") "none" "all"))
  (helix.set-option "whitespace.render" new)
  (set-status! (string-append "Whitespace: " (if (equal? new "all") "shown" "hidden")))
  void)

;;@doc
;; Toggle relative line numbers
(define (toggle-relative-numbers)
  (define new (if (equal? (option "line-number") "relative") "absolute" "relative"))
  (helix.set-option "line-number" new)
  (set-status! (string-append "Line numbers: " new))
  void)
