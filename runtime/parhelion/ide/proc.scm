;; Run shell commands without blocking the editor.
;;
;; (proc-run cmd callback)        runs `sh -c cmd` on a native thread, then calls
;;                                (callback exit-code output) on the main thread
;;                                with the helix context available.
;; (proc-run-sync cmd)            runs it on the calling thread and returns
;;                                (cons exit-code output). Only for fast commands.
;;
;; stdout and stderr are merged. The exit code is recovered from a marker line
;; that the wrapper prints last, because Steel's wait->stdout drops it.

(require "helix/ext.scm")
(require "helix/misc.scm")
(require-builtin steel/process)

(provide proc-run
         proc-run-sync
         proc-quote
         proc-workspace)

(define *exit-marker* "\n::hx-exit=")

;;@doc
;; Quote a string for sh
(define (proc-quote s)
  (string-append "'" (string-replace s "'" "'\\''") "'"))

;; Directory commands run in: the workspace root helix found (the git repo).
(define (proc-workspace)
  (helix-find-workspace))

(define (wrap dir cmd)
  (string-append "cd "
                 (proc-quote dir)
                 " && { "
                 cmd
                 "\n} 2>&1; printf '"
                 "\\n::hx-exit=%s' \"$?\""))

(define (parse raw)
  (define idx (last-index-of raw *exit-marker*))
  (if idx
      (let ([code (string->number (trim (substring raw (+ idx (string-length *exit-marker*)))))]
            [out (substring raw 0 idx)])
        (cons (or code 1) (trim-end out)))
      (cons 1 raw)))

;; Index of the last occurrence of `needle` in `s`, or #false.
(define (last-index-of s needle)
  (define n (string-length needle))
  (let loop ([i (- (string-length s) n)])
    (cond
      [(< i 0) #false]
      [(equal? (substring s i (+ i n)) needle) i]
      [else (loop (- i 1))])))

(define (run-raw dir cmd)
  (~> (command "sh" (list "-c" (wrap dir cmd)))
      with-stdout-piped
      spawn-process
      Ok->value
      wait->stdout
      Ok->value))

;;@doc
;; Run `cmd` with sh in the workspace and return (exit-code . output)
(define (proc-run-sync cmd)
  (parse (run-raw (proc-workspace) cmd)))

;;@doc
;; Run `cmd` with sh in the workspace on a background thread, then call
;; (callback exit-code output) on the main thread
(define (proc-run cmd callback)
  (define dir (proc-workspace))
  (spawn-native-thread (lambda ()
                         (define result
                           (with-handler (lambda (e) (cons 1 (to-string e)))
                                         (parse (run-raw dir cmd))))
                         (hx.with-context (lambda () (callback (car result) (cdr result))))))
  ;; Not the thread handle: a caller's caller may show its result.
  void)
