;; Problems tab: diagnostics of every open document, grouped by file and, under each
;; file, by type (errors, warnings, ...). Every group folds. Keys, shown in the options
;; bar on the last row the way lazygit shows its own:
;;   Enter  jump to the problem (on a group header: fold it)
;;   a      code actions for the problem, from whichever servers the file has
;;   f      fix the selected row's file: the servers' fix-all (source.fixAll), then format
;;   i      ignore the problem's rule, with the server's own disable/ignore action
;;   Tab    fold or unfold the group; Shift-Tab folds or unfolds every file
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

;; Index of the selected row (headers count) and the first visible row.
(define *selected* 0)
(define *scroll* 0)
;; Keys of the folded groups: "file:<path>" or "type:<path>:<severity>".
(define *collapsed* '())
;; Rows from the last build: (header key label open? level path) and (item entry type-key),
;; where entry is (path . (line col severity message source)).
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

;; Per file: (path . diagnostics), files by name, problems errors first then by line.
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

(define (severity-name sev)
  (case sev
    [(3) "Errors"]
    [(2) "Warnings"]
    [(1) "Info"]
    [else "Hints"]))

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

;; ---------------------------------------------------------------- groups and rows

(define (collapsed? key)
  (let loop ([ks *collapsed*])
    (cond
      [(null? ks) #false]
      [(equal? (car ks) key) #true]
      [else (loop (cdr ks))])))

;; One group per file: (path label types), where types is a list of
;; (key label entries) with one entry per severity present (errors first). The
;; problems inside a type are already in line order (see collect).
(define (make-groups)
  (map (lambda (g)
         (define path (car g))
         (list path
               (string-append (relative-path path) "  " (count-label (cdr g)))
               (filter (lambda (t) (not (null? (caddr t))))
                       (map (lambda (sev)
                              (define entries
                                (map (lambda (d) (cons path d))
                                     (filter (lambda (d) (= (list-ref d 2) sev)) (cdr g))))
                              (list (string-append "type:" path ":" (number->string sev))
                                    (string-append (severity-name sev) "  " (number->string (length entries)))
                                    entries))
                            '(3 2 1 0)))))
       (collect)))

;; Rows, in order: a file header (header key label open? level path), under it a header
;; per type (level 2), under each the problems (item entry type-key). Folding a header
;; hides what is under it.
(define (build-rows groups)
  (apply append
         (map (lambda (g)
                (define path (car g))
                (define file-key (string-append "file:" path))
                (define file-open? (not (collapsed? file-key)))
                (cons (list 'header file-key (cadr g) file-open? 1 path)
                      (if file-open?
                          (apply append
                                 (map (lambda (t)
                                        (define open? (not (collapsed? (car t))))
                                        (cons (list 'header (car t) (cadr t) open? 2 path)
                                              (if open?
                                                  (map (lambda (e) (list 'item e (car t))) (caddr t))
                                                  '())))
                                      (caddr g)))
                          '())))
              groups)))

(define (rebuild!)
  (set! *rows* (build-rows (make-groups)))
  (when (>= *selected* (length *rows*))
    (set! *selected* (max 0 (- (length *rows*) 1)))))

(define (selected-row)
  (and (< *selected* (length *rows*)) (list-ref *rows* *selected*)))

(define (row-group-key row)
  (if (equal? (car row) 'header) (cadr row) (caddr row)))

(define (header-index key)
  (let loop ([rs *rows*]
             [i 0])
    (cond
      [(null? rs) 0]
      [(and (equal? (car (car rs)) 'header) (equal? (cadr (car rs)) key)) i]
      [else (loop (cdr rs) (+ i 1))])))

;; ---------------------------------------------------------------- drawing

;; The accent as plain text: the foreground of the theme's `keyword` scope, the same
;; colour the editor draws keywords and headings in, on the normal text style. (A UI
;; scope such as ui.text.focus can be a loud colour of its own, with a background.)
(define (accent-style)
  (define fg (style->fg (theme-scope "keyword")))
  (if fg
      (style-fg (theme-scope "ui.text") fg)
      (theme-scope "ui.text")))

(define (draw-options! buf x y w)
  ;; Like lazygit's bar: labels, keys and separators all in the one accent colour.
  (define text-style (accent-style))
  (define key-style (style-with-bold (accent-style)))
  (define options
    (list (cons "Jump" "enter")
          (cons "Fix" "a")
          (cons "Fix file" "f")
          (cons "Ignore rule" "i")
          (cons "Fold" "tab")
          (cons "Fold all" "S-tab")))
  (let loop ([os options]
             [cx x])
    (when (and (not (null? os)) (< cx (+ x w)))
      (define label (string-append (car (car os)) ": "))
      (define key (cdr (car os)))
      (define end (+ cx (string-length label) (string-length key)))
      (when (<= end (+ x w))
        (frame-set-string! buf cx y label text-style)
        (frame-set-string! buf (+ cx (string-length label)) y key key-style)
        ;; The separator only goes in when another option follows and fits.
        (when (and (not (null? (cdr os)))
                   (< (+ end 3 (string-length (car (car (cdr os))))) (+ x w)))
          (frame-set-string! buf end y " | " text-style)
          (loop (cdr os) (+ end 3)))))))

(define (problems-render buf r focused?)
  (rebuild!)
  (define n (length *rows*))
  (define h (area-height r))
  (define w (area-width r))
  (define x0 (area-x r))
  (define y0 (area-y r))
  ;; The last row is the options bar, when there is room for it.
  (define bar? (>= h 3))
  (define lh (if bar? (- h 1) h))
  (if (= n 0)
      (frame-set-string! buf (+ x0 2) y0
                         (if (diagnostics-fn)
                             "No problems in open files."
                             "This ph has no editor-document-diagnostics: run make helix with the updated fork.")
                         (theme-scope "ui.text.inactive"))
      (begin
        (when (< *selected* *scroll*)
          (set! *scroll* *selected*))
        (when (>= *selected* (+ *scroll* lh))
          (set! *scroll* (+ (- *selected* lh) 1)))
        (let loop ([rs (list-tail *rows* (min *scroll* n))]
                   [i *scroll*]
                   [y y0])
          (when (and (not (null? rs)) (< y (+ y0 lh)))
            (define row (car rs))
            (define selected? (= i *selected*))
            ;; No background for the selected row: theme selection colours can be loud
            ;; (pink, indigo). It gets a thin accent marker in the first column and bold
            ;; text instead, which reads the same on any theme.
            (define base (if selected? (style-with-bold (theme-scope "ui.text")) (theme-scope "ui.text")))
            (if (equal? (car row) 'header)
                ;; File headers sit at the left, their type headers indented under them.
                (let ([indent (if (= (list-ref row 4) 1) 1 3)])
                  (frame-set-string! buf (+ x0 indent) y
                                     (clip (string-append (if (list-ref row 3) "▾ " "▸ ") (caddr row))
                                           (- w indent))
                                     (style-with-bold (accent-style))))
                (let* ([e (cadr row)]
                       [d (cdr e)]
                       [sev (list-ref d 2)]
                       [pos (string-append (number->string (+ (list-ref d 0) 1))
                                           ":"
                                           (number->string (+ (list-ref d 1) 1)))]
                       [src (if (equal? (list-ref d 4) "") "" (string-append "  " (list-ref d 4)))]
                       [text (string-append "      "
                                            (severity-mark sev)
                                            " "
                                            pos
                                            "  "
                                            (one-line (list-ref d 3))
                                            src)])
                  (frame-set-string! buf x0 y (clip text w) base)
                  (frame-set-string! buf (+ x0 6) y (severity-mark sev) (theme-scope (severity-scope sev)))))
            ;; Drawn last so the row's own text does not cover it.
            (when selected?
              (frame-set-string! buf x0 y "▌" (accent-style)))
            (loop (cdr rs) (+ i 1) (+ y 1))))))
  (when bar?
    (draw-options! buf (+ x0 1) (+ y0 (- h 1)) (- w 1))))

;; ---------------------------------------------------------------- actions

;; Open `path` and put the caret on 0-based `line`, `col`.
(define (goto-file-position path line col)
  (helix.open path)
  (define text (editor->text (editor->doc-id (editor-focus))))
  (define last-line (max 0 (- (text.rope-len-lines text) 1)))
  (define start (text.rope-line->char text (min line last-line)))
  (define pos (min (+ start col) (text.rope-len-chars text)))
  (helix.static.set-current-selection-object! (helix.static.range->selection (helix.static.range pos pos)))
  (helix.static.align_view_center))

;; Fold or unfold the selected row's group and leave the selection on its header.
(define (toggle-group!)
  (define row (selected-row))
  (when row
    (define key (row-group-key row))
    (set! *collapsed*
          (if (collapsed? key)
              (filter (lambda (k) (not (equal? k key))) *collapsed*)
              (cons key *collapsed*)))
    (rebuild!)
    (set! *selected* (header-index key))))

;; Fold every group, or unfold them all when everything is already folded.
(define (fold-all!)
  (define row (selected-row))
  (define keep (and row (row-group-key row)))
  (define keys
    ;; Only the file headers: types under a file keep their own fold state.
    (map cadr (filter (lambda (r) (and (equal? (car r) 'header) (= (list-ref r 4) 1))) *rows*)))
  (set! *collapsed*
        (if (null? (filter (lambda (k) (not (collapsed? k))) keys))
            '()
            keys))
  (rebuild!)
  (set! *selected* (if keep (header-index keep) 0)))

(define (open-selected!)
  (define row (selected-row))
  (when row
    (if (equal? (car row) 'header)
        (toggle-group!)
        (let* ([e (cadr row)]
               [d (cdr e)])
          (panel-focus-editor!)
          (goto-file-position (car e) (list-ref d 0) (list-ref d 1))))))

;; Fix the selected problem: jump to it and offer its code actions. The actions
;; come from whichever language servers the file has, so this works for any server.
(define (fix-selected!)
  (define row (selected-row))
  (when (and row (equal? (car row) 'item))
    (open-selected!)
    (helix.static.code_action)))

;; Silence the selected problem's rule: jump to it and apply the server's own
;; disable/ignore action (a menu when it offers several).
(define (ignore-selected!)
  (define row (selected-row))
  (when (and row (equal? (car row) 'item))
    (open-selected!)
    (helix.ignore-diagnostic)))

;; The file of the selected row.
(define (row-path row)
  (if (equal? (car row) 'item)
      (car (cadr row))
      (list-ref row 5)))

;; Fix everything the file's servers can fix on their own (source.fixAll).
(define (fix-all-selected!)
  (define row (selected-row))
  (define path (and row (row-path row)))
  (when path
    (panel-focus-editor!)
    (helix.open path)
    (helix.fix-all)))

(define (move! delta)
  (define n (length *rows*))
  (when (> n 0)
    (set! *selected* (max 0 (min (- n 1) (+ *selected* delta))))))

;; A click selects a row; a click on the selected one opens it (or folds a header).
(define (click! row-index)
  (when (and (>= row-index 0) (< row-index (length *rows*)))
    (if (= row-index *selected*)
        (open-selected!)
        (set! *selected* row-index))))

(define (problems-handle ev r)
  (define ch (key-event-char ev))
  (define shift? (odd? (quotient (or (key-event-modifier ev) 0) key-modifier-shift)))
  (cond
    [(mouse-event? ev)
     (define kind (event-mouse-kind ev))
     (cond
       [(equal? kind 10) (move! 3)]
       [(equal? kind 11) (move! -3)]
       [(equal? kind 0) (click! (+ *scroll* (- (event-mouse-row ev) (area-y r))))]
       [else void])
     #true]
    [(and (key-event-tab? ev) shift?) (fold-all!)]
    [(key-event-tab? ev) (toggle-group!)]
    [(or (key-event-down? ev) (equal? ch #\j)) (move! 1)]
    [(or (key-event-up? ev) (equal? ch #\k)) (move! -1)]
    [(key-event-page-down? ev) (move! (area-height r))]
    [(key-event-page-up? ev) (move! (- (area-height r)))]
    [(or (key-event-home? ev) (equal? ch #\g)) (set! *selected* 0)]
    [(or (key-event-end? ev) (equal? ch #\G)) (set! *selected* (max 0 (- (length *rows*) 1)))]
    [(key-event-enter? ev) (open-selected!)]
    [(equal? ch #\a) (fix-selected!)]
    [(equal? ch #\f) (fix-all-selected!)]
    [(equal? ch #\i) (ignore-selected!)]
    [(key-event-escape? ev) (panel-focus-editor!)]
    [else void])
  #true)

(define (problems-on-show)
  void)
