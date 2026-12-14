;; Problems tab: diagnostics of every open document, grouped by file. Enter
;; jumps to the problem, a shows its code actions, f applies the file's fix-all.
;;
;; Needs editor-document-diagnostics from the Parhelion fork (mechanical-dance/parhelion). It
;; is looked up when the tab first opens, not at load, so an older ph still
;; loads the rest of the config and the tab says what is missing.

(require "helix/components.scm")
(require "helix/editor.scm")
(require "helix/misc.scm")
(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))
(require-builtin helix/core/text as text.)
(require "parhelion/ide/panel.scm")

(provide problems-render
         problems-handle
         problems-on-show
         goto-file-position
         relative-path
         document-diagnostics)

;; Index of the selected problem (not counting file headers) and the first
;; visible row.
(define *selected* 0)
(define *scroll* 0)
;; Problems from the last render: list of (path line col severity message source).
(define *items* '())
;; Display rows from the last render, for mouse clicks.
(define *rows* '())

(define (relative-path path)
  (define root (helix-find-workspace))
  (define prefix (string-append root "/"))
  (if (starts-with? path prefix)
      (substring path (string-length prefix) (string-length path))
      path))

(define *diagnostics-fn* 'unknown)

(define (diagnostics-fn)
  (when (equal? *diagnostics-fn* 'unknown)
    (set! *diagnostics-fn*
          (with-handler
           (lambda (e) #false)
           (eval '(begin
                    (require-builtin helix/core/editor as ide-problems.)
                    ide-problems.editor-document-diagnostics)))))
  *diagnostics-fn*)

(define (document-diagnostics doc)
  (define f (diagnostics-fn))
  (or (and f (f doc)) '()))

(define (collect)
  (define docs (editor-all-documents))
  (define per-file
    (filter (lambda (x) (not (null? (cdr x))))
            (map (lambda (doc)
                   (cons (or (editor-document->path doc) "[scratch]")
                         (document-diagnostics doc)))
                 docs)))
  (define sorted
    (sort per-file (lambda (a b) (string<? (car a) (car b)))))
  ;; Within a file: errors first, then by line.
  (map (lambda (entry)
         (cons (car entry)
               (sort (cdr entry)
                     (lambda (a b)
                       (cond
                         [(not (= (list-ref a 2) (list-ref b 2))) (> (list-ref a 2) (list-ref b 2))]
                         [(not (= (list-ref a 0) (list-ref b 0))) (< (list-ref a 0) (list-ref b 0))]
                         [else (< (list-ref a 1) (list-ref b 1))])))))
       sorted))

(define (severity-scope sev)
  (case sev
    [(3) "error"]
    [(2) "warning"]
    [(1) "info"]
    [else "hint"]))

(define (severity-mark sev)
  (case sev
    [(3) "E"]
    [(2) "W"]
    [(1) "I"]
    [else "H"]))

(define (count-label diags)
  (define e (length (filter (lambda (d) (= (list-ref d 2) 3)) diags)))
  (define w (length (filter (lambda (d) (= (list-ref d 2) 2)) diags)))
  (define parts
    (filter (lambda (s) (not (equal? s "")))
            (list (if (> e 0) (string-append (number->string e) (if (= e 1) " error" " errors")) "")
                  (if (> w 0) (string-append (number->string w) (if (= w 1) " warning" " warnings")) "")
                  (let ([o (- (length diags) e w)])
                    (if (> o 0) (string-append (number->string o) " other") "")))))
  (string-join parts ", "))

(define (clip s w)
  (if (> (string-length s) w)
      (if (> w 1) (string-append (substring s 0 (- w 1)) "…") "")
      s))

(define (one-line s)
  (string-replace (string-replace s "\r" " ") "\n" " "))

;; Build display rows: (kind text style item-index-or-#f)
(define (build-rows groups)
  (define idx 0)
  (define items '())
  (define rows
    (apply append
           (map (lambda (g)
                  (define path (car g))
                  (define header (list 'header
                                       (string-append "▾ " (relative-path path) "  " (count-label (cdr g)))
                                       #false))
                  (cons header
                        (map (lambda (d)
                               (define i idx)
                               (set! idx (+ idx 1))
                               (set! items (cons (cons path d) items))
                               (list 'item d i))
                             (cdr g))))
                groups)))
  (set! *items* (reverse items))
  rows)

(define (problems-render buf r focused?)
  (define rows (build-rows (collect)))
  (set! *rows* rows)
  (define n (length *items*))
  (when (>= *selected* n)
    (set! *selected* (max 0 (- n 1))))
  (define h (area-height r))
  (define w (area-width r))
  (define x0 (area-x r))
  (define y0 (area-y r))
  (if (= n 0)
      (frame-set-string! buf (+ x0 2) y0
                         (if (diagnostics-fn)
                             "No problems in open files."
                             "This ph has no editor-document-diagnostics: run make helix with the updated fork.")
                         (theme-scope "ui.text.inactive"))
      (begin
        ;; Keep the selected row on screen.
        (define sel-row (row-of-item rows *selected*))
        (when (< sel-row *scroll*)
          (set! *scroll* sel-row))
        (when (>= sel-row (+ *scroll* h))
          (set! *scroll* (+ (- sel-row h) 1)))
        (let loop ([rs (list-tail rows (min *scroll* (length rows)))]
                   [y y0])
          (when (and (not (null? rs)) (< y (+ y0 h)))
            (define row (car rs))
            (if (equal? (car row) 'header)
                (frame-set-string! buf x0 y (clip (cadr row) w) (theme-scope "ui.text.focus"))
                (let* ([d (cadr row)]
                       [i (caddr row)]
                       [sev (list-ref d 2)]
                       [selected? (= i *selected*)]
                       [base (if selected?
                                 (theme-scope (if focused? "ui.menu.selected" "ui.selection"))
                                 (theme-scope "ui.text"))]
                       [pos (string-append (number->string (+ (list-ref d 0) 1))
                                           ":"
                                           (number->string (+ (list-ref d 1) 1)))]
                       [src (if (equal? (list-ref d 4) "") "" (string-append "  " (list-ref d 4)))]
                       [text (string-append "    "
                                            (severity-mark sev)
                                            " "
                                            pos
                                            "  "
                                            (one-line (list-ref d 3))
                                            src)])
                  (when selected?
                    (frame-set-string! buf x0 y (make-string w #\space) base))
                  (frame-set-string! buf x0 y (clip text w) base)
                  (frame-set-string! buf (+ x0 4) y (severity-mark sev) (theme-scope (severity-scope sev)))))
            (loop (cdr rs) (+ y 1)))))))

(define (row-of-item rows i)
  (let loop ([rs rows]
             [n 0])
    (cond
      [(null? rs) 0]
      [(and (equal? (car (car rs)) 'item) (= (caddr (car rs)) i)) n]
      [else (loop (cdr rs) (+ n 1))])))

;; Open `path` and put the caret on 0-based `line`, `col`.
(define (goto-file-position path line col)
  (helix.open path)
  (define text (editor->text (editor->doc-id (editor-focus))))
  (define last-line (max 0 (- (text.rope-len-lines text) 1)))
  (define start (text.rope-line->char text (min line last-line)))
  (define pos (min (+ start col) (text.rope-len-chars text)))
  (helix.static.set-current-selection-object! (helix.static.range->selection (helix.static.range pos pos)))
  (helix.static.align_view_center))

(define (open-selected!)
  (when (< *selected* (length *items*))
    (define item (list-ref *items* *selected*))
    (panel-focus-editor!)
    (goto-file-position (car item) (list-ref item 1) (list-ref item 2))))

;; Fix the selected problem: jump to it and offer its code actions. The actions
;; come from whichever language servers the file has, so this works for any server.
(define (fix-selected!)
  (open-selected!)
  (helix.static.code_action))

;; Fix everything the file's servers can fix on their own (source.fixAll).
(define (fix-all-selected!)
  (when (< *selected* (length *items*))
    (open-selected!)
    (helix.fix-all)))

(define (move! delta)
  (define n (length *items*))
  (when (> n 0)
    (set! *selected* (max 0 (min (- n 1) (+ *selected* delta))))))

;; A click selects a problem; a click on the selected one opens it.
(define (click! row-index)
  (when (and (>= row-index 0) (< row-index (length *rows*)))
    (define row (list-ref *rows* row-index))
    (when (equal? (car row) 'item)
      (if (= (caddr row) *selected*)
          (open-selected!)
          (set! *selected* (caddr row))))))

(define (problems-handle ev r)
  (define ch (key-event-char ev))
  (cond
    [(mouse-event? ev)
     (define kind (event-mouse-kind ev))
     (cond
       [(equal? kind 10) (move! 3)]
       [(equal? kind 11) (move! -3)]
       [(equal? kind 0) (click! (+ *scroll* (- (event-mouse-row ev) (area-y r))))]
       [else void])
     #true]
    [(or (key-event-down? ev) (equal? ch #\j)) (move! 1)]
    [(or (key-event-up? ev) (equal? ch #\k)) (move! -1)]
    [(key-event-page-down? ev) (move! (area-height r))]
    [(key-event-page-up? ev) (move! (- (area-height r)))]
    [(or (key-event-home? ev) (equal? ch #\g)) (set! *selected* 0)]
    [(or (key-event-end? ev) (equal? ch #\G)) (set! *selected* (max 0 (- (length *items*) 1)))]
    [(key-event-enter? ev) (open-selected!)]
    [(equal? ch #\a) (fix-selected!)]
    [(equal? ch #\f) (fix-all-selected!)]
    [(key-event-escape? ev) (panel-focus-editor!)]
    [else void])
  #true)

(define (problems-on-show)
  void)
