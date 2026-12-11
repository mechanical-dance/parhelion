;; Parhelion's bundled init: runs after helix.scm and before your own
;; ~/.config/helix/init.scm. Set PARHELION_IDE=0 to start without the IDE layer.
(require "parhelion/session.scm")
(require "helix/misc.scm")

;; Reopen the workspace session once ph has opened the files it was started with.
(enqueue-thread-local-callback session-restore!)
