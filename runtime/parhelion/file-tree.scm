;; Dropping the builtin, in lieu of something that uses the global context?
(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))
(require "helix/misc.scm")
(require "helix/editor.scm")
(require (prefix-in helix.components. "helix/components.scm"))
; (require "steel/sorting/merge-sort.scm")

;;; -----------------------------------------------------------------
;;; Merge two lists of numbers which are already in increasing order

(define merge-lists
  (lambda (l1 l2 comparator)
    (if (null? l1)
        l2
        (if (null? l2)
            l1
            (if (comparator (car l1) (car l2))
                (cons (car l1) (merge-lists (cdr l1) l2 comparator))
                (cons (car l2) (merge-lists (cdr l2) l1 comparator)))))))

;;; -------------------------------------------------------------------
;;; Given list l, output those tokens of l which are in even positions

(define even-numbers
  (lambda (l)
    (if (null? l) '() (if (null? (cdr l)) '() (cons (car (cdr l)) (even-numbers (cdr (cdr l))))))))

;;; -------------------------------------------------------------------
;;; Given list l, output those tokens of l which are in odd positions

(define odd-numbers
  (lambda (l)
    (if (null? l)
        '()
        (if (null? (cdr l)) (list (car l)) (cons (car l) (odd-numbers (cdr (cdr l))))))))

;;; ---------------------------------------------------------------------
;;; Use the procedures above to create a simple and efficient merge-sort

