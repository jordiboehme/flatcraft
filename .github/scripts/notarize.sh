#!/bin/bash
# Sends one file to Apple's notary service and waits for the answer.
#
# usage: notarize.sh <zip or dmg>
#
# Environment (an App Store Connect API key, see docs/release.md):
#   ASC_KEY              path of the .p8 key file
#   APPLE_API_KEY_ID     the key's ID
#   APPLE_API_ISSUER_ID  the issuer ID
#
# On a rejection it prints Apple's log, which names the file and the reason,
# and fails.
set -euo pipefail

file=${1:?usage: notarize.sh <zip or dmg>}
: "${ASC_KEY:?ASC_KEY is not set}"
: "${APPLE_API_KEY_ID:?APPLE_API_KEY_ID is not set}"
: "${APPLE_API_ISSUER_ID:?APPLE_API_ISSUER_ID is not set}"

auth=(--key "$ASC_KEY" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID")
result=$(mktemp)
set +e
xcrun notarytool submit "$file" "${auth[@]}" --wait --timeout 30m --output-format json >"$result"
rc=$?
set -e
cat "$result"
echo
status=$(plutil -extract status raw -o - "$result" 2>/dev/null || echo unknown)
if [ "$rc" -ne 0 ] || [ "$status" != "Accepted" ]; then
  echo "::error::Notarization of $(basename "$file") failed (notarytool exit $rc, status $status)."
  id=$(plutil -extract id raw -o - "$result" 2>/dev/null || true)
  if [ -n "$id" ]; then
    xcrun notarytool log "$id" "${auth[@]}" || true
  fi
  rm -f "$result"
  exit 1
fi
rm -f "$result"
echo "notarize: $(basename "$file") accepted"
