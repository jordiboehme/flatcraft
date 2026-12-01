# flatcraft.diy

The FlatCraft website lives in [`site/`](../../site) at the repository root. Plain HTML, CSS and
a little vanilla JavaScript: no build step, no framework and no requests to other servers (no
CDN, no web fonts from elsewhere, no analytics). GitHub Pages serves that folder as it is. This
page and [SCREENSHOTS.md](SCREENSHOTS.md) live here, outside `site/`, so they are not published.

## Files

All paths are inside `site/`.

| Path | What it is |
|---|---|
| `index.html` | The landing page |
| `404.html` | The page for a missing address. It uses root paths (`/assets/...`), since it is served for any path |
| `assets/css/site.css` | All styles. The colour tokens are at the top, for both themes (see Colours below) |
| `assets/js/site.js` | The theme toggle, the picture swap, the download button, the agent setup paths per system, the copy buttons and the phone menu |
| `assets/fonts/` | IBM Plex Sans and IBM Plex Mono: IBM's own split woff2 files (Latin1 and Latin2), unchanged, with `OFL.txt` |
| `assets/icons/lucide.svg` | A sprite of Lucide icons (1.79.0, unchanged paths), with `LICENSE` (ISC) |
| `assets/img/` | The temporary mark, the touch icon and the social image |
| `assets/shots/` | Screenshot slots, light and dark. See [SCREENSHOTS.md](SCREENSHOTS.md) |
| `favicon.svg` | The favicon (the temporary mark) |
| `CNAME` | `flatcraft.diy` |

The GitHub buttons use GitHub's mark (octicons `mark-github`, v19.33.0, MIT) inline, as
GitHub's logo guidelines allow for a link to a repository.

The fonts come from the release zips named in `assets/fonts/README.md` at the repository root
(`@ibm/plex-sans@1.3.6` and `@ibm/plex-mono@2.5.0`, same checksums), path
`fonts/split/woff2/`. Plex has the Reserved Font Name "Plex", so the files are used as IBM ships
them, not subset by us.

## Preview locally

```sh
python3 -m http.server -d site   # from the repository root
```

Then open http://localhost:8000. The local server has no custom 404; open
http://localhost:8000/404.html to see that page.

## Theme

The site follows the system theme (`prefers-color-scheme`). The toggle in the header stores a
choice in `localStorage` under `flatcraft-theme`. A small script in the `<head>` sets
`data-theme` on `<html>` before the first paint, so there is no flash of the wrong theme. The
screenshots follow the toggle too: `site.js` switches every `<source data-theme-source>`. The
hero picture is above the fold, so a small inline script right after it switches its source
at once, before the deferred `site.js` has loaded.

## Colours

The brand colours are mat `#0E3533`, mat-deep `#0A2120`, mat-line `#7FE0D2`, paper `#F3ECDD`,
paper-bright `#FBF8F1`, teal `#2BB3A3` and the cut magenta `#FF3D8B`. Magenta is kept for three
things: the primary button (dark text `#2B0616` on it, never white), the cut-line motif (the
dashed lines and the cut in the knife drawing) and the accent in the hero headline, plus
"Craft" in the wordmark, as on the banner. Step numbers,
tags and list markers are dim text, not magenta.

Text and thin lines use inks that reach at least 4.5:1 on their ground:

| Use | Light theme | Dark theme |
|---|---|---|
| Magenta text | `#B0145A` | `#FF8DBB` |
| Magenta thin lines | `#B0145A` | `#FF8DBB` |
| "Craft" in the wordmark (19.2px bold, large text) | `#B0145A` | `#FF3D8B` (5.0:1) |
| Magenta on the mat (agents band) | `#FF7AB0` | `#FF7AB0` |
| Teal text and links | `#0A7468` | `#7FE0D2` |
| Focus ring | `#0A7468` | `#7FE0D2` (`#7FE0D2` on the mat in both) |

