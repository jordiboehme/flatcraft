#!/bin/bash
# Prints the build id that the release workflow passes to cargo as
# FLATCRAFT_BUILD. The app shows it in Help and About, and a main build also
# in the app bar (crates/flatcraft/src/ui/about.rs).
#
# usage:
#   build-id.sh main <commit>      main.<N>.<sha7>, N = commits since the
#                                  newest v* tag before <commit> (all
#                                  commits when there is no such tag)
#   build-id.sh release <commit>   <sha7>, for a release or a rehearsal
set -euo pipefail

kind="${1:-}"
commit="${2:-}"
if [ -z "$commit" ]; then
  echo "usage: build-id.sh main|release <commit>" >&2
  exit 2
fi
sha7="$(git rev-parse --short=7 "$commit^{commit}")"

case "$kind" in
  release)
    echo "$sha7"
    ;;
  main)
    if base="$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$commit" 2>/dev/null)"; then
      n="$(git rev-list --count "$base..$commit")"
    else
      n="$(git rev-list --count "$commit")"
    fi
    echo "main.$n.$sha7"
    ;;
  *)
    echo "build-id.sh: unknown kind '$kind', use main or release" >&2
    exit 2
    ;;
esac
