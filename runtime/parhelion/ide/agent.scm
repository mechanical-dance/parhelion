;; What the AI chat in the right panel can do to the editor.
;;
;; Helix listens on a Unix socket (~/.cache/helix-ide/ipc/hx-<pid>.sock, from
;; the steel-term dylib) and passes its path to the chat program as
;; HELIX_IDE_SOCKET. The omp extension in parhelion/ide/omp/helix-tools.ts turns
;; each tool call into one request: an op and a list of string arguments. A
;; background thread takes requests off the socket and runs each on the main
;; thread, which answers with plain text.
;;
;; Ops (lines and columns are 1-based):
;;   state                         focused file, cursor, selection, buffers, panels
;;   read   path [from] [to]       a buffer's text with line numbers, unsaved edits included
;;   edit   path old new [save]    replace the one occurrence of old with new, undoable with u
;;   save   path                   write a buffer to disk
;;   open   path [line] [col]      show a file in the editor
;;   panel  side action [size]     action: show, hide, focus or size; side: bottom or right
;;   diagnostics [path]            LSP problems in one buffer or all open ones
;;   reload path                   re-read a file changed on disk, unless it has unsaved edits
;; An empty path means the file in the focused editor view.

(require "helix/misc.scm")
(require "helix/editor.scm")
(require "helix/ext.scm")
(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))
(require-builtin helix/core/text as text.)
(require "parhelion/ide/term-lib.scm")
(require "parhelion/ide/panel.scm")
(require "parhelion/ide/problems.scm")

(provide agent-socket-path
         agent-start!)

