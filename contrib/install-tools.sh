#!/bin/sh
# Installs what Parhelion uses but does not build itself. make runs both parts;
# rerunning is safe, since anything already on the PATH is left alone.
#
#   install-tools.sh tools    language servers, linters and the debugger (no questions)
#   install-tools.sh panels   lazygit and omp for the Git and AI Chat panels (no questions)
#
# DRY_RUN=1 prints the install commands instead of running them.
# PANELS=no makes install-tools.sh panels only report what is missing.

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

# Downloads lazygit from its GitHub releases when Homebrew is not available:
# the official tarball for this OS and architecture, verified against the
# release's checksums.txt, unpacked into ~/.local/bin.
install_lazygit() {
	say_run() { printf 'run    %s\n' "$*"; }

	case "$(uname -s)" in
	Darwin) os=darwin ;;
	Linux) os=linux ;;
	*) skip "lazygit: unsupported OS; install from https://github.com/jesseduffield/lazygit/releases"; return ;;
	esac
	case "$(uname -m)" in
	arm64 | aarch64) arch=arm64 ;;
	x86_64 | amd64) arch=x86_64 ;;
	*) skip "lazygit: unsupported architecture; install from https://github.com/jesseduffield/lazygit/releases"; return ;;
	esac

	have curl || { skip "lazygit: curl not found; install from https://github.com/jesseduffield/lazygit/releases"; return; }
	have tar || { skip "lazygit: tar not found; install from https://github.com/jesseduffield/lazygit/releases"; return; }
	if have shasum; then
		cksum="shasum -a 256 -c"
	elif have sha256sum; then
		cksum="sha256sum -c"
	else
		skip "lazygit: no shasum or sha256sum found to verify the download; install from https://github.com/jesseduffield/lazygit/releases"
		return
	fi

	if [ -n "${DRY_RUN:-}" ]; then
		echo "would run: download lazygit for $os/$arch from https://github.com/jesseduffield/lazygit/releases/latest, verify its checksum, and install it into $LOCAL_BIN"
		return
	fi

	tmp=$(mktemp -d 2>/dev/null) || { skip "lazygit: could not create a temp dir; install from https://github.com/jesseduffield/lazygit/releases"; return; }

	say_run "curl -fsSL https://api.github.com/repos/jesseduffield/lazygit/releases/latest"
	version=$(curl -fsSL https://api.github.com/repos/jesseduffield/lazygit/releases/latest |
		grep -m1 '"tag_name"' | sed -E 's/.*"v?([^"]+)".*/\1/')
	if [ -z "$version" ]; then
		skip "lazygit: could not find the latest release; install from https://github.com/jesseduffield/lazygit/releases"
		rm -rf "$tmp"
		return
	fi

	asset="lazygit_${version}_${os}_${arch}.tar.gz"
	base="https://github.com/jesseduffield/lazygit/releases/download/v${version}"

	say_run "curl -fsSL -o $asset $base/$asset"
	if ! curl -fsSL -o "$tmp/$asset" "$base/$asset"; then
		skip "lazygit: download of $asset failed; get it from https://github.com/jesseduffield/lazygit/releases"
		rm -rf "$tmp"
		return
	fi
	say_run "curl -fsSL -o checksums.txt $base/checksums.txt"
	if ! curl -fsSL -o "$tmp/checksums.txt" "$base/checksums.txt"; then
		skip "lazygit: download of checksums.txt failed; get it from https://github.com/jesseduffield/lazygit/releases"
		rm -rf "$tmp"
		return
	fi
	say_run "$cksum (against checksums.txt)"
	if ! (cd "$tmp" && grep " $asset\$" checksums.txt | $cksum >/dev/null); then
		skip "lazygit: checksum did not match for $asset; not installed. Get it from https://github.com/jesseduffield/lazygit/releases"
		rm -rf "$tmp"
		return
	fi

	say_run "tar -xzf $asset"
	if ! tar -xzf "$tmp/$asset" -C "$tmp"; then
		skip "lazygit: could not extract $asset; get it from https://github.com/jesseduffield/lazygit/releases"
		rm -rf "$tmp"
		return
	fi

	say_run "install $tmp/lazygit -> $LOCAL_BIN/lazygit"
	if mkdir -p "$LOCAL_BIN" && mv "$tmp/lazygit" "$LOCAL_BIN/lazygit" && chmod +x "$LOCAL_BIN/lazygit"; then
		echo "installed lazygit -> $LOCAL_BIN/lazygit"
	else
		skip "lazygit: could not install it into $LOCAL_BIN; get it from https://github.com/jesseduffield/lazygit/releases"
	fi
	rm -rf "$tmp"
}

# lazygit and omp, for the Git and AI Chat panels. Installs whichever is
# missing; PANELS=no only reports what is missing.
panels() {
	if have lazygit; then
		ok lazygit
	elif [ "${PANELS:-}" = no ]; then
		echo "lazygit is not installed, for the Git panel (F2): https://github.com/jesseduffield/lazygit"
	elif have brew; then
		run brew install lazygit || skip "lazygit: 'brew install lazygit' failed"
	else
		install_lazygit
	fi

	if have omp; then
		ok omp
	elif [ "${PANELS:-}" = no ]; then
		echo "omp is not installed, for the AI Chat panel (F5): https://omp.sh"
	else
		run sh -c 'curl -fsSL https://omp.sh/install | sh'
		# A failed download still ends well here, so look for what it should have installed.
		[ -n "${DRY_RUN:-}" ] || have omp || [ -x "$LOCAL_BIN/omp" ] || skip "omp: its installer failed; see https://omp.sh"
	fi

	if [ "${PANELS:-}" = no ] && { ! have lazygit || ! have omp; }; then
		echo "make panels installs them."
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

case "${1:-}" in
tools) tools ;;
panels) panels ;;
*)
	echo "usage: $0 tools|panels" >&2
	exit 2
	;;
esac
