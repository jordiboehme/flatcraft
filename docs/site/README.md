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
| `assets/css/site.css` | All styles. The colour tokens are at the top, for both themes |
| `assets/js/site.js` | The theme toggle, the picture swap, the download button and the phone menu |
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

## Deploy

`.github/workflows/pages.yml` deploys `site/` on every push to `main` that changes `site/**`
(or the workflow), and on demand from the Actions tab (Run workflow). It uses the official
`actions/configure-pages`, `actions/upload-pages-artifact` and `actions/deploy-pages`, pinned by
commit SHA, into the `github-pages` environment.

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
