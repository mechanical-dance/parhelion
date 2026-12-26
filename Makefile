# Build and install Parhelion from this checkout. Run `make` from the repo root.
#
#   make            build ph, link the runtime, fetch and build the grammars,
#                   install language servers, linters and the debugger, and
#                   lazygit and omp
#   make tools      only the language servers, linters and debugger
#   make panels     only lazygit and omp (skip with PANELS=no)
#   make keys       on macOS: Parhelion's keys, with Hammerspoon. Asks first;
#                   make offers it too (skip with KEYS=no)
#   make update     pull this checkout, then the same as make
#   make uninstall  remove ph and the runtime link
#
# ph goes in Cargo's bin directory (~/.cargo/bin unless CARGO_HOME says
# otherwise). The runtime link is ~/.config/parhelion/runtime, or under
# XDG_CONFIG_HOME when that is set: themes, grammars and queries are read
# from there.

SHELL     := /bin/sh
REPO      := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))
CARGO_HOME ?= $(HOME)/.cargo
BIN       := $(CARGO_HOME)/bin
CONFIG    := $(or $(XDG_CONFIG_HOME),$(HOME)/.config)/parhelion
RUNTIME   := $(CONFIG)/runtime

.PHONY: all install check build link grammars tools panels keys update uninstall help

all: install

install: check build link grammars tools panels
	@if [ "$(KEYS)" != no ]; then sh "$(REPO)/contrib/hammerspoon/setup.sh"; fi
	@echo
	@echo "Parhelion is installed: $(BIN)/ph"
	@case ":$$PATH:" in *":$(BIN):"*) ;; *) \
	  echo; \
	  echo "$(BIN) is not on your PATH. Add this to your shell's startup file:"; \
	  echo "  export PATH=\"$(BIN):\$$PATH\"";; \
	esac
	@echo
	@echo "Open a project with: ph /path/to/project"

check:
	@command -v cargo >/dev/null 2>&1 || { \
	  echo "cargo not found. Install Rust with rustup (https://rustup.rs), open a new shell, then run make again."; exit 1; }
	@command -v rustup >/dev/null 2>&1 || \
	  echo "warning: rustup not found. This repo pins its Rust version in rust-toolchain.toml, which only rustup reads."
	@command -v cc >/dev/null 2>&1 || { \
	  echo "No C compiler (cc) found. On macOS run: xcode-select --install. On Linux install build-essential or your distro's equivalent."; exit 1; }
	@command -v git >/dev/null 2>&1 || { echo "git not found; the grammars are fetched with it."; exit 1; }

build:
	cd "$(REPO)" && cargo install --path helix-term --locked --force

# Links the runtime unless something other than a link is already there, which
# is left alone (it may be a runtime you copied in yourself).
link:
	@mkdir -p "$(CONFIG)"
	@if [ -e "$(RUNTIME)" ] && [ ! -L "$(RUNTIME)" ]; then \
	  echo "$(RUNTIME) exists and is not a link, so it was left alone."; \
	  echo "Move it aside, then run make again: mv \"$(RUNTIME)\" \"$(RUNTIME).bak\""; \
	  exit 1; \
	fi
	@ln -sfn "$(REPO)/runtime" "$(RUNTIME)"
	@echo "linked $(RUNTIME) -> $(REPO)/runtime"

grammars:
	"$(BIN)/ph" --grammar fetch
	"$(BIN)/ph" --grammar build

# Language servers, linters and the debugger. Installed without asking; what
# cannot be installed is listed at the end and does not stop make.
tools:
	@sh "$(REPO)/contrib/install-tools.sh" tools

# lazygit and omp, which the Git and AI Chat panels run. Installs whichever
# is missing; PANELS=no only reports what is missing.
panels:
	@sh "$(REPO)/contrib/install-tools.sh" panels

# F1-F12 without fn, and Cmd keys the terminal would keep for itself.
keys:
	@sh "$(REPO)/contrib/hammerspoon/setup.sh"

update:
	git -C "$(REPO)" pull --ff-only
	@$(MAKE) --no-print-directory -C "$(REPO)" install

uninstall:
	-cargo uninstall helix-term
	@if [ "$$(readlink "$(RUNTIME)" 2>/dev/null)" = "$(REPO)/runtime" ]; then rm -f "$(RUNTIME)" && echo "removed $(RUNTIME)"; fi

help:
	@sed -n '1,16p' "$(firstword $(MAKEFILE_LIST))"