(define *ipc* #false)

;; The socket path, or #f when it could not be opened.
(define (agent-socket-path)
  (and *ipc* (ipc/path *ipc*)))

(define (agent-start!)
  (unless *ipc*
    (define home (env-var "HOME"))
    (set! *ipc*
          (with-handler (lambda (e) #false)
                        (ipc/listen (string-append home "/.cache/helix-ide/ipc"))))
    (when *ipc*
      (serve! *ipc*))))

(define (serve! ipc)
  (spawn-native-thread
   (lambda ()
     (let loop ()
       (define req (ipc/next ipc 60000))
       (when req
         (hx.block-on-task (lambda () (answer! ipc req))))
       (loop))))
  void)

(define (answer! ipc req)
  (define id (car req))
  (define op (cadr req))
  (define args (cddr req))
  (define reply
    (with-handler (lambda (e) (cons #false (error-text e)))
                  (cons #true (run op args))))
  (ipc/reply ipc id (car reply) (cdr reply)))

(define (error-text e)
  (trim (with-handler (lambda (_) (to-string e))
                      (error-object-message e))))

(define (arg args n)
  (if (> (length args) n) (list-ref args n) ""))

(define (run op args)
  (cond
    [(equal? op "state") (op-state)]
    [(equal? op "read") (op-read (arg args 0) (arg args 1) (arg args 2))]
    [(equal? op "edit") (op-edit (arg args 0) (arg args 1) (arg args 2) (arg args 3))]
    [(equal? op "save") (op-save (arg args 0))]
    [(equal? op "open") (op-open (arg args 0) (arg args 1) (arg args 2))]
    [(equal? op "panel") (op-panel (arg args 0) (arg args 1) (arg args 2))]
    [(equal? op "diagnostics") (op-diagnostics (arg args 0))]
    [(equal? op "reload") (op-reload (arg args 0))]
    [else (error (string-append "unknown op: " op))]))

;; ---------------------------------------------------------------- documents

(define (focused-doc)
  (editor->doc-id (editor-focus)))

(define (absolute path)
  (if (starts-with? path "/")
      path
      (string-append (helix-find-workspace) "/" path)))

(define (find-doc path)
  (define want (absolute path))
  (let loop ([docs (editor-all-documents)])
    (cond
      [(null? docs) #false]
      [(equal? (editor-document->path (car docs)) want) (car docs)]
      [else (loop (cdr docs))])))

;; The document for `path` ("" = focused). With open?, open the file when no
;; buffer has it; otherwise that is an error.
(define (doc-for path open?)
  (cond
    [(equal? path "") (focused-doc)]
    [(find-doc path) (find-doc path)]
    [open?
     (helix.open (absolute path))
     (or (find-doc path) (error (string-append "could not open " path)))]
    [else (error (string-append path " is not open in the editor; read it from disk instead"))]))

(define (doc-name doc)
  (define p (editor-document->path doc))
  (if p (relative-path p) "[scratch]"))

(define (number-or s default)
  (or (and (not (equal? s "")) (string->number s)) default))

;; ---------------------------------------------------------------- ops

(define (op-state)
  (define doc (focused-doc))
  (define text (editor->text doc))
  (define r (helix.static.selection->primary-range (helix.static.current-selection-object)))
  ;; A cursor is a one-char range whose head sits after the char when it
  ;; points forward.
  (define head (let ([h (helix.static.range-head r)]
                     [a (helix.static.range-anchor r)])
                 (if (> h a) (- h 1) h)))
  (define from (helix.static.range->from r))
  (define to (helix.static.range->to r))
  (define line (text.rope-char->line text head))
  (define col (- head (text.rope-line->char text line)))
  (define sel (text.rope->string (text.rope->slice text from to)))
  (define panels (panel-state))
  (string-append
   "focused file: " (doc-name doc) (if (editor-document-dirty? doc) " (unsaved edits)" "") "\n"
   "workspace: " (helix-find-workspace) "\n"
   "cursor: line " (number->string (+ line 1)) ", column " (number->string (+ col 1)) "\n"
   (if (> (- to from) 1)
       (string-append "selection: lines "
                      (number->string (+ 1 (text.rope-char->line text from)))
                      "-"
                      (number->string (+ 1 (text.rope-char->line text (max from (- to 1)))))
                      ":\n"
                      (clip sel 4000)
                      "\n")
       "")
   "open buffers:\n"
   (apply string-append
          (map (lambda (d)
                 (string-append "  " (doc-name d) (if (editor-document-dirty? d) " (unsaved edits)" "") "\n"))
               (editor-all-documents)))
   "panels:\n"
   (apply string-append
          (map (lambda (p)
                 (string-append "  " (symbol->string (list-ref p 0))
                                (if (list-ref p 1) " shown" " hidden")
                                ", size " (number->string (list-ref p 2))
                                (if (equal? (list-ref p 0) 'bottom) " rows" " columns")
                                (if (list-ref p 3) ", has keyboard focus" "")
                                ", active tab " (or (list-ref p 4) "none")
                                ", tabs " (string-join (list-ref p 5) " ")
                                "\n"))
               (car panels)))
   (if (cadr panels)
       (string-append "screen: " (number->string (car (cadr panels))) " rows x "
                      (number->string (cadr (cadr panels))) " columns\n")
       "")))

(define (clip s n)
  (if (> (string-length s) n)
      (string-append (substring s 0 n) "\n[... cut at " (number->string n) " chars]")
      s))

(define max-read-lines 2000)

(define (op-read path from-s to-s)
  (define doc (doc-for path #false))
  (define text (editor->text doc))
  (define n (text.rope-len-lines text))
  (define from (max 1 (number-or from-s 1)))
  (define to (min n (number-or to-s n) (+ from max-read-lines -1)))
  (define (line-text i)
    (define s (text.rope->string (text.rope->slice text
                                                   (text.rope-line->char text i)
                                                   (if (< (+ i 1) n)
                                                       (text.rope-line->char text (+ i 1))
                                                       (text.rope-len-chars text)))))
    (if (ends-with? s "\n") (substring s 0 (- (string-length s) 1)) s))
  (define body
    (let loop ([i (- to 1)]
               [acc '()])
      (if (< i (- from 1))
          acc
          (loop (- i 1) (cons (string-append (number->string (+ i 1)) "| " (line-text i) "\n") acc)))))
  (string-append (doc-name doc) " lines " (number->string from) "-" (number->string to)
                 " of " (number->string n)
                 (if (editor-document-dirty? doc) " (unsaved edits)" "")
                 ":\n"
                 (apply string-append body)))

(define *replace-fn* 'unknown)

;; editor-document-replace! comes from the Parhelion fork (mechanical-dance/parhelion); an
;; older ph has no way to edit a buffer that is not focused.
(define (replace-fn)
  (when (equal? *replace-fn* 'unknown)
    (set! *replace-fn*
          (with-handler (lambda (e) #false)
                        (eval '(begin
                                 (require-builtin helix/core/editor as ide-agent.)
                                 ide-agent.editor-document-replace!)))))
  (or *replace-fn* (error "this ph has no editor-document-replace!; rebuild it from the fork")))

(define (op-edit path old new save)
  (define doc (doc-for path #true))
  (define hay (text.rope->string (editor->text doc)))
  (define at (text/find-unique hay old))
  (cond
    [(equal? old "") (error "old text is empty")]
    [(= at -1) (error (string-append "old text not found in " (doc-name doc)))]
    [(= at -2)
     (error (string-append "old text occurs " (number->string (text/count hay old))
                           " times in " (doc-name doc) "; include more surrounding lines"))]
    [else
     ((replace-fn) doc at (+ at (string-length old)) new)
     (when (member save '("true" "1" "yes"))
       (save-doc! doc))
     (define line (+ 1 (text.rope-char->line (editor->text doc) at)))
     (string-append "edited " (doc-name doc) " at line " (number->string line)
                    (cond
                      [(member save '("true" "1" "yes")) " and saved it"]
                      [(editor-document-dirty? doc) " (not saved yet)"]
                      [else ""]))]))

;; :write acts on the focused view, so show the document there for the write.
(define (save-doc! doc)
  (define back (focused-doc))
  (unless (equal? doc back)
    (editor-switch! doc))
  (helix.write)
  (unless (equal? doc back)
    (editor-switch! back)))

(define (op-save path)
  (define doc (doc-for path #false))
  (save-doc! doc)
  (string-append "saved " (doc-name doc)))

(define (op-open path line-s col-s)
  (define line (number-or line-s 1))
  (define col (number-or col-s 1))
  (goto-file-position (absolute path) (max 0 (- line 1)) (max 0 (- col 1)))
  (string-append "opened " (relative-path (absolute path)) " at line " (number->string line)))

(define (op-panel side-s action size-s)
  (define side
    (cond
      [(equal? side-s "bottom") 'bottom]
      [(equal? side-s "right") 'right]
      [else (error "side must be bottom or right")]))
  (cond
    [(equal? action "show") (panel-show-side! side #false)]
    [(equal? action "focus") (panel-show-side! side #true)]
    [(equal? action "hide") (panel-hide-side! side)]
    [(equal? action "size")
     (define n (string->number size-s))
     (unless n
       (error "size needs a number of rows (bottom) or columns (right)"))
     (panel-set-size! side n)]
    [else (error "action must be show, hide, focus or size")])
  (define p (car (filter (lambda (p) (equal? (car p) side)) (car (panel-state)))))
  (string-append side-s " panel " (if (list-ref p 1) "shown" "hidden")
                 ", size " (number->string (list-ref p 2))
                 (if (equal? side 'bottom) " rows" " columns")))

(define (op-diagnostics path)
  (define docs (if (equal? path "") (editor-all-documents) (list (doc-for path #false))))
  (define lines
    (apply append
           (map (lambda (doc)
                  (map (lambda (d)
                         (string-append (doc-name doc) ":" (number->string (+ 1 (list-ref d 0)))
                                        ":" (number->string (+ 1 (list-ref d 1)))
                                        " " (severity-word (list-ref d 2))
                                        ": " (list-ref d 3) "\n"))
                       (document-diagnostics doc)))
                docs)))
  (if (null? lines)
      "no problems"
      (apply string-append lines)))

(define (severity-word sev)
  (case sev
    [(3) "error"]
    [(2) "warning"]
    [(1) "info"]
    [else "hint"]))

(define (op-reload path)
  (define doc (find-doc path))
  (cond
    [(not doc) "not open; nothing to reload"]
    [(editor-document-dirty? doc)
     (string-append (doc-name doc) " has unsaved edits in the editor; not reloaded")]
    [else
     (editor-document-reload doc)
     (string-append "reloaded " (doc-name doc))]))