Magenta and teal are close in lightness, so the knife drawing tells the cut and the holder path
apart by width and dash, not by colour alone.

## Downloads: the asset-name contract

The download links never name a version. They use GitHub's stable "latest" URLs,
`https://github.com/jordiboehme/flatcraft/releases/latest/download/<asset>`, so they always
point at the newest release. The release workflow must publish exactly these asset names:

| Platform | Asset |
|---|---|
| macOS, universal (Apple silicon and Intel), signed and notarized | `FlatCraft-macos-universal.dmg` |
| Windows x64 | `FlatCraft-windows-x64.zip` |
| Windows arm64 | `FlatCraft-windows-arm64.zip` |
| Linux x64 | `FlatCraft-linux-x64.tar.gz` |
| Linux arm64 | `FlatCraft-linux-arm64.tar.gz` |
| Checksums (`sha256sum` format: hash, two spaces, name) | `SHA256SUMS` |
| Homebrew | `brew install --cask jordiboehme/tap/flatcraft` |

Renaming an asset breaks the website's links. Change both together.

The agents section shows the path to the `flatcraft` binary for each system, in the Claude Code
command and in the JSON config: `/Applications/FlatCraft.app/Contents/MacOS/flatcraft` on macOS,
`C:\Users\you\FlatCraft\flatcraft.exe` on Windows and `/home/you/FlatCraft/flatcraft` on Linux.
The paths live in `site.js` (the macOS one also in `index.html`) and must match the release
packaging.

## Release data at deploy time

`site/index.html` has markers around the parts that depend on the release:

| Marker | Fallback (no release yet) | Filled in |
|---|---|---|
| `<!--release:title-->Latest release<!--/release:title-->` | "Latest release" | "FlatCraft v0.1.0 - released 5 March 2027" |
| `<!--release:notes-->...<!--/release:notes-->` | a link to `releases/latest` | a link to the release's own page (`html_url`) |
| `<!--release:size:<asset>--><!--/release:size:<asset>-->` | empty, hidden by CSS | the file size, for example "48.2 MB" |
| `<!--release:sums--><!--/release:sums-->` | empty | a `<pre>` with one SHA-256 per file, inside the Checksums disclosure |
| `<!--release:stars--><!--/release:stars-->` | empty, hidden by CSS | the repository's `stargazers_count` on the "Star on GitHub" button; filled even before the first release, left empty below 10 |

The star count comes from `gh api repos/jordiboehme/flatcraft` at deploy time, so it is as fresh as the last deploy. The browser never asks GitHub for it.

The deploy job copies `site/` to a temporary folder and runs `.github/scripts/site-release.sh`
on the copy. The script (POSIX sh, jq and awk, nothing else) reads
`gh api repos/jordiboehme/flatcraft/releases/latest` with the job's token (`contents: read`):
the tag, the published date, `html_url`, and each asset's name, size and `digest`. When an asset
has no digest, it reads the hashes from the `SHA256SUMS` asset instead. It replaces only the text
between each pair of markers, HTML-escaped. When the API answers 404 (no release yet), the
script changes nothing and the page keeps its fallback text. Any other API error fails the job,
so a broken token never publishes a half-filled page. The repository files are never changed,
and nothing is fetched by the browser at run time.

A marker pair must stay on one line. A new marker needs a value in the script; an unknown key
keeps its fallback.

Test it locally without the API:

```sh
cp -R site /tmp/site-test
RELEASE_JSON=release.json sh .github/scripts/site-release.sh /tmp/site-test   # a saved API answer
RELEASE_JSON=404 sh .github/scripts/site-release.sh /tmp/site-test            # no release yet
```

`SUMS_FILE=<file>` stands in for the `SHA256SUMS` download and `STARS=<n>` for the star count in a test (`STARS=` means no count; a count below 10 is left out too).

## Deploy

`.github/workflows/pages.yml` deploys on:

