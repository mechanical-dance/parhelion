;; Bindings for the terminal library built into ph
;; (helix-term/src/commands/engine/steel/term).
(require-builtin parhelion/term)

(provide term/spawn
         term/write
         term/resize
         term/generation
         term/wait-change
         term/alive?
         term/exit-code
         term/kill
         term/rows
         term/cursor
         term/text
         term/title
         term/app-cursor?
         term/bracketed-paste?
         term/alternate-screen?
         term/mouse-mode
         term/mouse-encoding
         term/scroll
         term/scrollback
         ipc/listen
         ipc/path
         ipc/next
         ipc/reply
         ipc/close
         text/find-unique
         text/count)
