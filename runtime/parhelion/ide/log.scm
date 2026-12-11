;; Git log tab, like IntelliJ's Git Log tool window: branches on the left, the
;; commit graph in the middle, the selected commit's details on the right.
;;
;; Keys while the panel has focus:
;;   Tab / Shift-Tab  move between the three columns (also h / l)
;;   j k ↑ ↓          move the selection; PageUp/PageDown, g / G
;;   Enter            branches: show that branch's log ("All" shows every ref)
;;                    details: open the file under the selection
;;   r                reload
;;   Esc              back to the editor

(require "helix/components.scm")
(require "helix/editor.scm")
(require "helix/misc.scm")
(require (prefix-in helix. "helix/commands.scm"))
(require "parhelion/ide/proc.scm")
(require "parhelion/ide/panel.scm")

(provide log-render
         log-handle
         log-on-show
         log-parse-line)

;; ---------------------------------------------------------------- state

(define *branches* '())        ;; list of (name current?)
(define *commits* '())         ;; list of (graph hash refs subject author when), hash #f for graph-only rows
(define *details* '())         ;; list of strings
(define *details-for* #false)  ;; hash the details belong to
(define *ref* #false)          ;; branch whose log is shown, #f for HEAD, "--all" for every ref

(define *column* 'log)         ;; 'branches 'log 'details
(define *sel* (hash 'branches 0 'log 0 'details 0))
(define *top* (hash 'branches 0 'log 0 'details 0))
(define *loading* #false)

(define (sel col) (hash-ref *sel* col))
(define (set-sel! col v) (set! *sel* (hash-insert *sel* col v)))
(define (top col) (hash-ref *top* col))
(define (set-top! col v) (set! *top* (hash-insert *top* col v)))

(define US (string (integer->char 31)))

;; ---------------------------------------------------------------- loading

;; A `git log --graph` line: graph text, then the fields split by \x1f.
(define (log-parse-line line)
  (define parts (split-many line US))
  (if (< (length parts) 6)
      (list line #false "" "" "" "")
      (list (car parts)
            (list-ref parts 1)
            (trim (list-ref parts 2))
            (list-ref parts 3)
            (list-ref parts 4)
            (list-ref parts 5))))

(define (lines-of out)
  (filter (lambda (l) (not (equal? l ""))) (split-many out "\n")))

(define (load-branches!)
  ;; Full refnames, so a remote's symbolic HEAD (short name "origin") can be
  ;; told apart and left out.
  (proc-run "git for-each-ref --format='%(HEAD)%(refname)' refs/heads refs/remotes"
            (lambda (code out)
              (set! *branches*
                    (cons (list "All" #false)
                          (if (= code 0)
                              (map (lambda (l)
                                     (list (short-ref (substring l 1 (string-length l)))
                                           (starts-with? l "*")))
                                   (filter (lambda (l) (not (ends-with? l "/HEAD")))
                                           (lines-of out)))
                              '()))))))

(define (short-ref name)
  (cond
    [(starts-with? name "refs/heads/") (substring name 11 (string-length name))]
    [(starts-with? name "refs/remotes/") (substring name 13 (string-length name))]
    [else name]))

(define (load-log!)
  (set! *loading* #true)
  (proc-run (string-append "git log --graph --color=never --date-order -n 500 "
                           "--format='%x1f%h%x1f%d%x1f%s%x1f%an%x1f%ar' "
                           (cond
                             [(not *ref*) ""]
                             [(equal? *ref* "--all") "--all"]
                             [else (proc-quote *ref*)])
                           " --")
            (lambda (code out)
              (set! *loading* #false)
              (set! *commits*
                    (if (= code 0)
                        (map log-parse-line (lines-of out))
                        (list (list (string-append "git log failed: " out) #false "" "" "" ""))))
              (set-sel! 'log (first-commit-row 0 1))
              (set-top! 'log 0)
              (load-details!))))

(define (selected-hash)
  (define rows *commits*)
  (define i (sel 'log))
  (and (< i (length rows)) (list-ref (list-ref rows i) 1)))

(define (load-details!)
  (define h (selected-hash))
  (when (and h (not (equal? h *details-for*)))
    (set! *details-for* h)
    (proc-run (string-append "git show --stat=200 --format='%H%n%an <%ae>%n%ad%n%n%B' " h " --")
              (lambda (code out)
                ;; Ignore an answer for a commit no longer selected.
                (when (equal? h *details-for*)
                  (set! *details* (split-many out "\n"))
                  (set-sel! 'details 0)
                  (set-top! 'details 0))))))

(define (reload!)
  (set! *details-for* #false)
  (load-branches!)
  (load-log!))

(define (log-on-show)
  (reload!))

;; Next row at or after i (moving by step) that is a commit, or i.
(define (first-commit-row i step)
  (define n (length *commits*))
  (let loop ([j i])
    (cond
      [(or (< j 0) (>= j n)) (max 0 (min i (- n 1)))]
      [(list-ref (list-ref *commits* j) 1) j]
      [else (loop (+ j step))])))

;; ---------------------------------------------------------------- render

(define (clip s w)
  (cond
    [(<= w 0) ""]
    [(> (string-length s) w) (if (> w 1) (string-append (substring s 0 (- w 1)) "…") "…")]
    [else s]))

(define (expand-tabs s)
  (string-replace s "\t" "    "))

;; Keep the selection of `col` inside a window `h` rows tall.
(define (scroll! col h)
  (define s (sel col))
  (when (< s (top col))
    (set-top! col s))
  (when (>= s (+ (top col) h))
    (set-top! col (+ (- s h) 1))))

(define (row-style col i focused?)
  (cond
    [(not (= i (sel col))) #false]
    [(and focused? (equal? col *column*)) (theme-scope "ui.menu.selected")]
    [else (theme-scope "ui.selection")]))

(define (draw-list! buf x y w h col rows draw-row focused?)
  (scroll! col h)
  (let loop ([i (top col)]
             [yy y])
    (when (and (< i (length rows)) (< yy (+ y h)))
      (let ([st (row-style col i focused?)])
        (when st
          (frame-set-string! buf x yy (make-string w #\space) st))
        (draw-row (list-ref rows i) x yy w st))
      (loop (+ i 1) (+ yy 1)))))

(define (draw-header! buf x y w title col focused?)
  (define st
    (if (and focused? (equal? col *column*))
        (theme-scope "ui.text.focus")
        (theme-scope "ui.text.inactive")))
  (frame-set-string! buf x y (clip title w) (style-with-bold st)))

(define (log-render buf r focused?)
  (define x0 (area-x r))
  (define y0 (area-y r))
  (define w (area-width r))
  (define h (area-height r))
  (define bw (max 12 (quotient w 6)))
  (define dw (max 20 (quotient w 3)))
  (define lw (- w bw dw 2))
  (define lx (+ x0 bw 1))
  (define dx (+ lx lw 1))
  (define body-h (- h 1))
  (define sep (theme-scope "ui.window"))
  (let loop ([yy y0])
    (when (< yy (+ y0 h))
      (frame-set-string! buf (+ x0 bw) yy "│" sep)
      (frame-set-string! buf (+ lx lw) yy "│" sep)
      (loop (+ yy 1))))
  ;; Branches
  (draw-header! buf x0 y0 bw " Branches" 'branches focused?)
  (draw-list! buf x0 (+ y0 1) bw body-h 'branches *branches*
              (lambda (b x y w st)
                (define shown (or (equal? (car b) *ref*)
                                  (and (equal? (car b) "All") (equal? *ref* "--all"))
                                  (and (not *ref*) (cadr b))))
                (frame-set-string! buf x y
                                   (clip (string-append (if (cadr b) " ● " "   ") (car b)) w)
                                   (or st (theme-scope (if shown "ui.text.focus" "ui.text")))))
              focused?)
  ;; Log
  (draw-header! buf lx y0 lw
                (string-append " Log: "
                               (cond
                                 [(not *ref*) "HEAD"]
                                 [(equal? *ref* "--all") "all branches"]
                                 [else *ref*])
                               (if *loading* "  loading…" ""))
                'log focused?)
  (draw-list! buf lx (+ y0 1) lw body-h 'log *commits*
              (lambda (c x y w st)
                (define graph (car c))
                (define gw (min (string-length graph) w))
                (frame-set-string! buf x y (clip graph w) (or st (theme-scope "ui.virtual.indent-guide")))
                (when (cadr c)
                  (define rest-w (- w gw))
                  (define refs (list-ref c 2))
                  (define tail (string-append "  " (list-ref c 4) ", " (list-ref c 5)))
                  (define text
                    (string-append (cadr c) " " (if (equal? refs "") "" (string-append refs " ")) (list-ref c 3)))
                  (define tx (+ x gw))
                  (frame-set-string! buf tx y (clip (cadr c) rest-w) (or st (theme-scope "constant")))
                  (define after-hash (+ tx (string-length (cadr c)) 1))
                  (define avail (- (+ x w) after-hash))
                  (when (> avail 0)
                    (define refs-text (if (equal? refs "") "" (string-append refs " ")))
                    (frame-set-string! buf after-hash y (clip refs-text avail) (or st (theme-scope "keyword")))
                    (define sx (+ after-hash (string-length refs-text)))
                    (define savail (- (+ x w) sx))
                    (when (> savail 0)
                      (define subj (list-ref c 3))
                      (define full (string-append subj tail))
                      (frame-set-string! buf sx y (clip full savail) (or st (theme-scope "ui.text")))
                      (when (< (string-length subj) savail)
                        (frame-set-string! buf (+ sx (string-length subj)) y
                                           (clip tail (- savail (string-length subj)))
                                           (or st (theme-scope "comment"))))))))
              focused?)
  ;; Details
  (draw-header! buf dx y0 (- (+ x0 w) dx) " Details" 'details focused?)
  (draw-list! buf dx (+ y0 1) (- (+ x0 w) dx) body-h 'details *details*
              (lambda (line x y w st)
                (frame-set-string! buf x y (clip (expand-tabs line) w)
                                   (or st (theme-scope (detail-scope line)))))
              focused?))

(define (detail-scope line)
  (cond
    [(string-contains? line " | ") "ui.text"]
    [(string-contains? line "changed,") "comment"]
    [else "ui.text"]))

;; ---------------------------------------------------------------- keys

(define (rows-of col)
  (case col
    [(branches) *branches*]
    [(log) *commits*]
    [else *details*]))

(define (move! delta)
  (define n (length (rows-of *column*)))
  (when (> n 0)
    (define target (max 0 (min (- n 1) (+ (sel *column*) delta))))
    (if (equal? *column* 'log)
        (begin
          (set-sel! 'log (first-commit-row target (if (< delta 0) -1 1)))
          (load-details!))
        (set-sel! *column* target))))

(define (cycle! step)
  (define cols '(branches log details))
  (define i (let loop ([cs cols] [k 0]) (if (equal? (car cs) *column*) k (loop (cdr cs) (+ k 1)))))
  (set! *column* (list-ref cols (modulo (+ i step 3) 3))))

(define (enter!)
  (case *column*
    [(branches)
     (when (< (sel 'branches) (length *branches*))
       (define b (list-ref *branches* (sel 'branches)))
       (set! *ref* (if (equal? (car b) "All") "--all" (car b)))
       (set! *details-for* #false)
       (set! *column* 'log)
       (load-log!))]
    [(details) (open-detail-file!)]
    [else (cycle! 1)]))

;; A --stat line " path/to/file | 3 ++-" opens that file.
(define (open-detail-file!)
  (when (< (sel 'details) (length *details*))
    (define line (list-ref *details* (sel 'details)))
    (when (string-contains? line " | ")
      (define path (trim (car (split-many line " | "))))
      (unless (starts-with? path "...")
        (panel-focus-editor!)
        (helix.open (string-append (proc-workspace) "/" path))))))

(define (log-handle ev r)
  (define ch (key-event-char ev))
  (define page (max 1 (- (area-height r) 2)))
  (define shift? (odd? (quotient (or (key-event-modifier ev) 0) key-modifier-shift)))
  (cond
    [(mouse-event? ev)
     (define kind (event-mouse-kind ev))
     (cond
       [(equal? kind 10) (move! 3)]
       [(equal? kind 11) (move! -3)]
       [(equal? kind 0) (click! ev r)]
       [else void])]
    [(and (key-event-tab? ev) shift?) (cycle! -1)]
    [(key-event-tab? ev) (cycle! 1)]
    [(equal? ch #\l) (cycle! 1)]
    [(equal? ch #\h) (cycle! -1)]
    [(or (key-event-down? ev) (equal? ch #\j)) (move! 1)]
    [(or (key-event-up? ev) (equal? ch #\k)) (move! -1)]
    [(key-event-page-down? ev) (move! page)]
    [(key-event-page-up? ev) (move! (- page))]
    [(or (key-event-home? ev) (equal? ch #\g)) (move! (- (length (rows-of *column*))))]
    [(or (key-event-end? ev) (equal? ch #\G)) (move! (length (rows-of *column*)))]
    [(key-event-enter? ev) (enter!)]
    [(equal? ch #\r) (reload!)]
    [(key-event-escape? ev) (panel-focus-editor!)]
    [else void])
  #true)

;; A click picks the column under the mouse and the row in it.
(define (click! ev r)
  (define w (area-width r))
  (define bw (max 12 (quotient w 6)))
  (define dw (max 20 (quotient w 3)))
  (define lw (- w bw dw 2))
  (define col (- (event-mouse-col ev) (area-x r)))
  (define row (- (event-mouse-row ev) (area-y r) 1))
  (set! *column*
        (cond
          [(< col bw) 'branches]
          [(< col (+ bw 1 lw)) 'log]
          [else 'details]))
  (when (>= row 0)
    (define target (+ (top *column*) row))
    (when (< target (length (rows-of *column*)))
      (move! (- target (sel *column*))))))
