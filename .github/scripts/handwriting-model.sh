#!/bin/bash
# Fetches the handwriting model that the release packages ship with.
#
# usage: handwriting-model.sh [--check] [out folder]
#        (default folder: target/handwriting)
#
# With --check it downloads nothing and changes no content: it stops when the
# file is not there or has another sum. macos-app.sh uses that while the
# signing keychain is there.
#
# A file that is already there and has the right sum is kept. Else it is
# downloaded from the public releases of Gargot, without a token, into a
# temporary file. Only a file with the right SHA-256 gets the real name. It
# is data: nothing here runs it.
#
# A new model is a new release of Gargot with a new name. Change `name`,
# `url` and `sha256` here, and the name everywhere else that holds it (see
# docs/release.md).
#
# It runs on macOS (bash 3.2), Linux and Git Bash on Windows. It works in the
# repository root, so a relative out folder is taken from there.
set -euo pipefail

cd "$(dirname "$0")/../.."

name=ductus-base-1.fchw
url=https://github.com/jordiboehme/gargot/releases/download/model-ductus-base-1/ductus-base-1.fchw
sha256=8809b1fd281e7d27ce2fc771a75adbcb2a80c820534e70a6ad7c8cc655a4ffb7

# The SHA-256 of a file. It reads standard input, so the file's name is not
# part of the output.
sum_of() {
  local line
  if command -v sha256sum >/dev/null 2>&1; then
    line=$(sha256sum <"$1")
  else
    line=$(shasum -a 256 <"$1")
  fi
  echo "${line%% *}"
}

check=false
if [ "${1:-}" = "--check" ]; then
  check=true
  shift
fi
out=${1:-target/handwriting}
file="$out/$name"
# A move into a folder of that name would succeed and leave no model.
if [ -d "$file" ]; then
  echo "handwriting-model: $file is a folder, remove it first" >&2
  exit 1
fi

if [ -f "$file" ]; then
  have=$(sum_of "$file")
  if [ "$have" = "$sha256" ]; then
    chmod 644 "$file"
    echo "handwriting-model: $file is there"
    exit 0
  fi
  if [ "$check" = true ]; then
    echo "handwriting-model: $file has another sum, run .github/scripts/handwriting-model.sh first" >&2
    exit 1
  fi
  echo "handwriting-model: $file has another sum, fetching it again" >&2
  rm -f "$file"
fi
if [ "$check" = true ]; then
  echo "handwriting-model: $file is missing, run .github/scripts/handwriting-model.sh first" >&2
  exit 1
fi
mkdir -p -- "$out"

tmp=$(mktemp "$out/$name.XXXXXX")
trap 'rm -f "$tmp"' EXIT
curl --proto '=https' --tlsv1.2 -fsSL --retry 5 -o "$tmp" "$url"
have=$(sum_of "$tmp")
# This check is what stops a bad download, it must stay: with --retry, curl
# may return 0 on a 404 (seen with Apple's curl 8.14.1).
if [ "$have" != "$sha256" ]; then
  echo "handwriting-model: the download from $url has the sum $have, expected $sha256" >&2
  exit 1
fi
# mktemp makes the file for its owner only. Everybody who uses the computer
# must be able to read the installed one.
chmod 644 "$tmp"
mv -f "$tmp" "$file"
echo "handwriting-model: fetched $file"
