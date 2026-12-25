#!/bin/bash
# Packs a built Windows or Linux binary with the licence files.
#
# usage: pack.sh <binary> <name> <zip|tar.gz> <THIRD-PARTY-LICENSES.txt>
#
# Writes dist/<name>.<zip|tar.gz>. It holds the binary, LICENSE,
# handwriting/ (the handwriting model, fetched before by
# handwriting-model.sh into target/handwriting) and licenses/
# (THIRD-PARTY.txt, THIRD-PARTY-LICENSES.txt, OFL.txt and LUCIDE-LICENSE).
# A tar.gz holds them in one folder named <name>. A zip holds them at its
# top, because Windows' "Extract All" already makes a
# folder named after the zip.
#
# It works in the repository root, so relative paths are taken from there.
set -euo pipefail

cd "$(dirname "$0")/../.."

bin=${1:?usage: pack.sh <binary> <name> <zip|tar.gz> <THIRD-PARTY-LICENSES.txt>}
name=${2:?missing name}
ext=${3:?missing zip or tar.gz}
full=${4:?missing THIRD-PARTY-LICENSES.txt}

model=target/handwriting/ductus-base-1.fchw
if [ ! -f "$model" ]; then
  echo "pack: $model is missing, run .github/scripts/handwriting-model.sh first" >&2
  exit 1
fi

stage="dist/$name"
rm -rf "$stage"
mkdir -p "$stage/licenses" "$stage/handwriting"
cp "$bin" "$stage/"
cp "$model" "$stage/handwriting/"
cp LICENSE "$stage/LICENSE"
cp assets/licenses/THIRD-PARTY.txt "$stage/licenses/THIRD-PARTY.txt"
cp "$full" "$stage/licenses/THIRD-PARTY-LICENSES.txt"
cp assets/fonts/OFL.txt "$stage/licenses/OFL.txt"
cp assets/icons/LICENSE "$stage/licenses/LUCIDE-LICENSE"

cd dist
case "$ext" in
  zip)
    # PowerShell 7 when the image has it, else the built-in one.
    ps=$(command -v pwsh || command -v powershell)
    "$ps" -NoProfile -Command "Compress-Archive -Path '$name/*' -DestinationPath '$name.zip'"
    ;;
  tar.gz)
    tar -czf "$name.tar.gz" "$name"
    ;;
  *)
    echo "pack: unknown archive type $ext" >&2
    exit 1
    ;;
esac
ls -l "$name.$ext"