- a push to `main` that changes `site/**`, the script or the workflow;
- a published release (`release: published`), so the version and sizes show up right away;
- demand from the Actions tab (Run workflow).

It always builds from `main` (a release event checks out `main`, not the tag). It uses the
official `actions/configure-pages`, `actions/upload-pages-artifact` and `actions/deploy-pages`,
pinned by commit SHA, into the `github-pages` environment.

Two things for the release workflow:

- A release created with the workflow's own `GITHUB_TOKEN` does not start other workflows, so
  `release: published` would not fire. Either create the release with a GitHub App or personal
  token, or end the release workflow with `gh workflow run pages.yml --ref main` (a
  `workflow_dispatch` is allowed with `GITHUB_TOKEN`; the job then needs `actions: write`).
- The `github-pages` environment only accepts deployments from allowed branches. The release
  event runs with the tag as its ref, so either allow the release tags (for example `v*`) under
  Settings > Environments > github-pages > Deployment branches and tags, or use the
  `workflow_dispatch` route above, which runs on `main`.

## One-time setup (repository owner)

1. **Pages source.** Repository Settings > Pages > Build and deployment > Source: **GitHub Actions**.
2. **Verify the domain** (before the custom domain, so nobody else can claim it). Your profile
   Settings (not the repository's) > Pages > Add a domain > `flatcraft.diy`. GitHub shows a TXT
   record named `_github-pages-challenge-jordiboehme.flatcraft.diy` with a value. Add it at the
   DNS provider, wait until it resolves, then click Verify. Keep the record afterwards.

   ```sh
   dig _github-pages-challenge-jordiboehme.flatcraft.diy +nostats +nocomments +nocmd TXT
   ```

3. **DNS records** at the provider for `flatcraft.diy`. Remove any default records the provider
   set for the apex first, and do not use a wildcard record.

   | Name | Type | Value |
   |---|---|---|
   | `@` (apex) | A | `185.199.108.153` |
   | `@` | A | `185.199.109.153` |
   | `@` | A | `185.199.110.153` |
   | `@` | A | `185.199.111.153` |
   | `@` | AAAA | `2606:50c0:8000::153` |
   | `@` | AAAA | `2606:50c0:8001::153` |
   | `@` | AAAA | `2606:50c0:8002::153` |
   | `@` | AAAA | `2606:50c0:8003::153` |
   | `www` | CNAME | `jordiboehme.github.io` |

   Check them:

   ```sh
   dig flatcraft.diy +noall +answer -t A
   dig flatcraft.diy +noall +answer -t AAAA
   dig www.flatcraft.diy +noall +answer -t CNAME
   ```

4. **Custom domain.** Repository Settings > Pages > Custom domain: `flatcraft.diy`, Save. With
   GitHub Actions as the source, this setting is what counts: GitHub ignores the `CNAME` file
   for Actions deploys. The file stays here as a record of the domain and for a branch deploy.
   With the apex as the custom domain and `www` pointing to the Pages host, GitHub redirects
   `www.flatcraft.diy` to `flatcraft.diy`.
5. **HTTPS.** When the DNS check in Settings > Pages is green, tick **Enforce HTTPS**. The
   certificate can take up to 24 hours.
6. **First deploy.** Merge a change under `site/`, or run the Pages workflow by hand.

The values above match the GitHub docs of December 2026:
[Managing a custom domain](https://docs.github.com/en/pages/configuring-a-custom-domain-for-your-github-pages-site/managing-a-custom-domain-for-your-github-pages-site)
and
[Verifying your custom domain](https://docs.github.com/en/pages/configuring-a-custom-domain-for-your-github-pages-site/verifying-your-custom-domain-for-github-pages).

## Before a change goes live

- Look at both themes, at desktop and at phone width (390 px). Nothing may scroll sideways.
- No em-dash in the text (use "-"), and no third-party request.
- A new picture needs alt text; a new screenshot slot needs a light and a dark file and a row in
  [SCREENSHOTS.md](SCREENSHOTS.md).
