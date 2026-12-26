#!/bin/sh
# Sets up Parhelion's keys on macOS: installs Hammerspoon if it is missing and loads
# contrib/hammerspoon/init.lua from its config. `make keys` runs this, and `make` offers it.
#
# Asks first, adds one line to an existing Hammerspoon config and changes nothing else in it.
# Rerunning is safe. DRY_RUN=1 prints what would be done.

set -u

here=$(cd "$(dirname "$0")" && pwd)
script="$here/init.lua"
load="dofile(\"$script\")"
own="${XDG_CONFIG_HOME:-$HOME/.config}/parhelion/hammerspoon.lua"
init="$HOME/.hammerspoon/init.lua"

if [ "$(uname)" != Darwin ]; then
	exit 0
fi

# Hammerspoon can be told to keep its config somewhere else.
moved=$(defaults read org.hammerspoon.Hammerspoon MJConfigFile 2>/dev/null)
case "$moved" in
"~/"*) init="$HOME/${moved#"~/"}" ;;
/*) init="$moved" ;;
esac

if grep -q 'contrib/hammerspoon/init.lua' "$init" 2>/dev/null; then
	echo "ok     Hammerspoon loads Parhelion's keys"
	exit 0
fi

have_app() { [ -d /Applications/Hammerspoon.app ] || [ -d "$HOME/Applications/Hammerspoon.app" ]; }
do_it() {
	if [ -n "${DRY_RUN:-}" ]; then echo "would run: $*"; else "$@"; fi
}
add_line() {
	mkdir -p "$(dirname "$init")" && printf '%s\n' "-- Parhelion's keys" "$load" >>"$init"
}

echo
echo "Recommended: Parhelion's keys for macOS, with Hammerspoon (https://www.hammerspoon.org)."
echo "While Parhelion has focus, F1-F12 work without fn and Cmd keys such as Cmd+S and Cmd+K"
echo "reach it instead of your terminal. Nothing changes in other apps. This would:"
have_app || echo "  - install Hammerspoon with Homebrew"
echo "  - add one line to $init"
[ -e "$own" ] || echo "  - put a file for your own keys at $own"

if ! { true </dev/tty; } 2>/dev/null; then
	echo "Run make keys in a terminal to set them up."
	exit 0
fi
printf 'Set them up now? [Y/n] '
read -r answer </dev/tty || answer=n
case "$answer" in
[nN]*)
	echo "Skipped. Run make keys any time."
	exit 0
	;;
esac

if ! have_app; then
	if ! command -v brew >/dev/null 2>&1; then
		echo "No Homebrew here. Install Hammerspoon from https://www.hammerspoon.org, then run make keys again."
		exit 0
	fi
	do_it brew install --cask hammerspoon || {
		echo "Hammerspoon could not be installed. Get it from https://www.hammerspoon.org, then run make keys again."
		exit 0
	}
fi

if [ -L "$init" ]; then
	echo "$init is a link, so it was left alone. Add this line to it yourself:"
	echo "  $load"
else
	do_it add_line
fi
if [ ! -e "$own" ]; then
	do_it mkdir -p "$(dirname "$own")"
	do_it cp "$here/keys.example.lua" "$own"
fi
do_it open -a Hammerspoon

echo
echo "Two steps are left for you:"
echo "  1. Allow Hammerspoon in System Settings > Privacy & Security > Accessibility."
echo "  2. Choose Reload Config in Hammerspoon's menu bar menu."
echo "Your own keys go in $own"
