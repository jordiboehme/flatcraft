#!/bin/sh
# Fills the latest release and the star count into a staged copy of the website.
#
# usage: site-release.sh <staged site dir>
#
# index.html carries markers like <!--release:title-->Latest release<!--/release:title-->.
# The text between a start and an end marker is the fallback; this script
# replaces it with live values. With no release yet (the API answers 404) the
# release markers keep their fallback; the star count is filled either way.
# Only the staged copy is changed, never site/ itself.
#
# Inputs (environment):
#   GH_TOKEN      token for gh api (the workflow's GITHUB_TOKEN, contents: read)
#   REPO          owner/name, default jordiboehme/flatcraft
#   RELEASE_JSON  test only: read the release from this file instead of the API;
#                 the word "404" in place of a path means "no release"
#   SUMS_FILE     test only: read SHA256SUMS from this file instead of the API
#   STARS         test only: use this star count instead of the API ("" for none)
#
# Needs: POSIX sh, jq, awk, gh (not for tests).
set -eu

dir=${1:?usage: site-release.sh <staged site dir>}
page="$dir/index.html"
repo=${REPO:-jordiboehme/flatcraft}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/values"

# 0. The star count, as a plain number. Shown only when it is known and at
#    least 10; a tiny count on the button does more harm than good.
if [ "${STARS+set}" = set ]; then
  stars=$STARS
else
  stars=$(gh api "repos/$repo" --jq .stargazers_count)
fi
case "$stars" in
  '' | *[!0-9]*) ;;
  *) if [ "$stars" -ge 10 ]; then printf '%s' "$stars" >"$work/values/stars"; fi ;;
esac

# 1. The release, or nothing.
have_release=1
if [ -n "${RELEASE_JSON:-}" ]; then
  if [ "$RELEASE_JSON" = 404 ]; then
    have_release=0
  else
    cp "$RELEASE_JSON" "$work/release.json"
  fi
elif ! gh api "repos/$repo/releases/latest" >"$work/release.json" 2>"$work/err"; then
  if grep -q 'HTTP 404' "$work/err"; then
    have_release=0
  else
    cat "$work/err" >&2
    exit 1
  fi
fi

if [ "$have_release" = 1 ]; then
  # 2. SHA-256 per asset: the API's digest, else the line in SHA256SUMS.
  if jq -e '[.assets[] | select(.name != "SHA256SUMS") | .digest // "" | startswith("sha256:")] | all' \
    "$work/release.json" >/dev/null; then
    jq -r '.assets[] | select(.name != "SHA256SUMS") | "\(.digest | ltrimstr("sha256:"))  \(.name)"' \
      "$work/release.json" >"$work/sums"
  elif [ -n "${SUMS_FILE:-}" ]; then
    cp "$SUMS_FILE" "$work/sums"
  else
    id=$(jq -r '.assets[] | select(.name == "SHA256SUMS") | .id' "$work/release.json")
    if [ -n "$id" ]; then
      gh api -H 'Accept: application/octet-stream' "repos/$repo/releases/assets/$id" >"$work/sums"
    else
      : >"$work/sums"
    fi
  fi

  # 3. One file per marker key, holding the HTML that goes between its markers.
  jq -r '
    def size: if . >= 1000000 then "\(. / 100000 | floor / 10) MB"
              elif . >= 1000 then "\(. / 1000 | floor) KB"
              else "\(.) bytes" end;
    def day: fromdateiso8601 | strftime("%d %B %Y") | sub("^0"; "");
    "title\tFlatCraft \(.tag_name | @html) - released \(.published_at | day)",
    "notes\t<a href=\"\(.html_url | @html)\">Release notes</a>",
    (.assets[] | "size:\(.name)\t\(.size | size)")
  ' "$work/release.json" | while IFS="$(printf '\t')" read -r key value; do
    printf '%s' "$value" >"$work/values/$key"
  done
  if [ -s "$work/sums" ]; then
    {
      printf '<pre class="sums"><code>'
      sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' "$work/sums"
      printf '</code></pre>'
    } >"$work/values/sums"
  fi
fi

# 4. Replace the text between each pair of markers on a line. Keys and values
#    are literal text, never patterns.
awk -v dir="$work/values" '
  function value(key,   file, line, out, n) {
    file = dir "/" key
    out = ""; n = 0
    while ((getline line < file) > 0) { out = out (n++ ? "\n" : "") line }
    close(file)
    return n ? out : "\001"
  }
  {
    rest = $0; done = ""
    while ((s = index(rest, "<!--release:")) > 0) {
      head = substr(rest, 1, s - 1)
      tail = substr(rest, s + 12)
      e = index(tail, "-->")
      if (e == 0) break
      key = substr(tail, 1, e - 1)
      close_tag = "<!--/release:" key "-->"
      c = index(tail, close_tag)
      if (c == 0) break
      fallback = substr(tail, e + 3, c - e - 3)
      v = value(key)
      if (v == "\001") v = fallback
      done = done head "<!--release:" key "-->" v close_tag
      rest = substr(tail, c + length(close_tag))
    }
    print done rest
  }
' "$page" >"$work/index.html"
cp "$work/index.html" "$page"

if [ "$have_release" = 1 ]; then
  echo "site-release: filled in $(jq -r .tag_name "$work/release.json")."
else
  echo "site-release: no release yet, the release markers keep their fallback text."
fi
