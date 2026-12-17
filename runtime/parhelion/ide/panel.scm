;; Tool-window panels with tabs: one along the bottom, one
;; down the right side.
;;
;; Each tab is a terminal session (a program in a pty, from the steel-term
;; dylib) or a native view (a render function and a key handler). A panel
;; takes rows from the bottom of the editor with set-editor-clip-bottom!, or
;; columns from its right with set-editor-clip-right!. The bottom panel runs
;; the full width of the screen; the right one sits above it, beside the
;; editor. Sizes are saved to ~/.cache/helix-ide/panel-sizes when they change
;; and read back at startup.
;;
;; While a panel has focus every key goes to it, Esc included. Cmd+[ and
;; Cmd+] give focus back to the editor; Cmd+Shift+] and Cmd+Shift+[ move
;; focus round the file tree, editor and panels (helix.scm); F-keys fall through to the editor's
;; keymap so F1-F5 keep working from inside a panel.

(require "helix/components.scm")
(require "helix/misc.scm")
(require "helix/editor.scm")
(require "helix/ext.scm")
(require "parhelion/ide/term-lib.scm")

(provide panel-show-tab!
         panel-toggle-tab!
         panel-hide!
         panel-hide-side!
         panel-focus-editor!
         panel-focus-panel!
         panel-focus-toggle!
         panel-visible?
         panel-focused?
         panel-active-tab
         panel-add-term!
         panel-add-term-to!
         panel-add-view!
         panel-close-tab!
         panel-has-tab?
         panel-next-tab!
         panel-prev-tab!
         panel-resize!
         panel-term-new!
         panel-term-command!
         panel-term-in-dir!
         panel-send!
         panel-tab-ids
         panel-set-focus-hook!
         panel-state
         panel-set-size!
         panel-show-side!)

;; ---------------------------------------------------------------- state

;; A tab. kind is 'term or 'view. side is the panel it lives in.
;; term tabs: argv (list of strings, '() for the login shell, or a procedure of
;; the cwd returning one), cwd ("" for the workspace, or a procedure), on-exit
;;   ('hide closes the panel and forgets the session, 'close removes the tab,
;;   'keep shows the exit status), term (the live Term or #f).
;; view tabs: render (buf rect focused?) -> void, handle (event rect) -> bool,
;;   on-show (thunk).
(struct Tab (id title key kind argv cwd on-exit term render handle on-show side) #:mutable)

;; A panel. size is rows (bottom) or columns (right), #f for a share of the
;; screen. applied-clip is the clip last handed to the editor.
(struct Panel (side tabs active visible size share applied-clip) #:mutable)

(define *bottom* (Panel 'bottom '() #false #false #false 0.38 #false))
(define *right* (Panel 'right '() #false #false #false 0.33 #false))

(define (side->panel side)
  (if (equal? side 'right) *right* *bottom*))

(define (bottom? p)
  (equal? (Panel-side p) 'bottom))

;; The panel with focus, or #f when the editor has it.
(define *focused* #false)
;; The panel that last had focus, for Cmd+] and the panel commands.
(define *last* *bottom*)
(define *last-screen* (cons 50 200)) ;; rows . cols, updated on render
(define *screen-known* #false)
(define *component-pushed* #false)
;; :config-reload builds a new Steel engine, so this module starts over with every
;; panel hidden. The editor still holds the old engine's "ide-panel" component and the
;; rows and columns it reserved; left alone, the next F-key pushes a second component
;; beside the stale one and draws a blank panel. Clear both so they match the fresh state.
(enqueue-thread-local-callback
 (lambda ()
   (pop-last-component-by-name! "ide-panel")
   (set-editor-clip-bottom! 0)
   (set-editor-clip-right! 0)))
(define *term-counter* 0)
;; Called with #t / #f when focus moves between the editor and the panels.
;; Used to tell Hammerspoon where Cmd+[ / Cmd+] should go.
(define *focus-hook* (lambda (focused?) void))

(define (panel-set-focus-hook! f)
  (set! *focus-hook* f))

(define (set-focused! p)
  (unless (equal? p *focused*)
    (define was (if *focused* #true #false))
    (set! *focused* p)
    (when p
      (set! *last* p))
    (unless (equal? was (if p #true #false))
      (*focus-hook* (if p #true #false)))))

(define (focused? p)
  (and *focused* (equal? (Panel-side *focused*) (Panel-side p))))

;; The panel a command without a side acts on: the focused one, else the one
;; last focused if it shows, else the bottom one.
(define (target-panel)
  (cond
    [*focused* *focused*]
    [(Panel-visible *last*) *last*]
    [else *bottom*]))

(define (panel-visible?)
  (or (Panel-visible *bottom*) (Panel-visible *right*)))
(define (panel-focused?)
  (if *focused* #true #false))
(define (panel-active-tab)
  (Panel-active (target-panel)))
(define (panel-tab-ids)
  (map Tab-id (append (Panel-tabs *bottom*) (Panel-tabs *right*))))

(define (find-tab-in p id)
  (let loop ([ts (Panel-tabs p)])
    (cond
      [(null? ts) #false]
      [(equal? (Tab-id (car ts)) id) (car ts)]
      [else (loop (cdr ts))])))

(define (find-tab id)
  (or (find-tab-in *bottom* id) (find-tab-in *right* id)))

(define (tab-panel t)
  (side->panel (Tab-side t)))

(define (panel-has-tab? id)
  (if (find-tab id) #true #false))

(define (active-tab p)
  (and (Panel-active p) (find-tab-in p (Panel-active p))))

;; ---------------------------------------------------------------- geometry

(define (screen-rows)
  (car *last-screen*))
(define (screen-cols)
  (cdr *last-screen*))

(define (panel-size p)
  (define total (if (bottom? p) (screen-rows) (screen-cols)))
  (define want (or (Panel-size p) (exact (round (* (Panel-share p) total)))))
  ;; Leave the editor at least 8 rows / 30 columns.
  (max 4 (min want (- total (if (bottom? p) 8 30)))))

(define (shown-size p)
  (if (Panel-visible p) (panel-size p) 0))

(define (apply-clip! p)
  (define n (shown-size p))
  (set-Panel-applied-clip! p n)
  (if (bottom? p)
      (set-editor-clip-bottom! n)
      (set-editor-clip-right! n)))

;; The panel's rect inside the full screen area. The bottom panel takes the
;; full width; the right one stops where the bottom one starts.
(define (panel-rect p screen)
  (define n (panel-size p))
  (if (bottom? p)
      (area (area-x screen) (+ (area-y screen) (- (area-height screen) n)) (area-width screen) n)
      (area (+ (area-x screen) (- (area-width screen) n))
            (area-y screen)
            n
            (max 1 (- (area-height screen) (shown-size *bottom*))))))

;; The panel minus its border. The right panel draws a │ column on its left,
;; like Helix's split separator. The bottom panel draws none: the fork draws
;; the editor's commandline row, just above the panel, as its ─ border, and
;; the right panel carries that row on across its own last row.
(define (inner-rect p r)
  (if (bottom? p)
      r
      (area (+ (area-x r) 1)
            (area-y r)
            (max 1 (- (area-width r) 1))
            (max 1 (- (area-height r) (if (Panel-visible *bottom*) 1 0))))))

;; The row or column a drag grabs to resize: the border.
(define (on-border? p r row col)
  (if (bottom? p)
      (and (= row (- (area-y r) 1)) (>= col (area-x r)) (< col (+ (area-x r) (area-width r))))
      (and (= col (area-x r)) (>= row (area-y r)) (< row (+ (area-y r) (area-height r))))))

;; Content rect: the inner rect minus its tab bar row.
(define (content-rect p r)
  (define i (inner-rect p r))
  (area (area-x i) (+ (area-y i) 1) (area-width i) (max 1 (- (area-height i) 1))))

(define (set-size! p n)
  (set-Panel-size! p (max 4 n))
  (apply-clip! p)
  (save-sizes!))

;; ---------------------------------------------------------------- saved sizes

(define sizes-file
  (string-append (or (with-handler (lambda (e) #false) (env-var "HOME")) "/tmp")
                 "/.cache/helix-ide/panel-sizes"))

;; Bottom rows and right columns, as two numbers. 0 means the default share.
(define (save-sizes!)
  (with-handler
   (lambda (e) void)
   (let ([dir (substring sizes-file 0 (- (string-length sizes-file) (string-length "/panel-sizes")))])
     (unless (path-exists? dir)
       (create-directory! dir))
     (when (path-exists? sizes-file)
       (delete-file! sizes-file))
     (define out (open-output-file sizes-file))
     (write-string (string-append (number->string (or (Panel-size *bottom*) 0))
                                  " "
                                  (number->string (or (Panel-size *right*) 0))
                                  "\n")
                   out)
     (close-output-port out))))

(define (load-sizes!)
  (with-handler
   (lambda (e) void)
   (when (path-exists? sizes-file)
     (define nums
       (filter (lambda (x) x)
               (map string->number (split-whitespace (read-port-to-string (open-input-file sizes-file))))))
     (when (= (length nums) 2)
       (when (> (car nums) 0)
         (set-Panel-size! *bottom* (car nums)))
       (when (> (cadr nums) 0)
         (set-Panel-size! *right* (cadr nums)))))))

(load-sizes!)

;; Grow (positive) or shrink the focused panel, else the one last focused.
(define (panel-resize! delta)
  (define p (target-panel))
  (set-size! p (+ (panel-size p) delta)))

;; The panel being dragged by its border or tab bar, or #f.
(define *dragging* #false)
;; How far inside the panel's edge the drag was grabbed.
(define *drag-offset* 0)

;; Set the size from where the mouse is while dragging.
(define (resize-to! p row col)
  (set-size! p
             (if (bottom? p)
                 (- (screen-rows) (- row *drag-offset*))
                 (- (screen-cols) (- col *drag-offset*)))))

;; ---------------------------------------------------------------- tabs

(define (add-tab! t)
  (unless (find-tab (Tab-id t))
    (define p (tab-panel t))
    (set-Panel-tabs! p (append (Panel-tabs p) (list t)))))

;; A terminal tab in the panel on `side` ('bottom or 'right).
(define (panel-add-term-to! side id title key argv cwd on-exit)
  (add-tab! (Tab id title key 'term argv cwd on-exit #false #false #false #false side)))

(define (panel-add-term! id title key argv cwd on-exit)
  (panel-add-term-to! 'bottom id title key argv cwd on-exit))

(define (panel-add-view! id title key render handle on-show)
  (add-tab! (Tab id title key 'view '() "" 'keep #false render handle on-show 'bottom)))

(define (panel-close-tab! id)
  (define t (find-tab id))
  (when t
    (define p (tab-panel t))
    (when (Tab-term t)
      (term/kill (Tab-term t)))
    (define idx (index-of-tab p id))
    (set-Panel-tabs! p (filter (lambda (x) (not (equal? (Tab-id x) id))) (Panel-tabs p)))
    (when (equal? (Panel-active p) id)
      (define ts (Panel-tabs p))
      (if (null? ts)
          (hide! p)
          (panel-show-tab! (Tab-id (list-ref ts (max 0 (min (- idx 1) (- (length ts) 1))))))))))

(define (index-of-tab p id)
  (let loop ([ts (Panel-tabs p)]
             [i 0])
    (cond
      [(null? ts) 0]
      [(equal? (Tab-id (car ts)) id) i]
      [else (loop (cdr ts) (+ i 1))])))

(define (step-tab! delta)
  (define p (target-panel))
  (define ts (Panel-tabs p))
  (unless (null? ts)
    (panel-show-tab!
     (Tab-id (list-ref ts (modulo (+ (index-of-tab p (Panel-active p)) delta) (length ts)))))))

(define (panel-next-tab!)
  (step-tab! 1))

(define (panel-prev-tab!)
  (step-tab! -1))

;; ---------------------------------------------------------------- sessions

;; Rows . columns of a panel's content.
(define (content-size p)
  (define r (content-rect p (panel-rect p (last-screen-area))))
  (cons (max 2 (area-height r)) (max 2 (area-width r))))

(define (start-term! tab)
  (define size (content-size (tab-panel tab)))
  ;; cwd: "" for the workspace, a string, or a procedure called now.
  ;; argv: a list, or a procedure of the cwd that returns one.
  (define cwd
    (let ([c (Tab-cwd tab)])
      (cond
        [(procedure? c) (c)]
        [(equal? c "") (helix-find-workspace)]
        [else c])))
  (define argv
    (let ([a (Tab-argv tab)]) (if (procedure? a) (a cwd) a)))
  (define t (term/spawn argv cwd (car size) (cdr size)))
  (set-Tab-term! tab t)
  (watch! (Tab-id tab) t))

;; A background thread per session wakes Helix when the program prints, and
;; tells the main thread when it exits.
(define (watch! id t)
  (spawn-native-thread
   (lambda ()
     (let loop ([last 0])
       (define g (term/wait-change t last 1000))
       (cond
         [(not (term/alive? t)) (hx.block-on-task (lambda () (on-term-exit id t)))]
         [(= g last) (loop last)]
         [else
          (hx.block-on-task (lambda () void))
          (loop g)]))))
  void)

(define (on-term-exit id t)
  (define tab (find-tab id))
  ;; Ignore a stale session that was already replaced.
  (when (and tab (equal? (Tab-term tab) t))
    (define p (tab-panel tab))
    (case (Tab-on-exit tab)
      [(hide)
       (set-Tab-term! tab #false)
       (when (equal? (Panel-active p) id)
         (hide! p))]
      [(close) (panel-close-tab! id)]
      [else void])))

(define (next-term-id! prefix)
  (set! *term-counter* (+ *term-counter* 1))
  (string-append prefix (number->string *term-counter*)))

(define (panel-term-new!)
  (define id (next-term-id! "shell-"))
  (panel-add-term! id (string-append "Shell " (number->string *term-counter*)) "" '() "" 'close)
  (panel-show-tab! id))

;; A shell tab that starts in `dir`, titled after it.
(define (panel-term-in-dir! dir title)
  (define id (next-term-id! "shell-"))
  (panel-add-term! id title "" '() dir 'close)
  (panel-show-tab! id))

;; `:term <cmd...>`: run a command in a new tab named after it. With no
;; command, open a shell.
(define (panel-term-command! args)
  (if (null? args)
      (panel-term-new!)
      (let ([id (next-term-id! "term-")])
        (define cmd (string-join args " "))
        (define shell (or (maybe-getenv "SHELL") "/bin/zsh"))
        (panel-add-term! id (car args) "" (list shell "-lc" cmd) "" 'keep)
        (panel-show-tab! id))))

(define (maybe-getenv name)
  (with-handler (lambda (e) #false) (env-var name)))

;; Send text to a session, starting it if needed. For key bindings that
;; drive a program, e.g. (panel-send! "git" "P").
(define (panel-send! id text)
  (define tab (find-tab id))
  (when (and tab (Tab-term tab))
    (term/write (Tab-term tab) text)))

;; ---------------------------------------------------------------- show / hide

(define (ensure-component!)
  (unless *component-pushed*
    (set! *component-pushed* #true)
    (push-component! (new-component! "ide-panel"
                                     #false
                                     render-panels
                                     (hash "handle_event" handle-panel-event "cursor" panel-cursor)))))

(define (panel-show-tab! id)
  (define tab (find-tab id))
  (when tab
    (define p (tab-panel tab))
    (ensure-component!)
    (set-Panel-active! p id)
    (set-Panel-visible! p #true)
    (set-focused! p)
    (apply-clip! p)
    (cond
      [(and (equal? (Tab-kind tab) 'term)
            (or (not (Tab-term tab)) (and (not (term/alive? (Tab-term tab))) (equal? (Tab-on-exit tab) 'hide))))
       (start-term! tab)]
      [(equal? (Tab-kind tab) 'view) ((Tab-on-show tab))]
      [else void])))

;; F-key behaviour: hidden or elsewhere -> show and focus this tab; already
;; showing and focused -> hide its panel.
(define (panel-toggle-tab! id)
  (define tab (find-tab id))
  (when tab
    (define p (tab-panel tab))
    (if (and (Panel-visible p) (focused? p) (equal? (Panel-active p) id))
        (hide! p)
        (panel-show-tab! id))))

(define (hide! p)
  (set-Panel-visible! p #false)
  (when (focused? p)
    (set-focused! #false))
  (apply-clip! p))

;; Show the panel on `side` with its active tab (else its first), leaving
;; focus where it is unless focus? is true.
(define (panel-show-side! side focus?)
  (define p (side->panel side))
  (define id (or (Panel-active p) (and (not (null? (Panel-tabs p))) (Tab-id (car (Panel-tabs p))))))
  (when id
    (define keep *focused*)
    (panel-show-tab! id)
    (unless focus?
      (set-focused! keep))))

;; Set the size of the panel on `side`: rows for 'bottom, columns for 'right.
(define (panel-set-size! side n)
  (set-size! (side->panel side) n))

;; For the chat's tools: one list per panel,
;; (side visible? size focused? active-tab (tab-id ...)), plus the screen
;; size as (rows cols), or #f before a panel has drawn.
(define (panel-state)
  (list (map (lambda (p)
               (list (Panel-side p)
                     (Panel-visible p)
                     (panel-size p)
                     (focused? p)
                     (Panel-active p)
                     (map Tab-id (Panel-tabs p))))
             (list *bottom* *right*))
        (and *screen-known* (list (screen-rows) (screen-cols)))))

;; Hide the focused panel, else the one last focused.
(define (panel-hide!)
  (hide! (target-panel)))

(define (panel-hide-side! side)
  (hide! (side->panel side)))

(define (panel-focus-editor!)
  (set-focused! #false))

(define (panel-focus-panel!)
  (define p (target-panel))
  (if (Panel-visible p)
      (set-focused! p)
      (when (Panel-active p)
        (panel-show-tab! (Panel-active p)))))

(define (panel-focus-toggle!)
  (if *focused*
      (panel-focus-editor!)
      (panel-focus-panel!)))

;; ---------------------------------------------------------------- rendering

(define *style-cache* (hash))

(define (term-color c)
  (cond
    [(< c 0) #false]
    [(< c 256) (Color/Indexed c)]
    [else
     (define v (- c 256))
     (Color/rgb (quotient v 65536) (modulo (quotient v 256) 256) (modulo v 256))]))

(define (term-style fg bg flags)
  (define key (list fg bg flags))
  (define cached (hash-try-get *style-cache* key))
  (or cached
      (let* ([s (style)]
             [s (let ([c (term-color fg)]) (if c (style-fg s c) s))]
             [s (let ([c (term-color bg)]) (if c (style-bg s c) s))]
             [s (if (odd? flags) (style-with-bold s) s)]
             [s (if (odd? (quotient flags 2)) (style-with-italics s) s)]
             [s (if (odd? (quotient flags 4)) (style-underline-style s Underline/Line) s)]
             [s (if (odd? (quotient flags 8)) (style-with-reversed s) s)])
        (set! *style-cache* (hash-insert *style-cache* key s))
        s)))

(define (fill-row! buf x y w st)
  (when (> w 0)
    (frame-set-string! buf x y (make-string w #\space) st)))

(define (tab-label t)
  (string-append " "
                 (if (equal? (Tab-key t) "") "" (string-append (Tab-key t) " "))
                 (Tab-title t)
                 (tab-badge t)
                 " "))

;; The focused panel's title row is drawn in the accent (the active buffer
;; tab's colours) with its active tab as a dark chip, so it is plain which
;; panel has the keys. An unfocused panel's row is the status bar's.
(define (render-tab-bar p buf r)
  (define accent (theme-scope "ui.bufferline.active"))
  (define plain (theme-scope "ui.bufferline"))
  (define focus? (focused? p))
  (define bar (if focus? accent (theme-scope "ui.statusline")))
  (define x0 (area-x r))
  (define y (area-y r))
  (define right-edge (+ x0 (area-width r)))
  (fill-row! buf x0 y (area-width r) bar)
  (define tabs-end
    (let loop ([ts (Panel-tabs p)]
               [x x0])
      (if (or (null? ts) (>= x right-edge))
          x
          (let ()
            (define t (car ts))
            (define label (tab-label t))
            (define active? (equal? (Tab-id t) (Panel-active p)))
            (frame-set-string! buf
                               x
                               y
                               (truncate-to label (- right-edge x))
                               (cond
                                 [(and focus? active?) (style-with-bold plain)]
                                 [focus? accent]
                                 [active? (style-with-bold plain)]
                                 [else plain]))
            (loop (cdr ts) (+ x (string-length label) 1))))))
  ;; The hint only shows when it fits right of the tabs.
  (define hint (if focus? " Cmd+Shift+] next · Cmd+] editor " " Cmd+Shift+] or click to focus "))
  (define hx (- right-edge (string-length hint)))
  (when (>= hx tabs-end)
    (frame-set-string! buf hx y hint bar)))

(define (truncate-to s n)
  (if (> (string-length s) n)
      (substring s 0 (max 0 n))
      s))

(define (tab-badge t)
  (define term (Tab-term t))
  (cond
    [(and (equal? (Tab-kind t) 'term) term (not (term/alive? term)))
     (string-append " [exit " (number->string (term/exit-code term)) "]")]
    [else ""]))

(define (render-term buf r t)
  (define x0 (area-x r))
  (define y0 (area-y r))
  (term/resize t (area-height r) (area-width r))
  ;; Rows come back from the dylib as lists of runs (col text fg bg flags).
  (let loop ([rows (term/rows t)]
             [y y0])
    (when (and (not (null? rows)) (< y (+ y0 (area-height r))))
      (for-each (lambda (run)
                  (define rest (cdr run))
                  (frame-set-string! buf
                                     (+ x0 (car run))
                                     y
                                     (car rest)
                                     (term-style (list-ref rest 1) (list-ref rest 2) (list-ref rest 3))))
                (car rows))
      (loop (cdr rows) (+ y 1))))
  (define back (term/scrollback t))
  (when (> back 0)
    (define label (string-append " scrollback -" (number->string back) " "))
    (frame-set-string! buf
                       (- (+ x0 (area-width r)) (string-length label))
                       y0
                       label
                       (theme-scope "ui.statusline.select"))))

(define (render-panels state screen buf)
  (set! *last-screen* (cons (area-height screen) (area-width screen)))
  (set! *screen-known* #true)
  (render-panel *bottom* screen buf)
  (render-panel *right* screen buf))

(define (render-panel p screen buf)
  ;; The clip is set from the screen size seen at the last render, which is a
  ;; guess before the first one and stale after a terminal resize. When it no
  ;; longer matches, set it again: the editor would otherwise leave a blank
  ;; row above the panel, or run under it.
  (when (and (Panel-visible p) (not (equal? (Panel-applied-clip p) (panel-size p))))
    (set-Panel-applied-clip! p (panel-size p))
    (enqueue-thread-local-callback (lambda () (apply-clip! p))))
  (when (Panel-visible p)
    (define r (panel-rect p screen))
    (define c (content-rect p r))
    (buffer/clear buf r)
    (fill-rect! buf c (theme-scope "ui.background"))
    (render-border p buf r)
    (render-tab-bar p buf (inner-rect p r))
    (define tab (active-tab p))
    (when tab
      (if (equal? (Tab-kind tab) 'term)
          (when (Tab-term tab)
            (render-term buf c (Tab-term tab)))
          ((Tab-render tab) buf c (focused? p))))))

(define (render-border p buf r)
  (define st (theme-scope "ui.window"))
  ;; The focused right panel's edge is the same thin line in the accent colour (the
  ;; theme's keyword colour). Reversing a style here drew a solid block when the theme
  ;; has no ui.bufferline.active.
  (define accent-fg (style->fg (theme-scope "keyword")))
  (define (border-style q) (if (and (focused? q) accent-fg) (style-fg st accent-fg) st))
  (define edge (border-style p))
  ;; The ─ rule above the bottom panel: the right panel's last row carries it on, so
  ;; it takes the bottom panel's focus colour.
  (define rule (border-style *bottom*))
  (if (bottom? p)
      ;; The rule above the bottom panel is the editor's own row (drawn by the fork);
      ;; paint it over in the accent while the bottom panel has focus.
      (when (focused? p)
        (frame-set-string! buf (area-x r) (- (area-y r) 1) (make-string (area-width r) #\─) edge))
      (begin
        (let loop ([y (area-y r)])
          (when (< y (+ (area-y r) (area-height r)))
            (frame-set-string! buf (area-x r) y "│" edge)
            (loop (+ y 1))))
        ;; The bottom panel's ─ border runs on under this one.
        (when (Panel-visible *bottom*)
          (define y (- (+ (area-y r) (area-height r)) 1))
          (frame-set-string! buf (area-x r) y (string-append "┴" (make-string (max 0 (- (area-width r) 1)) #\─)) rule)))))

(define (fill-rect! buf r st)
  (let loop ([y (area-y r)])
    (when (< y (+ (area-y r) (area-height r)))
      (fill-row! buf (area-x r) y (area-width r) st)
      (loop (+ y 1)))))

(define (panel-cursor state screen)
  (cond
    [(not *focused*) #false]
    [else
     (define p *focused*)
     (define tab (active-tab p))
     (define c (content-rect p (panel-rect p screen)))
     (define hidden (list (position (area-y c) (area-x c)) "hidden"))
     (cond
       [(and tab (equal? (Tab-kind tab) 'term) (Tab-term tab))
        (define cur (term/cursor (Tab-term tab)))
        (if (list-ref cur 2)
            (list (position (+ (area-y c) (list-ref cur 0)) (+ (area-x c) (list-ref cur 1))) "block")
            hidden)]
       ;; Views draw their own selection; hide the editor's cursor.
       [else hidden])]))

;; ---------------------------------------------------------------- input

(define (has-mod? mods bit)
  (odd? (quotient mods bit)))

(define (csi-mod mods)
  ;; xterm modifier parameter: 1 + shift(1) + alt(2) + ctrl(4)
  (+ 1
     (if (has-mod? mods key-modifier-shift) 1 0)
     (if (has-mod? mods key-modifier-alt) 2 0)
     (if (has-mod? mods key-modifier-ctrl) 4 0)))

(define ESC (string #\u001B))

(define (cursor-key letter mods app?)
  (define m (csi-mod mods))
  (cond
    [(> m 1) (string-append ESC "[1;" (number->string m) letter)]
    [app? (string-append ESC "O" letter)]
    [else (string-append ESC "[" letter)]))

(define (tilde-key n mods)
  (define m (csi-mod mods))
  (if (> m 1)
      (string-append ESC "[" (number->string n) ";" (number->string m) "~")
      (string-append ESC "[" (number->string n) "~")))

(define (ctrl-char ch)
  (define c (char->integer (char-downcase ch)))
  (cond
    [(and (>= c 97) (<= c 122)) (string (integer->char (- c 96)))]
    [(= c 32) (string (integer->char 0))]
    [(= c 64) (string (integer->char 0))]
    [(= c 91) ESC]
    [(= c 92) (string (integer->char 28))]
    [(= c 93) (string (integer->char 29))]
    [(= c 94) (string (integer->char 30))]
    [(= c 95) (string (integer->char 31))]
    [(= c 47) (string (integer->char 31))]
    [else (string ch)]))

(define (alt-prefix mods s)
  (if (has-mod? mods key-modifier-alt)
      (string-append ESC s)
      s))

;; The bytes a terminal sends for a key event, or #f if it has none.
(define (key->bytes ev app?)
  (define mods (or (key-event-modifier ev) 0))
  (define ch (key-event-char ev))
  (cond
    [ch
     (if (has-mod? mods key-modifier-ctrl)
         (alt-prefix mods (ctrl-char ch))
         (alt-prefix mods (string ch)))]
    [(key-event-enter? ev) (alt-prefix mods "\r")]
    [(key-event-tab? ev)
     (if (has-mod? mods key-modifier-shift)
         (string-append ESC "[Z")
         "\t")]
    [(key-event-backspace? ev) (alt-prefix mods (if (has-mod? mods key-modifier-ctrl) "\b" (string (integer->char 127))))]
    [(key-event-escape? ev) ESC]
    [(key-event-up? ev) (cursor-key "A" mods app?)]
    [(key-event-down? ev) (cursor-key "B" mods app?)]
    [(key-event-right? ev) (cursor-key "C" mods app?)]
    [(key-event-left? ev) (cursor-key "D" mods app?)]
    [(key-event-home? ev) (cursor-key "H" mods app?)]
    [(key-event-end? ev) (cursor-key "F" mods app?)]
    [(key-event-insert? ev) (tilde-key 2 mods)]
    [(key-event-delete? ev) (tilde-key 3 mods)]
    [(key-event-page-up? ev) (tilde-key 5 mods)]
    [(key-event-page-down? ev) (tilde-key 6 mods)]
    [else #false]))

(define (f-key? ev)
  (let loop ([n 1])
    (cond
      [(> n 12) #false]
      [(key-event-F? ev n) n]
      [else (loop (+ n 1))])))

(define (super-key? ev)
  (and (key-event? ev) (has-mod? (or (key-event-modifier ev) 0) key-modifier-super)))

(define (keeps-panel-focus? ev)
  (define ch (key-event-char ev))
  ;; { and } are Cmd+Shift+[ / ], which move focus on round the areas.
  (and ch (or (equal? ch #\K) (equal? ch #\t) (equal? ch #\A) (equal? ch #\{) (equal? ch #\}))))

;; Ctrl+Shift+arrows stretch the focused panel. Up and Left move the
;; panel's edge into the editor. Returns the change in size, or #f. Caught
;; before a terminal tab takes the key.
(define (resize-key ev)
  (define mods (or (key-event-modifier ev) 0))
  (and (key-event? ev)
       (has-mod? mods key-modifier-ctrl)
       (has-mod? mods key-modifier-shift)
       (cond
         [(or (key-event-up? ev) (key-event-left? ev)) 3]
         [(or (key-event-down? ev) (key-event-right? ev)) -3]
         [else #false])))

(define (focus-switch-key? ev)
  (define mods (or (key-event-modifier ev) 0))
  (define ch (key-event-char ev))
  (and ch
       (has-mod? mods key-modifier-super)
       (not (has-mod? mods key-modifier-alt))
       (or (equal? ch #\[) (equal? ch #\]))))

;; Screen area seen at the last render, for mouse hit tests.
(define (last-screen-area)
  (area 0 0 (screen-cols) (screen-rows)))

(define (in-rect? r row col)
  (and (>= col (area-x r))
       (< col (+ (area-x r) (area-width r)))
       (>= row (area-y r))
       (< row (+ (area-y r) (area-height r)))))

(define (tab-at-col p col)
  (let loop ([ts (Panel-tabs p)]
             [x 0])
    (if (null? ts)
        #false
        (let* ([t (car ts)]
               [w (string-length (tab-label t))])
          (if (< col (+ x w))
              (Tab-id t)
              (loop (cdr ts) (+ x w 1)))))))

(define (mouse-bytes t kind row col)
  ;; SGR encoding; buttons: 0 left, 1 middle, 2 right, 64 wheel up, 65 wheel down, +32 drag.
  (define btn
    (case kind
      [(0 3) 0]
      [(2 5) 1]
      [(1 4) 2]
      [(6) 32]
      [(8) 33]
      [(7) 34]
      [(11) 64]
      [(10) 65]
      [else #false]))
  (and btn
       (string-append ESC
                      "[<"
                      (number->string btn)
                      ";"
                      (number->string (+ col 1))
                      ";"
                      (number->string (+ row 1))
                      (if (member kind '(3 4 5)) "m" "M"))))

(define (start-drag! p r row col)
  (set! *dragging* p)
  (set! *drag-offset* (if (bottom? p) (- row (area-y r)) (- col (area-x r)))))

;; The visible panel whose border is at row, col, or #f.
(define (border-panel row col screen)
  (let loop ([ps (list *bottom* *right*)])
    (cond
      [(null? ps) #false]
      [(and (Panel-visible (car ps)) (on-border? (car ps) (panel-rect (car ps) screen) row col)) (car ps)]
      [else (loop (cdr ps))])))

;; The visible panel under row, col, or #f.
(define (panel-at row col screen)
  (let loop ([ps (list *right* *bottom*)])
    (cond
      [(null? ps) #false]
      [(and (Panel-visible (car ps)) (in-rect? (panel-rect (car ps) screen) row col)) (car ps)]
      [else (loop (cdr ps))])))

(define (handle-mouse ev)
  (define row (event-mouse-row ev))
  (define col (event-mouse-col ev))
  (define kind (event-mouse-kind ev))
  (define screen (last-screen-area))
  (define grabbed (and (equal? kind 0) (border-panel row col screen)))
  (define p (panel-at row col screen))
  (cond
    ;; Dragging a border or the bottom tab bar resizes the panel. Checked
    ;; first: the pointer leaves the panel while it grows.
    [(and *dragging* (equal? kind 6))
     (resize-to! *dragging* row col)
     event-result/consume]
    [(and *dragging* (member kind '(3 4 5)))
     (set! *dragging* #false)
     event-result/consume]
    [grabbed
     (start-drag! grabbed (panel-rect grabbed screen) row col)
     event-result/consume]
    [(not p)
     ;; A click in the editor takes focus back.
     (when (and *focused* (equal? kind 0))
       (set-focused! #false))
     event-result/ignore]
    [else (handle-mouse-in p (panel-rect p screen) ev row col kind)]))

(define (handle-mouse-in p r ev row col kind)
  (define i (inner-rect p r))
  (cond
    [(= row (area-y i))
     (when (equal? kind 0)
       (define id (and (>= col (area-x i)) (tab-at-col p (- col (area-x i)))))
       ;; The bottom panel's tab bar is also its top edge, so it drags.
       (when (bottom? p)
         (start-drag! p r row col))
       (if id
           (panel-show-tab! id)
           (set-focused! p)))
     event-result/consume]
    [else
     (when (equal? kind 0)
       (set-focused! p))
     (define tab (active-tab p))
     (define c (content-rect p r))
     (cond
       [(and tab (equal? (Tab-kind tab) 'term) (Tab-term tab))
        (define t (Tab-term tab))
        (define mode (term/mouse-mode t))
        (cond
          [(and (> mode 0) (equal? (term/mouse-encoding t) 2))
           (define bytes (mouse-bytes t kind (- row (area-y c)) (- col (area-x c))))
           (when bytes
             (term/write t bytes))]
          [(equal? kind 11) (term/scroll t 3)]
          [(equal? kind 10) (term/scroll t -3)]
          [else void])]
       [tab ((Tab-handle tab) ev c)]
       [else void])
     event-result/consume]))

(define (handle-panel-event state ev)
  (cond
    [(not (panel-visible?)) event-result/ignore]
    [(mouse-event? ev) (handle-mouse ev)]
    [(not *focused*) event-result/ignore]
    [(focus-switch-key? ev)
     (set-focused! #false)
     event-result/consume]
    [(resize-key ev)
     (panel-resize! (resize-key ev))
     event-result/consume]
    [(f-key? ev)
     ;; F1 opens the file tree, which takes focus.
     (when (equal? (f-key? ev) 1)
       (set-focused! #false))
     event-result/ignore]
    ;; Other Cmd keys (Hammerspoon sends them only while Helix has focus) go
    ;; to the editor's keymap, so the shortcuts work from a panel too. Ones
    ;; that act on the file move focus to the editor; push, pull
    ;; and Find Action leave it here.
    [(super-key? ev)
     (unless (keeps-panel-focus? ev)
       (set-focused! #false))
     event-result/ignore]
    [else
     (define p *focused*)
     (define tab (active-tab p))
     (cond
       [(not tab) event-result/ignore]
       [(equal? (Tab-kind tab) 'term)
        (define t (Tab-term tab))
        (cond
          [(not t) event-result/consume]
          [(paste-event? ev)
           (define text (paste-event-string ev))
           (term/write t
                       (if (term/bracketed-paste? t)
                           (string-append ESC "[200~" text ESC "[201~")
                           text))
           event-result/consume]
          [(not (term/alive? t))
           ;; Enter restarts a finished session; Esc closes it.
           (cond
             [(key-event-enter? ev) (start-term! tab)]
             [(key-event-escape? ev) (panel-close-tab! (Tab-id tab))]
             [else void])
           event-result/consume]
          [(key-event? ev)
           (define bytes (key->bytes ev (term/app-cursor? t)))
           (when bytes
             (term/write t bytes))
           event-result/consume]
          [else event-result/consume])]
       [else
        (define r (content-rect p (panel-rect p (last-screen-area))))
        ((Tab-handle tab) ev r)
        event-result/consume])]))
