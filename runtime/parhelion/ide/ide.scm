;; IDE commands: the tool-window panel and its tabs. helix.scm re-exports
;; these as typable commands.

(require "helix/misc.scm")
(require "parhelion/ide/panel.scm")
(require "parhelion/ide/problems.scm")
(require "parhelion/ide/git.scm")
(require "parhelion/ide/log.scm")
(require "parhelion/ide/agent.scm")
(require (prefix-in helix. "helix/commands.scm"))
(require "helix/editor.scm")

(provide ide-close
         ide-git-tab
         ide-shell-tab
         ide-problems-tab
         ide-log-tab
         ide-chat-tab
         term
         term-new
         panel-hide
         panel-hide-right
         panel-focus
         panel-next-tab
         panel-prev-tab
         panel-grow
         panel-shrink
         panel-close-tab)

;; Hammerspoon gives Cmd+[ / Cmd+] to Helix only while its panel has focus.
;; It learns that from a flag file named after this Zellij session and pane,
;; the pair `zellij action list-clients` reports for the focused pane.
(define (env name)
  (with-handler (lambda (e) #false) (env-var name)))

(define (focus-flag-path)
  (define session (env "ZELLIJ_SESSION_NAME"))
  (define pane (env "ZELLIJ_PANE_ID"))
  (define home (env "HOME"))
  (and session pane home
       (string-append home "/.cache/helix-ide/panel-focus/" session ".terminal_" pane)))

(define (ensure-dir! dir)
  (unless (path-exists? dir)
    (with-handler (lambda (e) void) (create-directory! dir))))

(define (write-focus-flag! focused?)
  (define path (focus-flag-path))
  (when path
    (with-handler
     (lambda (e) void)
     (if focused?
         (begin
           (ensure-dir! (string-append (env "HOME") "/.cache"))
           (ensure-dir! (string-append (env "HOME") "/.cache/helix-ide"))
           (ensure-dir! (string-append (env "HOME") "/.cache/helix-ide/panel-focus"))
           (unless (path-exists? path)
             (let ([out (open-output-file path)])
               (write-string "1" out)
               (close-output-port out))))
         (when (path-exists? path)
           (delete-file! path))))))

;; A flag left by a ph that quit while its panel had focus.
(write-focus-flag! #false)
(panel-set-focus-hook! write-focus-flag!)

(panel-add-term! "git" "Git" "F2" '("lazygit") "" 'hide)
(panel-add-term! "shell" "Terminal" "F3" '() "" 'close)
(panel-add-view! "problems" "Problems" "F4" problems-render problems-handle problems-on-show)
(panel-add-view! "log" "Log" "S-F2" log-render log-handle log-on-show)

;; The right-hand panel: AI chat, omp (oh-my-pi) in the workspace. A login
;; shell runs it, so it finds what your PATH finds. The helix-tools extension
;; gives it tools to read, edit and arrange the editor over the socket from
;; agent.scm.
(agent-start!)

(define chat-extension (helix-runtime-file "parhelion/ide/omp/helix-tools.ts"))

(define (shell-quote s)
  (string-append "'" (string-join (split-many s "'") "'\\''") "'"))

(define (parent-dir path)
  (let loop ([i (- (string-length path) 1)])
    (cond
      [(<= i 0) "/"]
      [(equal? (string-ref path i) #\/) (substring path 0 i)]
      [else (loop (- i 1))])))

;; The nearest directory at or above dir holding .git or .helix.
(define (project-root dir)
  (let loop ([d dir])
    (cond
      [(or (path-exists? (string-append d "/.git")) (path-exists? (string-append d "/.helix"))) d]
      [(or (equal? d "/") (equal? d "")) #false]
      [else (loop (parent-dir d))])))

;; Where the chat starts: the project of the file being edited, else the
;; editor's workspace (the directory ph was started in, outside a repository).
(define (chat-dir)
  (define file
    (with-handler (lambda (e) #false) (editor-document->path (editor->doc-id (editor-focus)))))
  (or (and file (project-root (parent-dir file))) (helix-find-workspace)))

(define (chat-command)
  (define sock (agent-socket-path))
  (if (and sock (path-exists? chat-extension))
      (string-append "HELIX_IDE_SOCKET=" (shell-quote sock) " exec omp -e " (shell-quote chat-extension))
      "exec omp"))

;; The cwd is worked out when the tab first starts, not at load time, so the
;; chat opens in the project of whatever file is open by then.
(define (add-chat-tab!)
  (panel-add-term-to! 'right
                      "chat"
                      "AI Chat"
                      "F5"
                      (lambda (dir) (list (or (env "SHELL") "/bin/zsh") "-lc" (chat-command)))
                      chat-dir
                      'hide))
(add-chat-tab!)

;; ---------------------------------------------------------------- remembered panels
;; Which tab each panel showed when ph last ran, so the tool windows come back
;; open. One line per visible panel: "<side> <tab id>", in
;; ~/.cache/helix-ide/panels-<workspace>. Written after any command that changes
;; it (Helix has no quit hook); read once at startup. Only the built-in tabs come
;; back; a `:term` tab does not, since its program is gone.

(define (panels-file)
  (string-append (env "HOME")
                 "/.cache/helix-ide/panels-"
                 (string-replace (helix-find-workspace) "/" "%")))

(define *panels-ready* #false)
(define *panels-written* #false)

(define (visible-panels)
  (filter (lambda (p) (and (cadr p) (list-ref p 4)))
          (car (panel-state))))

(define (panels-text)
  (string-append
   (string-join (map (lambda (p) (string-append (symbol->string (car p)) " " (list-ref p 4)))
                     (visible-panels))
                "\n")
   "\n"))

(define (panels-save!)
  (when *panels-ready*
    (define text (panels-text))
    (unless (equal? text *panels-written*)
      (with-handler
       (lambda (e) void)
       (ensure-dir! (string-append (env "HOME") "/.cache"))
       (ensure-dir! (string-append (env "HOME") "/.cache/helix-ide"))
       (let ([out (open-output-file (panels-file) #:exists 'truncate)])
         (write-string text out)
         (close-output-port out))
       (set! *panels-written* text)))))

(define (panels-restore!)
  (with-handler
   (lambda (e) void)
   (when (path-exists? (panels-file))
     (let* ([in (open-input-file (panels-file))]
            [text (read-port-to-string in)])
       (close-input-port in)
       (for-each (lambda (line)
                   (define parts (split-whitespace line))
                   (when (= (length parts) 2)
                     (define id (cadr parts))
                     (when (panel-has-tab? id)
                       (panel-show-tab! id))))
                 (split-many text "\n"))
       (panel-focus-editor!))))
  (set! *panels-written* (panels-text))
  (set! *panels-ready* #true))

(register-hook "post-command" (lambda (_) (panels-save!)))
(register-hook "terminal-focus-lost" (lambda () (panels-save!)))
(enqueue-thread-local-callback panels-restore!)

;;@doc
;; Show, focus or hide the Git tab (lazygit)
(define (ide-git-tab)
  (panel-toggle-tab! "git"))

;;@doc
;; Show, focus or hide the Terminal tab
(define (ide-shell-tab)
  (unless (panel-has-tab? "shell")
    (panel-add-term! "shell" "Terminal" "F3" '() "" 'close))
  (panel-toggle-tab! "shell"))

;;@doc
;; Show, focus or hide the Problems tab
(define (ide-problems-tab)
  (panel-toggle-tab! "problems"))

;;@doc
;; Show, focus or hide the Git log tab
(define (ide-log-tab)
  (panel-toggle-tab! "log"))

;;@doc
;; Show, focus or hide the AI Chat panel on the right
(define (ide-chat-tab)
  (unless (panel-has-tab? "chat")
    (add-chat-tab!))
  (panel-toggle-tab! "chat"))

;;@doc
;; Run a command in a new terminal tab: `:term htop`. With no command, a shell.
(define (term . args)
  (panel-term-command! args))

;;@doc
;; Open another shell tab
(define (term-new)
  (panel-term-new!))

;;@doc
;; Hide the focused tool-window panel, else the one last focused
(define (panel-hide)
  (panel-hide!))

;;@doc
;; Hide the right-hand panel
(define (panel-hide-right)
  (panel-hide-side! 'right))

;;@doc
;; Move focus between the editor and the tool-window panel
(define (panel-focus)
  (panel-focus-toggle!))

;;@doc
;; Next panel tab
(define (panel-next-tab)
  (panel-next-tab!))

;;@doc
;; Previous panel tab
(define (panel-prev-tab)
  (panel-prev-tab!))

;;@doc
;; Make the focused panel bigger
(define (panel-grow)
  (panel-resize! 3))

;;@doc
;; Make the focused panel smaller
(define (panel-shrink)
  (panel-resize! -3))

;;@doc
;; Close the active panel tab and end its program
(define (panel-close-tab)
  (when (panel-active-tab)
    (panel-close-tab! (panel-active-tab))))

;;@doc
;; Close the buffer, like Cmd+W. A commit or PR buffer is cancelled.
(define (ide-close)
  (if (git-scratch-path? (editor-document->path (editor->doc-id (editor-focus))))
      (git-scratch-cancel!)
      (helix.buffer-close))
  void)
