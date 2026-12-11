#!/bin/sh
# Installs what Parhelion uses but does not build itself. make runs both parts;
# rerunning is safe, since anything already on the PATH is left alone.
#
#   install-tools.sh tools    language servers, linters and the debugger (no questions)
#   install-tools.sh panels   lazygit and omp for the Git and AI Chat panels (asks first)
#
# DRY_RUN=1 prints the install commands instead of running them.

set -u
cd "$HOME" || exit 1 # so rustup installs into your default toolchain, not this repo's

LOCAL_BIN="$HOME/.local/bin"
skipped=""

have() { command -v "$1" >/dev/null 2>&1; }
ok() { printf 'ok     %s\n' "$1"; }
skip() {
	skipped="$skipped
  $1"
}
run() {
	if [ -n "${DRY_RUN:-}" ]; then
		echo "would run: $*"
	else
		printf 'run    %s\n' "$*"
		"$@"
	fi
}
# Puts a binary that exists but is not on the PATH into ~/.local/bin.
link_local() {
	run mkdir -p "$LOCAL_BIN" && run ln -sfn "$2" "$LOCAL_BIN/$1"
}

tools() {
	echo "Language servers, linters and the debugger:"

	# Rust
	if rust-analyzer --version >/dev/null 2>&1; then
		ok rust-analyzer
	elif have rustup; then
		run rustup component add rust-analyzer || skip "rust-analyzer: 'rustup component add rust-analyzer' failed"
	else
		skip "rust-analyzer (Rust): install rustup from https://rustup.rs, then run make tools"
	fi

	# Python: ty for types and navigation, ruff for lint and format
	for t in ty ruff; do
		if have "$t"; then
			ok "$t"
		elif have uv; then
			run uv tool install "$t" || skip "$t: 'uv tool install $t' failed"
		elif have brew; then
			run brew install "$t" || skip "$t: 'brew install $t' failed"
		elif have pipx; then
			run pipx install "$t" || skip "$t: 'pipx install $t' failed"
		else
			skip "$t (Python): install uv (https://docs.astral.sh/uv/), then run make tools"
		fi
	done

	# TOML and Markdown
	if have taplo; then
		ok taplo
	elif have brew; then
		run brew install taplo || skip "taplo: 'brew install taplo' failed"
	else
		run cargo install taplo-cli --locked || skip "taplo (TOML): 'cargo install taplo-cli --locked' failed"
	fi
	if have marksman; then
		ok marksman
	elif have brew; then
		run brew install marksman || skip "marksman: 'brew install marksman' failed"
	else
		skip "marksman (Markdown): see https://github.com/artempyanykh/marksman/releases"
	fi

	# TypeScript and JavaScript, JSON, YAML, HTML and CSS, Bash: all from npm
	pkgs=""
	have typescript-language-server || pkgs="$pkgs typescript typescript-language-server"
	have vscode-json-language-server || pkgs="$pkgs vscode-langservers-extracted"
	have yaml-language-server || pkgs="$pkgs yaml-language-server"
	have bash-language-server || pkgs="$pkgs bash-language-server"
	if [ -z "$pkgs" ]; then
		ok "typescript, json, html, css, yaml and bash language servers"
	elif have npm; then
		# shellcheck disable=SC2086
		run npm install -g $pkgs || skip "npm install -g$pkgs failed (a system Node may need a Node version manager or sudo)"
	else
		skip "TypeScript, JavaScript, JSON, YAML, HTML, CSS, Bash: install Node.js (https://nodejs.org), then run make tools"
	fi

	# Go, only for people who have Go
	if have go; then
		if have gopls; then
			ok gopls
		else
			run go install golang.org/x/tools/gopls@latest || skip "gopls: 'go install golang.org/x/tools/gopls@latest' failed"
			have gopls || skip "gopls is in $(go env GOPATH)/bin; add that to your PATH"
		fi
	fi

	# C and C++, and the debugger. On macOS both come with the Command Line
	# Tools but are not on the PATH.
	if [ "$(uname)" = Darwin ]; then
		for t in clangd lldb-dap; do
			if have "$t"; then
				ok "$t"
			elif src=$(xcrun -f "$t" 2>/dev/null) && [ -n "$src" ]; then
				link_local "$t" "$src"
			else
				skip "$t: run xcode-select --install, then make tools"
			fi
		done
	else
		have clangd && ok clangd
		if have lldb-dap; then
			ok lldb-dap
		else
			# Distributions name it with its version (lldb-dap-18) or by its old name.
			src=$(ls /usr/bin/lldb-dap-[0-9]* /usr/lib/llvm-*/bin/lldb-dap /usr/bin/lldb-vscode* 2>/dev/null | sort -V | tail -n 1)
			if [ -n "$src" ]; then
				link_local lldb-dap "$src"
			else
				skip "lldb-dap (debugger): install your distribution's lldb package, version 18 or newer, then make tools"
			fi
		fi
	fi

	# Rust's own LLDB formatters, so the debugger shows a Vec or String by value.
	# Parhelion's Rust debug templates source this file. Rewritten when the
	# toolchain moves.
	py="$(rustc --print sysroot 2>/dev/null)/lib/rustlib/etc/lldb_lookup.py"
	if [ -f "$py" ]; then
		want="command script import \"$py\""
		if [ "$(cat "$HOME/.config/lldb/rust-init" 2>/dev/null)" = "$want" ]; then
			ok "Rust formatters for the debugger"
		elif [ -n "${DRY_RUN:-}" ]; then
			echo "would write: ~/.config/lldb/rust-init"
		else
			mkdir -p "$HOME/.config/lldb" && printf '%s\n' "$want" >"$HOME/.config/lldb/rust-init" &&
				echo "wrote  ~/.config/lldb/rust-init"
		fi
	fi

	case ":$PATH:" in
	*":$LOCAL_BIN:"*) ;;
	*) [ -d "$LOCAL_BIN" ] && skip "$LOCAL_BIN is not on your PATH, so what is linked there is not found. Add it." ;;
	esac

	if [ -n "$skipped" ]; then
		echo
		echo "Not installed:$skipped"
	fi
}

