;; Git from inside Helix.
;;
;;   git-commit      Cmd+K        open a commit buffer; saving it commits
;;   git-push        Cmd+Shift+K  push, setting an upstream on first push
;;   git-pull        Cmd+T        pull, then reload open files
;;   git-pr          open a pull-request buffer; saving it runs gh pr create
;;   git-blame-line  who last changed the caret's line
;;
;; The status line shows the branch and the number of changed files. Pick what
;; it shows with (git-status-parts! '(branch changes push ahead-behind)) in
;; init.scm: push is a ✓ when in sync with the upstream, ahead-behind is ↑n ↓n.
;;
;; The commit and PR buffers live in the repo's git dir (.git/hx/). Text above
;; the scissors line is the message; the option lines below it can be edited.
;; Cmd+S runs it, Cmd+W cancels.

(require "helix/components.scm")
(require "helix/editor.scm")
(require "helix/misc.scm")
(require "helix/ext.scm")
(require (prefix-in helix. "helix/commands.scm"))
(require (prefix-in helix.static. "helix/static.scm"))
(require-builtin steel/time)
(require-builtin helix/core/text as text.)
(require "parhelion/ide/proc.scm")

(provide git-commit
         git-push
         git-pull
         git-pr
         git-blame-line
         git-refresh!
         git-status-parts!
         git-statusline
         git-scratch-path?
         git-scratch-cancel!
         git-parse-status
         git-parse-commit-buffer
         git-parse-pr-buffer)

;; ---------------------------------------------------------------- state

(define *parts* '(branch changes))
;; Latest `git status` summary: a hash, or #false outside a repo.
(define *status* #false)
(define *refreshing* #false)
;; Set while a push, pull or commit runs, shown in the status line.
(define *busy* #false)

;;@doc
;; Choose the git status line parts, from 'branch 'changes 'push 'ahead-behind
(define (git-status-parts! parts)
  (set! *parts* parts))

;;@doc
;; Choose the git status line parts: `:git-statusline branch changes push ahead-behind`
(define (git-statusline . parts)
  (set! *parts* (map string->symbol parts))
  void)

;; ---------------------------------------------------------------- status

;; Parse `git status --porcelain=v2 --branch` into a hash with
;; 'branch 'upstream 'ahead 'behind 'changes.
(define (git-parse-status out)
  (define lines (filter (lambda (l) (not (equal? l ""))) (split-many out "\n")))
  (define (header key)
    (define prefix (string-append "# " key " "))
    (define hit (filter (lambda (l) (starts-with? l prefix)) lines))
    (if (null? hit)
        #false
        (substring (car hit) (string-length prefix) (string-length (car hit)))))
  (define ab (header "branch.ab"))
  (define ab-parts (if ab (split-whitespace ab) '()))
  (define head (header "branch.head"))
  (define oid (header "branch.oid"))
  (hash 'branch
        (if (equal? head "(detached)")
            (if oid (substring oid 0 (min 8 (string-length oid))) "detached")
            (or head "?"))
        'upstream
        (header "branch.upstream")
        'ahead
        (if (null? ab-parts) 0 (abs (string->number (car ab-parts))))
        'behind
        (if (null? ab-parts) 0 (abs (string->number (cadr ab-parts))))
        'changes
        (length (filter (lambda (l) (not (starts-with? l "#"))) lines))))

;;@doc
;; Re-read the git status shown in the status line, in the background
(define (git-refresh!)
  (unless *refreshing*
    (set! *refreshing* #true)
    (proc-run "git status --porcelain=v2 --branch"
              (lambda (code out)
                (set! *refreshing* #false)
                (set! *status* (if (= code 0) (git-parse-status out) #false)))))
  void)

(define (status-spans doc-id focused?)
  (define st *status*)
  (cond
    [(not st) '()]
    [else
     ;; Each part is its own piece, with the status bar's " · " divider
     ;; between them (config.toml statusline.divider).
     (define spans '())
     (define (add! text scope)
       (unless (null? spans)
         (set! spans (cons (span DIVIDER (theme-scope "ui.statusline.separator")) spans)))
       (set! spans (cons (span text (theme-scope scope)) spans)))
     (when *busy*
       (add! *busy* "warning"))
     (when (member 'branch *parts*)
       (add! (string-append " " (hash-ref st 'branch)) "ui.statusline"))
     (when (and (member 'changes *parts*) (> (hash-ref st 'changes) 0))
       (add! (string-append "● " (number->string (hash-ref st 'changes))) "diff.delta"))
     (when (member 'ahead-behind *parts*)
       (when (> (hash-ref st 'ahead) 0)
         (add! (string-append "↑ " (number->string (hash-ref st 'ahead))) "diff.plus"))
       (when (> (hash-ref st 'behind) 0)
         (add! (string-append "↓ " (number->string (hash-ref st 'behind))) "diff.minus")))
     (when (member 'push *parts*)
       (cond
         [(not (hash-ref st 'upstream)) (add! "unpushed" "warning")]
         [(and (= (hash-ref st 'ahead) 0) (= (hash-ref st 'behind) 0)) (add! "✓" "diff.plus")]
         [(> (hash-ref st 'ahead) 0) (add! "push" "warning")]
         [else (add! "pull" "warning")]))
     (reverse spans)]))

(define DIVIDER " · ")

(push-status-element! "left" (status-element status-spans))

;; Refresh on save, when the terminal window regains focus, and every 10s.
(register-hook 'document-saved (lambda (doc-id) (git-refresh!)))
(register-hook 'terminal-focus-gained (lambda () (git-refresh!)))

(spawn-native-thread (lambda ()
                       (let loop ()
                         (time/sleep-ms 10000)
                         (hx.with-context git-refresh!)
                         (loop))))

(git-refresh!)

;; ---------------------------------------------------------------- helpers

(define *scissors* "# ------------------------ >8 ------------------------")
(define *pr-scissors* "<!-- >8")

(define (git-dir)
  (define r (proc-run-sync "git rev-parse --absolute-git-dir"))
  (if (= (car r) 0) (trim (cdr r)) #false))

(define (scratch-dir)
  (define d (git-dir))
  (and d (string-append d "/hx")))

(define (commit-path)
  (string-append (scratch-dir) "/COMMIT_EDITMSG"))

(define (pr-path)
  (string-append (scratch-dir) "/PR_EDITMSG.md"))

;; open-output-file refuses an existing file, so replace it.
(define (write-file! path text)
  (when (path-exists? path)
    (delete-file! path))
  (define p (open-output-file path))
  (write-string text p)
  (close-output-port p))

;; The saved text, from the editor: the hook can run before the file is on disk.
(define (doc-string doc-id)
  (text.rope->string (editor->text doc-id)))

(define (last-line s)
  (define ls (filter (lambda (l) (not (equal? (trim l) ""))) (split-many s "\n")))
  (if (null? ls) "" (trim (list-ref ls (- (length ls) 1)))))

(define (git-scratch-path? path)
  (and path
       (or (ends-with? path "/hx/COMMIT_EDITMSG") (ends-with? path "/hx/PR_EDITMSG.md"))))

;; Close the scratch buffer at `path` without saving, if it is open. Matched
;; on the file name, since the editor may hold a differently spelled path
;; (/tmp against /private/tmp).
(define (close-buffer! path)
  (define name (last-path-part path))
  (for-each (lambda (doc)
              (define p (editor-document->path doc))
              (when (and p (git-scratch-path? p) (equal? (last-path-part p) name))
                (helix.buffer-close! p)))
            (editor-all-documents)))

(define (last-path-part p)
  (define parts (split-many p "/"))
  (list-ref parts (- (length parts) 1)))

;;@doc
;; Close the focused commit or PR buffer without running it
(define (git-scratch-cancel!)
  (define path (editor-document->path (editor->doc-id (editor-focus))))
  (when (git-scratch-path? path)
    (helix.buffer-close!)
    (set-status! "Cancelled")))

(define (open-scratch! path text)
  (unless (path-exists? (scratch-dir))
    (create-directory! (scratch-dir)))
  (close-buffer! path)
  (write-file! path text)
  (helix.open path)
  (helix.static.goto_file_start))

(define (option-value lines key)
  (define prefix (string-append key ":"))
  (define hit
    (filter (lambda (l) (starts-with? l prefix))
            (map (lambda (l) (trim (trim-start-matches (trim l) "#"))) lines)))
  (if (null? hit)
      #false
      (trim (substring (car hit) (string-length prefix) (string-length (car hit))))))

(define (yes? v)
  (and v (member (string-downcase v) '("yes" "y" "true" "on" "x"))))

;; Text above the first line that starts with `marker`, trimmed; and the lines below.
(define (split-at-marker text marker)
  (define lines (split-many text "\n"))
  (let loop ([ls lines]
             [above '()])
    (cond
      [(null? ls) (cons (reverse above) '())]
      [(starts-with? (trim (car ls)) marker) (cons (reverse above) (cdr ls))]
      [else (loop (cdr ls) (cons (car ls) above))])))

(define (join-lines ls)
  (trim (string-join ls "\n")))

;; ---------------------------------------------------------------- commit

;; Parse a commit buffer into a hash: 'message 'amend 'push 'files.
(define (git-parse-commit-buffer text)
  (define parts (split-at-marker text *scissors*))
  (define below (cdr parts))
  (define files
    (filter-map (lambda (l)
                  (define t (trim (trim-start-matches (trim l) "#")))
                  (if (or (starts-with? t "[x] ") (starts-with? t "[X] "))
                      ;; After "[x] " comes git's two-letter status, a space, the path.
                      (let* ([rest (substring t 4 (string-length t))]
                             [path (trim (substring rest (min 3 (string-length rest)) (string-length rest)))]
                             [arrow (rename-target path)])
                        (unquote-path (or arrow path)))
                      #false))
                below))
  (hash 'message
        (join-lines (car parts))
        'amend
        (yes? (option-value below "Amend"))
        'push
        (yes? (option-value below "Push"))
        'files
        files))

(define (filter-map f ls)
  (filter (lambda (x) x) (map f ls)))

;; git quotes paths with unusual characters: "a\"b" gives a"b.
(define (unquote-path p)
  (if (and (> (string-length p) 1) (starts-with? p "\"") (ends-with? p "\""))
      (string-replace (string-replace (substring p 1 (- (string-length p) 1)) "\\\"" "\"") "\\\\" "\\")
      p))

;; "old -> new" gives "new".
(define (rename-target path)
  (define ps (split-many path " -> "))
  (if (> (length ps) 1) (list-ref ps (- (length ps) 1)) #false))

;;@doc
;; Open a commit buffer listing the changed files. Cmd+S commits, Cmd+W cancels.
(define (git-commit)
  (cond
    [(not (scratch-dir)) (set-status! "Not in a git repository")]
    [else
     (define r (proc-run-sync "git -c core.quotePath=false status --porcelain=v1 -uall"))
     (define changed (filter (lambda (l) (not (equal? l ""))) (split-many (cdr r) "\n")))
     (if (null? changed)
         (set-status! "Nothing to commit")
         (open-scratch!
          (commit-path)
          (string-append "\n\n"
                         *scissors*
                         "\n"
                         "# Write the message above. Everything below this line is ignored.\n"
                         "# Cmd+S commits, Cmd+W cancels.\n"
                         "#\n"
                         "# Amend: no\n"
                         "# Push: no\n"
                         "#\n"
                         "# Files: [x] is committed, [ ] is left out.\n"
                         (apply string-append (map (lambda (l) (string-append "# [x] " l "\n")) changed)))))])
  void)

(define (run-commit! doc-id path)
  (define c (git-parse-commit-buffer (doc-string doc-id)))
  (define files (hash-ref c 'files))
  (define message (hash-ref c 'message))
  (cond
    [(and (equal? message "") (not (hash-ref c 'amend)))
     (set-status! "Commit cancelled: the message is empty")]
    [(and (null? files) (not (hash-ref c 'amend)))
     (set-status! "Commit cancelled: no files are ticked")]
    [else
     (define msg-file (string-append (scratch-dir) "/COMMIT_MSG"))
     (write-file! msg-file (string-append message "\n"))
     (define quoted (string-join (map proc-quote files) " "))
     (define cmd
       (string-append (if (null? files) "" (string-append "git add -A -- " quoted " && "))
                      "git commit --cleanup=whitespace"
                      (if (hash-ref c 'amend) " --amend" "")
                      (if (equal? message "") " --no-edit" (string-append " -F " (proc-quote msg-file)))
                      (if (null? files) "" (string-append " -- " quoted))))
     (close-buffer! path)
     (set! *busy* "committing")
     (proc-run cmd
               (lambda (code out)
                 (set! *busy* #false)
                 (git-refresh!)
                 (if (= code 0)
                     (begin
                       (set-status! (string-append "Committed: " (first-line message)))
                       (when (hash-ref c 'push)
                         (git-push)))
                     (set-error! (string-append "Commit failed: " (last-line out))))))]))

(define (first-line s)
  (define ls (split-many s "\n"))
  (if (null? ls) "" (car ls)))

;; ---------------------------------------------------------------- push / pull

;;@doc
;; Push the current branch; the first push sets origin as its upstream
(define (git-push)
  (define st *status*)
  (define cmd
    (if (and st (hash-ref st 'upstream))
        "git push"
        "git push -u origin HEAD"))
  (set! *busy* "pushing")
  (set-status! "Pushing…")
  (proc-run cmd
            (lambda (code out)
              (set! *busy* #false)
              (git-refresh!)
              (if (= code 0)
                  (set-status! (string-append "Pushed: " (push-summary out)))
                  (set-error! (string-append "Push failed: " (last-line out))))))
  void)

;; The ref-update line of git push output, e.g. "abc..def  main -> main".
(define (push-summary out)
  (define ls
    (filter (lambda (l) (string-contains? l " -> ")) (split-many out "\n")))
  (cond
    [(string-contains? out "Everything up-to-date") "already up to date"]
    [(null? ls) (last-line out)]
    [else (trim (car ls))]))

;;@doc
;; Pull the current branch, then reload open files
(define (git-pull)
  (set! *busy* "pulling")
  (set-status! "Pulling…")
  (proc-run "git pull"
            (lambda (code out)
              (set! *busy* #false)
              (git-refresh!)
              (if (= code 0)
                  (begin
                    (helix.reload-all)
                    (set-status! (string-append "Pulled: " (last-line out))))
                  (set-error! (string-append "Pull failed: " (last-line out))))))
  void)

;; ---------------------------------------------------------------- blame

;;@doc
;; Show who last changed the caret's line
(define (git-blame-line)
  (define path (editor-document->path (editor->doc-id (editor-focus))))
  (define line (+ (get-current-line-number) 1))
  (if (not path)
      (set-status! "No file")
      (proc-run (string-append "git blame --porcelain -L "
                               (number->string line)
                               ","
                               (number->string line)
                               " -- "
                               (proc-quote path))
                (lambda (code out)
                  (if (= code 0)
                      (set-status! (blame-summary out))
                      (set-error! (string-append "Blame: " (last-line out)))))))
  void)

(define (get-current-line-number)
  (helix.static.get-current-line-number))

(define (blame-summary out)
  (define lines (split-many out "\n"))
  (define (field key)
    (define prefix (string-append key " "))
    (define hit (filter (lambda (l) (starts-with? l prefix)) lines))
    (if (null? hit) "" (substring (car hit) (string-length prefix) (string-length (car hit)))))
  (define sha (substring (car lines) 0 (min 8 (string-length (car lines)))))
  (if (starts-with? sha "00000000")
      "Not committed yet"
      (string-append sha
                     "  "
                     (field "author")
                     ", "
                     (days-ago (string->number (field "author-time")))
                     ": "
                     (field "summary"))))

(define (days-ago epoch)
  (if (not epoch)
      "?"
      (let ([days (quotient (- (now-seconds) epoch) 86400)])
        (cond
          [(<= days 0) "today"]
          [(= days 1) "yesterday"]
          [else (string-append (number->string days) " days ago")]))))

(define (now-seconds)
  (inexact->exact (floor (/ (current-inexact-milliseconds) 1000))))

;; ---------------------------------------------------------------- pull request

;; Parse a PR buffer into a hash: 'title 'body 'draft 'base.
(define (git-parse-pr-buffer text)
  (define parts (split-at-marker text *pr-scissors*))
  (define above (car parts))
  ;; The title is the first non-blank line, the body is the rest.
  (define rest
    (let loop ([ls above])
      (cond
        [(null? ls) '()]
        [(equal? (trim (car ls)) "") (loop (cdr ls))]
        [else ls])))
  (hash 'title
        (if (null? rest) "" (trim (trim-start-matches (trim (car rest)) "#")))
        'body
        (if (null? rest) "" (join-lines (cdr rest)))
        'draft
        (yes? (option-value (cdr parts) "Draft"))
        'base
        (or (option-value (cdr parts) "Base") "")))

(define (default-branch)
  (define r (proc-run-sync "git symbolic-ref --quiet --short refs/remotes/origin/HEAD"))
  (if (= (car r) 0)
      (trim-start-matches (trim (cdr r)) "origin/")
      "main"))

;;@doc
;; Open a pull-request buffer filled from the branch's commits. Cmd+S runs
;; gh pr create, Cmd+W cancels.
(define (git-pr)
  (cond
    [(not (scratch-dir)) (set-status! "Not in a git repository")]
    [else
     (define base (default-branch))
     (define log
       (proc-run-sync (string-append "git log --reverse --format='%s%x1f%b%x1e' origin/"
                                     base
                                     "..HEAD 2>/dev/null || git log -1 --format='%s%x1f%b%x1e'")))
     (define commits
       (filter (lambda (c) (not (equal? (trim c) "")))
               (split-many (cdr log) (string (integer->char 30)))))
     (define (subject c)
       (trim (car (split-many c (string (integer->char 31))))))
     (define (body c)
       (define ps (split-many c (string (integer->char 31))))
       (if (> (length ps) 1) (trim (cadr ps)) ""))
     (define title (if (null? commits) "" (subject (car commits))))
     (define text
       (cond
         [(null? commits) ""]
         [(= (length commits) 1) (body (car commits))]
         [else (string-join (map (lambda (c) (string-append "- " (subject c))) commits) "\n")]))
     (open-scratch! (pr-path)
                    (string-append "# "
                                   title
                                   "\n\n"
                                   ;; No body: one blank line before the marker, not three.
                                   (if (equal? text "") "" (string-append text "\n\n"))
                                   *pr-scissors*
                                   " Everything from this line down is ignored.\n"
                                   "The first line is the title (its # is dropped), the rest is the body.\n"
                                   "Cmd+S pushes the branch if needed and runs gh pr create. Cmd+W cancels.\n"
                                   "\n"
                                   "Draft: no\n"
                                   "Base: "
                                   base
                                   "\n"
                                   "-->\n"))])
  void)

(define (run-pr! doc-id path)
  (define pr (git-parse-pr-buffer (doc-string doc-id)))
  (cond
    [(equal? (hash-ref pr 'title) "") (set-status! "Pull request cancelled: the title is empty")]
    [else
     (define body-file (string-append (scratch-dir) "/PR_BODY.md"))
     (write-file! body-file (hash-ref pr 'body))
     (define st *status*)
     (define push
       (if (and st (hash-ref st 'upstream) (= (hash-ref st 'ahead) 0))
           ""
           "git push -u origin HEAD && "))
     (define cmd
       (string-append push
                      "gh pr create --title "
                      (proc-quote (hash-ref pr 'title))
                      " --body-file "
                      (proc-quote body-file)
                      (if (equal? (hash-ref pr 'base) "")
                          ""
                          (string-append " --base " (proc-quote (hash-ref pr 'base))))
                      (if (hash-ref pr 'draft) " --draft" "")))
     (close-buffer! path)
     (set! *busy* "creating PR")
     (set-status! "Creating pull request…")
     (proc-run cmd
               (lambda (code out)
                 (set! *busy* #false)
                 (git-refresh!)
                 (if (= code 0)
                     (set-status! (string-append (if (hash-ref pr 'draft) "Draft PR: " "PR: ")
                                                 (last-line out)))
                     (set-error! (string-append "gh pr create failed: " (last-line out))))))]))

;; ---------------------------------------------------------------- save hook

(register-hook 'document-saved
                (lambda (doc-id)
                  (define path (editor-document->path doc-id))
                  (cond
                    [(and path (ends-with? path "/hx/COMMIT_EDITMSG")) (run-commit! doc-id path)]
                    [(and path (ends-with? path "/hx/PR_EDITMSG.md")) (run-pr! doc-id path)]
                    [else void])))
