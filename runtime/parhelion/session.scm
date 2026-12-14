;; Per-workspace sessions: the open files, the focused file and its line, and whether
;; the file tree was open. Running `ph` with no files in a workspace reopens them.
;;
;; Helix has no quit hook, so the session is written whenever a file is opened,
;; closed or loses focus, and when the terminal loses focus.
;;
;; One file per workspace in ~/.local/state/helix/sessions/, named after the
;; workspace path with "/" replaced by "%". Line 1 is "tree" or "no-tree", line 2
;; the focused file, line 3 its line number, and every later line an open file.

(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))
(require "helix/editor.scm")
(require "helix/misc.scm")
(require "labelled-buffers.scm")
(require "file-tree.scm")

(provide session-restore! session-save!)

;; Saving is off until the restore has run, so starting ph never overwrites the
;; session with an empty one before it is read.
(define *session-ready* #false)

(define (session-dir)
  (string-append (env-var "HOME") "/.local/state/helix/sessions"))

(define (session-file)
  (string-append (session-dir) "/" (string-replace (helix-find-workspace) "/" "%")))

(define (open-paths)
  (filter (lambda (p) p) (map editor-document->path (editor-all-documents))))

(define (file-tree-visible?)
  (define doc-id (maybe-fetch-doc-id FILE-TREE))
  (if (and doc-id (editor-doc-in-view? doc-id)) #true #false))

;; The last file that had focus. Kept when focus is in the tree, which has no path.
(define *focused* #false)
(define *focused-line* 1)
;; path -> the last line the caret was on, for every file seen this run.
(define *positions* (hash))
;; The session text last written, to skip identical writes.
(define *last-written* #false)

(define (session-save!)
  (when *session-ready*
    (define current (helix.static.cx->current-file))
    (when current
      (set! *focused* current)
      (set! *focused-line* (+ 1 (helix.static.get-current-line-number)))
      (set! *positions* (hash-insert *positions* current *focused-line*)))
    (define paths (open-paths))
    (unless (null? paths)
      (let* ([lines (append (list (if (file-tree-visible?) "tree" "no-tree")
                                  (or *focused* "-")
                                  (number->string *focused-line*))
                            ;; Each open file with the line the caret was last on in it.
                            (map (lambda (p)
                                   (define line (hash-try-get *positions* p))
                                   (if line (string-append p "\t" (number->string line)) p))
                                 paths))]
             [text (string-append (string-join lines "\n") "\n")])
        ;; Skip the write when nothing changed: this runs after every command.
        (unless (equal? text *last-written*)
          (create-directory! (session-dir))
          (let ([port (open-output-file (session-file) #:exists 'truncate)])
            ;; write-string, not write-line!: write-line! puts quotes around strings.
            (write-string text port)
            (close-output-port port))
          (set! *last-written* text))))))

(define (read-session)
  (define path (session-file))
  (if (path-exists? path)
      (let* ([port (open-input-file path)]
             [text (read-port-to-string port)])
        (close-input-port port)
        (filter (lambda (line) (not (equal? line ""))) (split-many text "\n")))
      '()))

;; `ph --tutor` sets this in its practice project, which always opens with the tree.
(define (tutor?)
  (equal? (with-handler (lambda (e) #false) (env-var "PARHELION_TUTOR")) "1"))

;; Open the tree; keep focus on the open file if there is one.
(define (open-tree!)
  (define file? (not (null? (open-paths))))
  (file-tree-toggle)
  (when file?
    (helix.static.jump_view_right)))

;; Reopen the session only when ph started without files of its own. A
;; workspace with no session yet opens with just the tree.
(define (session-restore!)
  (define lines (read-session))
  (cond
    [(tutor?) (open-tree!)]
    [(not (null? (open-paths))) void]
    [(>= (length lines) 3)
     (let* ([tree? (equal? (list-ref lines 0) "tree")]
           [focused (list-ref lines 1)]
           [line (string->number (list-ref lines 2))]
           [entries (map (lambda (l) (split-many l "\t")) (list-tail lines 3))]
           [files (filter path-exists? (map car entries))])
       ;; Put each file's caret back on its saved line, then end on the focused one.
       (for-each (lambda (entry)
                   (when (and (path-exists? (car entry)) (= (length entry) 2))
                     (let ([l (string->number (cadr entry))])
                       (when l
                         (set! *positions* (hash-insert *positions* (car entry) l))
                         (helix.open (car entry))
                         (helix.goto-line l)))))
                 entries)
       (for-each helix.open files)
       (when (path-exists? focused)
         (helix.open focused)
         (when line (helix.goto-line line)))
       (when tree?
         (open-tree!)))]
    [else (open-tree!)])
  (set! *session-ready* #true))

(register-hook "post-command" (lambda (_) (session-save!)))
(register-hook "document-opened" (lambda (_) (session-save!)))
(register-hook "document-closed" (lambda (_) (session-save!)))
(register-hook "document-focus-lost" (lambda (_) (session-save!)))
(register-hook "terminal-focus-lost" (lambda () (session-save!)))
