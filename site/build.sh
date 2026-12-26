#!/bin/sh
# Builds the website into site/out: the landing page, and the documentation in docs/.
# Needs mdBook (https://rust-lang.github.io/mdBook/). Look at it with:
#   python3 -m http.server -d site/out
set -eu
cd "$(dirname "$0")"
rm -rf out
mkdir -p out/media
cp index.html style.css out/
cp media/*.svg media/*.png media/*.webp out/media/
"${MDBOOK:-mdbook}" build docs -d "$PWD/out/docs"
# The quickstart used to be here.
cat >out/QUICKSTART.html <<'EOF'
<!DOCTYPE html>
<meta charset="utf-8">
<title>Parhelion quickstart</title>
<meta http-equiv="refresh" content="0; url=docs/quickstart.html">
<link rel="canonical" href="https://mechanical-dance.github.io/parhelion/docs/quickstart.html">
<a href="docs/quickstart.html">The quickstart has moved here.</a>
EOF
