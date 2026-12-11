;; IntelliJ-style caret moves for insert mode.
;;
;; Many terminals send Option+Left/Right as ESC b / ESC f and Cmd+Left/Right as
;; Ctrl-A / Ctrl-E; bind those to these commands in insert mode if yours does
;; (they are not bound by default). Helix's own word motions select a
;; range and leave the insert point one character short of the word end, so these
;; move a plain caret instead:
;;
;;   caret-word-right  to the end of the current or next word
;;   caret-word-left   to the start of the current or previous word
;;   caret-line-start  to the first non-blank character, or column 0 if already there
;;   caret-line-end    to the end of the line
;;
;; Characters fall in three classes, as in IntelliJ: word (letters, digits, _),
;; blank (spaces, tabs, newlines) and punctuation. A move skips blanks, then one
;; run of a single class.

(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))
(require "helix/editor.scm")
(require "helix/misc.scm")
(require-builtin helix/core/text as text.)

(provide caret-word-right
         caret-word-left
         caret-line-start
         caret-line-end
         caret-text
         caret-pos
         caret-set!)

(define (caret-text)
  (editor->text (editor->doc-id (editor-focus))))

(define (caret-pos)
  (cursor-position))

;; Put a collapsed caret at character index `pos`.
(define (caret-set! pos)
  (helix.static.set-current-selection-object! (helix.static.range->selection (helix.static.range pos
                                                                                                pos))))

(define (char-class c)
  (cond
    [(or (char-word-ish? c) (char-digit? c) (equal? c #\_)) 'word]
    [(char-whitespace? c) 'blank]
    [else 'punct]))


;; Steel has no char-alphabetic?. Letters are told apart from punctuation by case:
;; a char with distinct upper and lower forms is a letter. Non-ASCII without case
;; (CJK and the like) also counts as a word char.
(define (char-word-ish? c)
  (or (not (equal? (char-upcase c) (char-downcase c)))
      (> (char->integer c) 127)))

;; Index of the first char at or after `i` whose class is not `cls`.
(define (skip-forward text i len cls)
  (if (and (< i len) (equal? (char-class (text.rope-char-ref text i)) cls))
      (skip-forward text (+ i 1) len cls)
      i))

;; Index just after the last char before `i` whose class is not `cls`.
(define (skip-backward text i cls)
  (if (and (> i 0) (equal? (char-class (text.rope-char-ref text (- i 1))) cls))
      (skip-backward text (- i 1) cls)
      i))

;;@doc
;; Move the caret to the end of the current or next word
(define (caret-word-right)
  (define text (caret-text))
  (define len (text.rope-len-chars text))
  (define start (skip-forward text (caret-pos) len 'blank))
  (caret-set! (if (< start len)
                  (skip-forward text start len (char-class (text.rope-char-ref text start)))
                  len)))

;;@doc
;; Move the caret to the start of the current or previous word
(define (caret-word-left)
  (define text (caret-text))
  (define end (skip-backward text (caret-pos) 'blank))
  (caret-set! (if (> end 0)
                  (skip-backward text end (char-class (text.rope-char-ref text (- end 1))))
                  0)))

;; Character index of the end of line `line`, before its line break.
(define (line-end-index text line)
  (define next (if (< (+ line 1) (text.rope-len-lines text))
                   (text.rope-line->char text (+ line 1))
                   (text.rope-len-chars text)))
  (let loop ([i next])
    (if (and (> i (text.rope-line->char text line))
             (let ([c (text.rope-char-ref text (- i 1))]) (or (equal? c #\newline) (equal? c #\return))))
        (loop (- i 1))
        i)))

;;@doc
;; Move the caret to the first non-blank character of the line, or to column 0 if it is already there
(define (caret-line-start)
  (define text (caret-text))
  (define pos (caret-pos))
  (define line (text.rope-char->line text pos))
  (define start (text.rope-line->char text line))
  (define end (line-end-index text line))
  (define first-non-blank
    (let loop ([i start])
      (if (and (< i end) (equal? (char-class (text.rope-char-ref text i)) 'blank)) (loop (+ i 1)) i)))
  (caret-set! (if (equal? pos first-non-blank) start first-non-blank)))

;;@doc
;; Move the caret to the end of the line
(define (caret-line-end)
  (define text (caret-text))
  (caret-set! (line-end-index text (text.rope-char->line text (caret-pos)))))
