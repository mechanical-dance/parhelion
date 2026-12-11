;; A small fuzzy picker in a popup, for menus of a few hundred entries at most
;; (Find Action, branch lists). Typing filters, the arrows move, Enter runs the
;; chosen entry's thunk once the popup has closed, and Esc closes it.
;;
;;   (picker-open! "Find Action" (list (picker-item "Commit…" "⌘K" thunk) ...))

(require "helix/components.scm")
(require "helix/misc.scm")

(provide picker-open!
         picker-item
         picker-open?)

(define NAME "ide-picker")

(define (picker-item label hint thunk)
  (list label hint thunk))
(define (item-label it) (car it))
(define (item-hint it) (cadr it))
(define (item-thunk it) (caddr it))

;; One picker at a time, so its state lives here.
(define *title* "")
(define *items* '())
(define *by-label* (hash))
(define *query* "")
(define *matches* '())
(define *selected* 0)
(define *top* 0)
(define *open* #false)
;; Where the list was drawn last frame, for the mouse and the cursor:
;; (x y w input-row list-row list-height).
(define *geom* #false)

(define (picker-open?) *open*)

(define (picker-open! title items)
  (set! *title* title)
  (set! *items* items)
  (set! *by-label* (items->hash items))
  (set! *query* "")
  (set! *selected* 0)
  (set! *top* 0)
  (refilter!)
  (when *open*
    (pop-last-component-by-name! NAME))
  (set! *open* #true)
  (push-component! (new-component! NAME
                                   #false
                                   picker-render
                                   (hash "handle_event" picker-handle "cursor" picker-cursor))))

(define (items->hash items)
  (let loop ([xs items] [h (hash)])
    (if (null? xs)
        h
        (loop (cdr xs) (hash-insert h (item-label (car xs)) (car xs))))))

(define (refilter!)
  (set! *matches*
        (if (equal? *query* "")
            *items*
            (map (lambda (label) (hash-ref *by-label* label))
                 (fuzzy-match *query* (map item-label *items*)))))
  (set! *selected* 0)
  (set! *top* 0))

;; ---------------------------------------------------------------- render

(define (clip s w)
  (cond
    [(<= w 0) ""]
    [(> (string-length s) w) (if (> w 1) (string-append (substring s 0 (- w 1)) "…") "…")]
    [else s]))

(define (picker-render state r buf)
  (define sw (area-width r))
  (define sh (area-height r))
  (define w (min 80 (max 20 (- sw 4))))
  (define x (+ (area-x r) (quotient (- sw w) 2)))
  (define y (+ (area-y r) (min 3 (quotient sh 8))))
  ;; Border, title row, input row, rule, then the list.
  (define list-h (max 1 (min (max 1 (length *matches*)) (- sh (- y (area-y r)) 6) 18)))
  (define h (+ list-h 4))
  (define outer (area x y w h))
  (define bg (theme-scope "ui.popup"))
  (buffer/clear-with buf outer bg)
  (block/render buf outer (make-block bg (theme-scope "ui.window") "all" "rounded"))
  (define ix (+ x 2))
  (define iw (- w 4))
  (frame-set-string! buf ix y (clip (string-append " " *title* " ") iw) (style-with-bold (theme-scope "ui.text")))
  (define count (string-append (number->string (length *matches*)) "/" (number->string (length *items*))))
  (frame-set-string! buf (+ x 1) (+ y 1) "› " (theme-scope "ui.text.focus"))
  (frame-set-string! buf (+ x 3) (+ y 1) (clip *query* (- w (string-length count) 6)) (theme-scope "ui.text"))
  (frame-set-string! buf (- (+ x w) (string-length count) 2) (+ y 1) count (theme-scope "comment"))
  (frame-set-string! buf (+ x 1) (+ y 2) (make-string (- w 2) #\─) (theme-scope "ui.window"))
  (set! *geom* (list x y w (+ y 1) (+ y 3) list-h))
  ;; Keep the selection in view.
  (when (< *selected* *top*) (set! *top* *selected*))
  (when (>= *selected* (+ *top* list-h)) (set! *top* (+ (- *selected* list-h) 1)))
  (if (null? *matches*)
      (frame-set-string! buf ix (+ y 3) "No match" (theme-scope "comment"))
      (let loop ([i *top*] [yy (+ y 3)])
        (when (and (< i (length *matches*)) (< yy (+ y 3 list-h)))
          (define it (list-ref *matches* i))
          (define sel? (= i *selected*))
          (define st (if sel? (theme-scope "ui.menu.selected") (theme-scope "ui.text")))
          (define hint (or (item-hint it) ""))
          (when sel?
            (frame-set-string! buf (+ x 1) yy (make-string (- w 2) #\space) st))
          (frame-set-string! buf ix yy (clip (item-label it) (- iw (string-length hint) 1)) st)
          (frame-set-string! buf (- (+ ix iw) (string-length hint)) yy hint
                             (if sel? st (theme-scope "comment")))
          (loop (+ i 1) (+ yy 1))))))

(define (picker-cursor state screen)
  (if *geom*
      (list (position (list-ref *geom* 3)
                      (+ (list-ref *geom* 0) 3 (min (string-length *query*) (- (list-ref *geom* 2) 10))))
            "bar")
      #false))

;; ---------------------------------------------------------------- events

(define (has-mod? mods m)
  (odd? (quotient (or mods 0) m)))

(define (close!)
  (set! *open* #false)
  (set! *geom* #false)
  event-result/close)

(define (run-selected!)
  (define it (and (< *selected* (length *matches*)) (list-ref *matches* *selected*)))
  (when it
    ;; After the popup is gone, so an action may push its own component.
    (enqueue-thread-local-callback (item-thunk it)))
  (close!))

(define (move! d)
  (define n (length *matches*))
  (when (> n 0)
    (set! *selected* (modulo (+ *selected* d) n))))

(define (page)
  (if *geom* (max 1 (list-ref *geom* 5)) 10))

(define (picker-handle state ev)
  (define ch (and (key-event? ev) (key-event-char ev)))
  (define mods (and (key-event? ev) (key-event-modifier ev)))
  (define ctrl? (has-mod? mods key-modifier-ctrl))
  (define alt? (has-mod? mods key-modifier-alt))
  (define super? (has-mod? mods key-modifier-super))
  (cond
    [(mouse-event? ev) (handle-mouse ev)]
    [(paste-event? ev)
     (set! *query* (string-append *query* (string-replace (paste-event-string ev) "\n" " ")))
     (refilter!)
     event-result/consume]
    [(not (key-event? ev)) event-result/consume]
    [(key-event-escape? ev) (close!)]
    [(and ctrl? (equal? ch #\c)) (close!)]
    [(key-event-enter? ev) (run-selected!)]
    [(or (key-event-down? ev) (and ctrl? (or (equal? ch #\n) (equal? ch #\j)))) (move! 1) event-result/consume]
    [(or (key-event-up? ev) (and ctrl? (or (equal? ch #\p) (equal? ch #\k)))) (move! -1) event-result/consume]
    [(and (key-event-tab? ev) (has-mod? mods key-modifier-shift)) (move! -1) event-result/consume]
    [(key-event-tab? ev) (move! 1) event-result/consume]
    [(key-event-page-down? ev)
     (set! *selected* (min (max 0 (- (length *matches*) 1)) (+ *selected* (page))))
     event-result/consume]
    [(key-event-page-up? ev) (set! *selected* (max 0 (- *selected* (page)))) event-result/consume]
    [(key-event-backspace? ev)
     (when (> (string-length *query*) 0)
       (set! *query*
             (if (or ctrl? alt?)
                 (drop-word *query*)
                 (substring *query* 0 (- (string-length *query*) 1))))
       (refilter!))
     event-result/consume]
    [(and ctrl? (equal? ch #\u)) (set! *query* "") (refilter!) event-result/consume]
    [(and ctrl? (equal? ch #\w)) (set! *query* (drop-word *query*)) (refilter!) event-result/consume]
    [(and ch (not ctrl?) (not alt?) (not super?))
     (set! *query* (string-append *query* (string ch)))
     (refilter!)
     event-result/consume]
    [else event-result/consume]))

;; Drop the last word and the spaces after it.
(define (drop-word s)
  (define t (trim-end s))
  (let loop ([i (string-length t)])
    (cond
      [(= i 0) ""]
      [(equal? (string-ref t (- i 1)) #\space) (substring t 0 i)]
      [else (loop (- i 1))])))

(define (handle-mouse ev)
  (define kind (event-mouse-kind ev))
  (cond
    [(not *geom*) event-result/consume]
    [(equal? kind 10) (move! 1) event-result/consume]
    [(equal? kind 11) (move! -1) event-result/consume]
    [(equal? kind 0)
     (define x (list-ref *geom* 0))
     (define w (list-ref *geom* 2))
     (define list-y (list-ref *geom* 4))
     (define row (- (event-mouse-row ev) list-y))
     (define col (event-mouse-col ev))
     (cond
       [(or (< col x) (>= col (+ x w)) (< (event-mouse-row ev) (list-ref *geom* 1))
            (>= row (list-ref *geom* 5)))
        (close!)]
       [(and (>= row 0) (< (+ *top* row) (length *matches*)))
        (set! *selected* (+ *top* row))
        (run-selected!)]
       [else event-result/consume])]
    [else event-result/consume]))