(define (merge-sort l #:comparator [comparator <])
  (if (null? l)
      l
      (if (null? (cdr l))
          l
          (merge-lists (merge-sort (odd-numbers l) #:comparator comparator)
                       (merge-sort (even-numbers l) #:comparator comparator)
                       comparator))))

(provide fold-directory
         unfold-all-one-level
         open-file-from-picker
         create-file
         create-directory
         fold-all
         FILE-TREE
         FILE-TREE-KEYBINDINGS
         create-file-tree
         file-tree-set-side!
         file-tree-activate
         file-tree-selected-path
         file-tree-root
         file-tree-refresh!
         file-tree-open-path!
         file-tree-toggle
         focus-file-tree!
         file-tree-visible?
         file-tree-focused?
         size-file-tree!)

;; labelled buffers ->
(require (only-in "labelled-buffers.scm"
                  make-new-labelled-buffer!
                  temporarily-switch-focus
                  open-or-switch-focus
                  currently-in-labelled-buffer?
                  open-labelled-buffer
                  maybe-fetch-doc-id
                  fetch-doc-id
                  adopt-labelled-buffer!))

(require "helix/components.scm")
(require-builtin steel/process)

;; TODO: This should be moved to a shared module somewhere, once the component API is cleaned up
(define (helix-prompt! prompt-str thunk)
  (push-component! (prompt prompt-str thunk)))

;; Keys inside the tree window. Enter, o and a mouse click open a file or fold
;; and unfold a directory; O opens the context menu (parhelion/ide/tree-menu.scm).
(define FILE-TREE-KEYBINDINGS
  (hash "normal"
        (hash "i"
              'no_op
              "v"
              'no_op
              "|"
              'no_op
              "!"
              'no_op
              "A-!"
              'no_op
              "$"
              'no_op
              "C-a"
              'no_op
              "C-x"
              'no_op
              "a"
              'no_op
              "I"
              'no_op
              "A-d"
              'no_op
              ;; Moving right along a row would scroll the narrow window sideways
              ;; and cut the names off on the left.
              "l"
              'no_op
              "right"
              'no_op
              "w"
              'no_op
              "e"
              'no_op
              "W"
              'no_op
              "end"
              'no_op
              "ret"
              ':file-tree-activate-cmd
              "o"
              ':file-tree-activate-cmd
              "O"
              ':file-tree-menu
              "tab"
              ':fold-directory
              "E"
              ':unfold-all-one-level
              "F"
              ':fold-all
              "R"
              ':file-tree-refresh
              "r"
              ':file-tree-rename
              "d"
              ':file-tree-delete
              "y"
              ':file-tree-copy-relative-path
              "n"
              (hash "f" ':create-file "d" ':create-directory))))

;; The lookup key among labelled buffers. The status bar shows the project name.
(define FILE-TREE "Project")

;; The tree buffer's language, from languages.toml: it turns soft wrap off.
(define FILE-TREE-LANGUAGE "file-tree")

(define file-tree-open-to-side 'left)

;; TODO: This should probably be a contract
(define (file-tree-set-side! side)
  (unless (or (equal? side 'left) (equal? side 'right))
    (error! "file-tree-set-side! requires either the 'left or 'right"))
  (set! file-tree-open-to-side side))

(define *file-tree* '())
(define *directories* (hash))
(define *ignore-set* (hashset "target" ".git"))

(define (fold! directory)
  (set! *directories* (hash-insert *directories* directory #t)))

(define (unfold! directory)
  (set! *directories* (hash-insert *directories* directory #f)))

(define (flatten x)
  (cond
    [(null? x) '()]
    [(not (list? x)) (list x)]
    [else (append (flatten (car x)) (flatten (cdr x)))]))

;; Each row is: two spaces per level, a two-column fold marker (blank for files),
;; an icon and the name.
(define INDENT "  ")

(define (folded? path)
  (or (not (hash-contains? *directories* path)) (hash-try-get *directories* path)))

(define (format-dir path)
  (if (folded? path) "▸  " "▾  "))

(define *extension-map* (hash "rs" " " "scm" "󰘧 "))

(define (path->symbol path)
  (define extension (path->extension path))
  (define lookup (and (not (void? extension)) (hash-try-get *extension-map* extension)))
  (string-append "  " (or lookup " ")))

(define (indent depth)
  (if (<= depth 0) "" (string-append INDENT (indent (- depth 1)))))

;; Walk the expanded part of the tree. Returns (paths . lines), one path per row.
(define (tree p)
  (define lines '())
  (define (emit! str)
    (set! lines (cons str lines)))
  (define (tree-rec path depth)
    (define name (file-name path))
    (if (hashset-contains? *ignore-set* name)
        '()
        (begin
          ;; A directory seen for the first time starts folded; the root starts open.
          (when (and (is-dir? path) (not (hash-contains? *directories* path)))
            (if (equal? depth 0) (unfold! path) (fold! path)))
          (emit! (string-append (indent depth) (if (is-dir? path) (format-dir path) (path->symbol path)) name))
          (cond
            [(is-file? path) path]
            [(is-dir? path)
             ;; A directory seen for the first time starts folded.
             (if (hash-try-get *directories* path)
                 (list path)
                 (cons path
                       (map (fn (x) (tree-rec x (+ depth 1)))
                            (merge-sort (read-dir path) #:comparator string<?))))]
            [else path]))))
  (define paths (flatten (tree-rec p 0)))
  (cons paths (reverse lines)))

;; Replace the focused buffer's text with the tree. One insert keeps the rows
;; free of the indentation that open_below would copy onto them.
(define (render-tree!)
  (helix.static.select_all)
  (helix.static.delete_selection)
  (define result (tree (helix-find-workspace)))
  (set! *file-tree* (car result))
  (helix.static.insert_string (string-join (cdr result) "\n"))
  (helix.static.goto_file_start)
  (mark-tree-unmodified!))

;;@doc
;; The workspace root the tree shows
(define (file-tree-root)
  (helix-find-workspace))

;;@doc
;; The path on the tree row under the cursor, or #false outside the tree
(define (file-tree-selected-path)
  (and (currently-in-labelled-buffer? FILE-TREE)
       (let ([line (helix.static.get-current-line-number)])
         (and (< line (length *file-tree*)) (list-ref *file-tree* line)))))

;; Open `path` in the editor window to the right of the tree, making one if the
;; tree is the only window.
(define (file-tree-open-path! path)
  (define tree-view (editor-focus))
  (helix.static.jump_view_right)
  (if (equal? (editor-focus) tree-view)
      (begin
        (helix.vsplit path)
        (define editor-view (editor-focus))
        (editor-set-focus! tree-view)
        (size-file-tree!)
        (editor-set-focus! editor-view))
      (helix.open path)))

;;@doc
;; Open the selected file, or fold or unfold the selected directory
(define (file-tree-activate)
  (define path (file-tree-selected-path))
  (when path
    (if (is-dir? path)
        (begin
          (if (folded? path) (unfold! path) (fold! path))
          (update-file-tree))
        (file-tree-open-path! path))))

;;@doc
;; Open the currently selected line
(define (open-file-from-picker)
  (file-tree-activate))

;; Hide the tree window's gutters (line numbers) when this ph has the function.
;; Looked up on first use: a ph built without it still gets a working tree.
(define *set-view-gutters* 'unknown)

(define (set-view-gutters-fn)
  (when (equal? *set-view-gutters* 'unknown)
    (set! *set-view-gutters*
          (with-handler (lambda (e) #false)
                        (eval '(begin
                                 (require-builtin helix/core/editor as file-tree-editor.)
                                 file-tree-editor.editor-set-view-gutters!)))))
  *set-view-gutters*)

;; The tree is never saved: clear its [+] after each redraw, when this ph has
;; the function (looked up on first use, as above).
(define *reset-modified* 'unknown)

(define (mark-tree-unmodified!)
  (when (equal? *reset-modified* 'unknown)
    (set! *reset-modified*
          (with-handler (lambda (e) #false)
                        (eval '(begin
                                 (require-builtin helix/core/editor as file-tree-editor.)
                                 file-tree-editor.editor-document-reset-modified!)))))
  (define doc-id (maybe-fetch-doc-id FILE-TREE))
  (when (and doc-id *reset-modified*)
    (*reset-modified* doc-id)))

(define (hide-gutters!)
  (define doc-id (maybe-fetch-doc-id FILE-TREE))
  (define view (and doc-id (editor-doc-in-view? doc-id)))
  (define f (set-view-gutters-fn))
  (when (and view f)
    (f view '())))

;; The click itself scrolled the view to the clicked column; once the cursor
;; is back at column 0, scroll the view back with it. Looked up on first use:
;; a ph without the function scrolls back at the next key instead.
(define *ensure-in-view* 'unknown)

(define (scroll-tree-home!)
  (when (equal? *ensure-in-view* 'unknown)
    (set! *ensure-in-view*
          (with-handler (lambda (e) #false)
                        (eval '(begin
                                 (require-builtin helix/core/editor as file-tree-editor.)
                                 file-tree-editor.editor-view-ensure-cursor-in-view!)))))
  (when *ensure-in-view*
    (*ensure-in-view* (editor-focus))))

;; A click in the tree opens what was clicked. An invisible layer sees every
;; event first and lets it through; once the editor has moved the cursor to the
;; click, it acts on the row if the click landed in the tree.
(define *mouse-layer* #false)

(define (ensure-mouse-layer!)
  (unless *mouse-layer*
    (set! *mouse-layer* #true)
    (push-component! (new-component! "file-tree-mouse"
                                     #false
                                     (lambda (state rect buf) void)
                                     (hash "handle_event" mouse-layer-handle)))))

(define (mouse-layer-handle state ev)
  (when (and (mouse-event? ev) (equal? (event-mouse-kind ev) 0))
    (enqueue-thread-local-callback (lambda ()
                                     (when (currently-in-labelled-buffer? FILE-TREE)
                                       ;; Back to column 0: a cursor left mid-row
                                       ;; scrolls the tree sideways once the window
                                       ;; is narrower than that column.
                                       (helix.static.goto_line_start)
                                       (scroll-tree-home!)
                                       (file-tree-activate)))))
  event-result/ignore)

;; Initialize all roots to be flat so that we don't blow things up, recursion only goes in to things
;; that are expanded
(define (create-file-tree)

  ;; The doc id, or #false if it is not in the map
  (define doc-id (maybe-fetch-doc-id FILE-TREE))

  (unless (and doc-id (editor-doc-exists? doc-id))
    (make-new-labelled-buffer! #:label FILE-TREE
                               #:side file-tree-open-to-side
                               #:language-type FILE-TREE-LANGUAGE))

  (temporarily-switch-focus
   (lambda ()
     (open-labelled-buffer FILE-TREE)

     ;; Open depending on the setting
     (cond
       [(equal? file-tree-open-to-side 'left) (helix.static.move-window-far-left)]
       [(equal? file-tree-open-to-side 'right) (helix.static.move-window-far-right)]
       [else void])

     (render-tree!)
     ;; The status bar shows the project's folder name. FILE-TREE stays
     ;; the lookup key.
     (set-scratch-buffer-name! (file-name (file-tree-root)))))

  (hide-gutters!)
  (ensure-mouse-layer!))

;;@doc
;; Fold the directory that we're currently hovering over
(define (fold-directory)
  (define path (file-tree-selected-path))
  (when (and path (is-dir? path))
    (if (folded? path) (unfold! path) (fold! path))
    (update-file-tree)))

;; The directory new things go in: the selected directory, or the selected
;; file's directory.
(define (target-directory path)
  (if (is-dir? path) path (trim-end-matches path (string-append "/" (file-name path)))))

(define (sh-quote s)
  (string-append "'" (string-replace s "'" "'\\''") "'"))

(define (sh! cmd)
  (~> (command "sh" (list "-c" (string-append cmd " 2>&1")))
      with-stdout-piped
      spawn-process
      Ok->value
      wait->stdout
      Ok->value))

;; Unfold `dir` and every directory under it on the way to `inner`.
(define (unfold-down-to! dir inner)
  (unfold! inner)
  (unless (or (equal? inner dir) (<= (string-length inner) (string-length dir)))
    (unfold-down-to! dir (target-directory inner))))

;;@doc
;; Create a file under wherever we are, then open it
(define (create-file)
  (define path (file-tree-selected-path))
  (when path
    (define dir (target-directory path))
    (helix-prompt!
     (string-append "New file in " (file-name dir) "/: ")
     (lambda (result)
       (unless (equal? (trim result) "")
         (define file (string-append dir "/" (trim result)))
         (define parent (target-directory file))
         (sh! (string-append "mkdir -p " (sh-quote parent) " && touch " (sh-quote file)))
         (unfold-down-to! dir parent)
         (refresh-file-tree)
         (file-tree-open-path! file))))))

(define (update-file-tree)
  (define current-selection (helix.static.current-selection-object))
  (define last-mode (editor-mode))
  (render-tree!)
  ;; Set it BACK to where we were previously!
  ;; TODO: Currently the following bug exists:
  ;; Open helix, open file tree, run SPC-b to open the file tree
  ;; buffer (there should now be two of them). Press TAB, then F.
  ;; Helix will crash. One way to fix it is to not update the selection,
  ;; however that makes the file tree experience way worse. A better
  ;; way for now is to just disallow that command in the file tree
  ;; buffer since I haven't yet figured out how to get it working.
  (helix.static.set-current-selection-object! current-selection)
  (editor-set-mode! last-mode))

(define (refresh-file-tree)
  (temporarily-switch-focus (lambda ()
                              (open-labelled-buffer FILE-TREE)
                              (update-file-tree))))

;;@doc
;; Re-read the directory tree, keeping the cursor where it is
(define (file-tree-refresh!)
  (when (maybe-fetch-doc-id FILE-TREE)
    (refresh-file-tree)))

;;@doc
;; Create a new directory
(define (create-directory)
  (define path (file-tree-selected-path))
  (when path
    (define dir (target-directory path))
    (helix-prompt! (string-append "New directory in " (file-name dir) "/: ")
                   (lambda (result)
                     (unless (equal? (trim result) "")
                       (define new-dir (string-append dir "/" (trim result)))
                       (sh! (string-append "mkdir -p " (sh-quote new-dir)))
                       (unfold-down-to! dir (target-directory new-dir))
                       (refresh-file-tree))))))

;;@doc
;; Fold all of the directories except the root
(define (fold-all)
  (when (currently-in-labelled-buffer? FILE-TREE)

    (set! *directories*
          (transduce *directories* (mapping (lambda (x) (list (list-ref x 0) #t))) (into-hashmap)))
    (unfold! (helix-find-workspace))

    (helix.static.goto_file_start)

    (refresh-file-tree)))

;;@doc
;; Unfold all of the currently open directories one level.
(define (unfold-all-one-level)
  (when (currently-in-labelled-buffer? FILE-TREE)

    (set! *directories*
          (transduce *directories* (mapping (lambda (x) (list (list-ref x 0) #f))) (into-hashmap)))

    (refresh-file-tree)))

;; Whether the tree window is open, and whether it is the focused window
(define (file-tree-visible?)
  (define doc-id (maybe-fetch-doc-id FILE-TREE))
  (if (and doc-id (editor-doc-in-view? doc-id)) #true #false))

(define (file-tree-focused?)
  (currently-in-labelled-buffer? FILE-TREE))

;; Move keyboard focus into the tree window
(define (focus-file-tree!)
  (editor-set-focus! (editor-doc-in-view? (fetch-doc-id FILE-TREE))))

;; Width of the tree window in columns. A new split takes half the screen, so the
;; tree is resized to this on open, and it remembers the width it had when closed.
(define *file-tree-width* 30)

(define (focused-width)
  (define area (editor-focused-buffer-area))
  (and area (helix.components.area-width area)))

;; Resize the focused tree window toward *file-tree-width*. One resize step moves
;; about two columns; stop when close enough or when a step changes nothing.
(define (size-file-tree!)
  (helix.static.goto_line_start)
  (scroll-tree-home!)
  (let loop ([steps 0])
    (define width (focused-width))
    (when (and width (< steps 100))
      (cond
        [(> width (+ *file-tree-width* 1))
         (helix.static.shrink_view_width)
         (unless (equal? width (focused-width)) (loop (+ steps 1)))]
        [(< width (- *file-tree-width* 1))
         (helix.static.grow_view_width)
         (unless (equal? width (focused-width)) (loop (+ steps 1)))]
        [else void]))))

;; Like the other panel keys: open the tree and focus it; if it is open but
;; another window has focus, focus it; if it already has focus, close it.
(define (file-tree-toggle)
  (define doc-id (maybe-fetch-doc-id FILE-TREE))
  (define tree-view (and doc-id (editor-doc-in-view? doc-id)))
  (cond
    [(and tree-view (file-tree-focused?))
     (let ([width (focused-width)])
       (when width (set! *file-tree-width* width)))
     (helix.static.wclose)]
    [tree-view (editor-set-focus! tree-view)]
    [else
     (create-file-tree)
     (focus-file-tree!)
     (size-file-tree!)]))

;; :config-reload builds a new Steel engine, so this module starts with no idea which
;; buffer is the tree and no mouse layer, while the old tree buffer and the old
;; engine's mouse layer are still in the editor. Drop the stale layer, adopt the tree
;; buffer already open (found by its language) and draw it again; without this F1 opens
;; a second tree beside a dead one.
(define (adopt-orphan-tree!)
  (unless (maybe-fetch-doc-id FILE-TREE)
    (let ([orphans (filter (lambda (d) (equal? (editor-document->language d) FILE-TREE-LANGUAGE))
                           (editor-all-documents))])
      (unless (null? orphans)
        (adopt-labelled-buffer! FILE-TREE (car orphans))
        (create-file-tree)))))

(enqueue-thread-local-callback
 (lambda ()
   (pop-last-component-by-name! "file-tree-mouse")
   (adopt-orphan-tree!)))