panels() {
	need=""
	have lazygit || need="$need lazygit"
	have omp || need="$need omp"
	if [ -z "$need" ]; then
		ok "lazygit and omp"
		return
	fi

	echo
	echo "Two panels run programs that are not installed:"
	case "$need" in *lazygit*) echo "  lazygit, for the Git panel (F2): https://github.com/jesseduffield/lazygit" ;; esac
	case "$need" in *omp*) echo "  omp, for the AI Chat panel (F5): https://omp.sh" ;; esac
	echo "Everything else works without them."

	if ! { true </dev/tty; } 2>/dev/null; then
		echo "Run make panels in a terminal to install them."
		return
	fi

	echo
	echo "This would run:"
	case "$need" in *lazygit*)
		if have brew; then
			echo "  brew install lazygit"
		else
			echo "  (lazygit: no Homebrew here; install it from the link above)"
		fi
		;;
	esac
	case "$need" in *omp*) echo "  curl -fsSL https://omp.sh/install | sh    (omp's own installer, into ~/.local/bin)" ;; esac
	printf 'Install them now? [y/N] '
	read -r answer </dev/tty || answer=""
	case "$answer" in
	[yY]*) ;;
	*)
		echo "Skipped. Run make panels any time to be asked again."
		return
		;;
	esac

	case "$need" in *lazygit*) have brew && { run brew install lazygit || echo "brew install lazygit failed"; } ;; esac
	case "$need" in *omp*) run sh -c 'curl -fsSL https://omp.sh/install | sh' || echo "the omp installer failed" ;; esac
}

case "${1:-}" in
tools) tools ;;
panels) panels ;;
*)
	echo "usage: $0 tools|panels" >&2
	exit 2
	;;
esac
