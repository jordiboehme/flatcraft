#!/bin/bash
# Prints the text of the main build's release page (Markdown): the build,
# a warning that it is not a release, and the changes since the newest v*
# tag before <commit>.
#
# usage:
#   main-build-notes.sh <build id> <commit> <owner/repo>
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: main-build-notes.sh <build id> <commit> <owner/repo>" >&2
  exit 2
fi
build="$1"
sha="$(git rev-parse "$2^{commit}")"
repo="$3"
sha7="$(git rev-parse --short=7 "$sha")"

cat <<TEXT
This is the newest build of main. Build \`$build\`, commit [$sha7](https://github.com/$repo/commit/$sha). It is not a release.

Use it to try a change before the next release. It can have bugs that a release does not have. It may also change your saved files in a way that the last release cannot read, so make a backup of your projects first.

When you report a bug, name the build. Help shows it.

TEXT

if base="$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$sha" 2>/dev/null)"; then
  echo "## Changes since $base"
  range=("$base..$sha")
else
  echo "## Changes"
  range=(-n 50 "$sha")
fi
echo
git log --no-merges --format='- %s' "${range[@]}"
