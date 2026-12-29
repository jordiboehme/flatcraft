# Making a release

The release workflow is `.github/workflows/release.yml`. It has three ways in: a rehearsal from main, a merge to main (the main build) and a tag push. All three build the same files on native runners.

| File | Platform | Runner |
|---|---|---|
| `FlatCraft-macos-universal.dmg` | macOS 11 or newer, Apple silicon and Intel, signed and notarized | `macos-26` (x86_64 is a cross build) |
| `FlatCraft-windows-x64.zip` | Windows x64, not signed | `windows-latest` |
| `FlatCraft-windows-arm64.zip` | Windows arm64, not signed | `windows-11-arm` |
| `FlatCraft-linux-x64.tar.gz` | Linux x64, glibc 2.35 or newer | `ubuntu-24.04`, in a `ubuntu:22.04` container |
| `FlatCraft-linux-arm64.tar.gz` | Linux arm64, glibc 2.35 or newer | `ubuntu-24.04-arm`, in a `ubuntu:22.04` container |
| `SHA256SUMS` | the SHA-256 of each file above | |

Linux builds inside an Ubuntu 22.04 container (pinned by digest) on a current runner. A binary needs the glibc it was linked against or newer, so 22.04's glibc 2.35 covers Ubuntu 22.04, Debian 12 and everything newer. The build checks that no glibc symbol is newer than 2.35. GitHub retires its own Ubuntu 22.04 runners in April 2027; the container does not depend on them.

Each archive holds the binary, `LICENSE`, `handwriting/` and `licenses/`. `handwriting/` holds the handwriting model (see [The handwriting model](#the-handwriting-model)).

`licenses/` holds:

- `THIRD-PARTY.txt`: the short list of crates with their licences, the same list the About window shows;
- `THIRD-PARTY-LICENSES.txt`: the full licence texts of every crate, written at release time by cargo-about 0.9.3 (the `licenses` job, configured in `assets/licenses/about.toml` and `about.hbs`);
- `OFL.txt` and `LUCIDE-LICENSE`: the licences of the IBM Plex fonts and the Lucide icons, which are built into the app.

A tar.gz has them in one folder named after the file. A zip has them at the top, because Windows makes that folder when it extracts. The Mac app has the same files in `Contents/Resources/licenses`, and the model in `Contents/Resources/handwriting`.

The asset names carry no version, so the website's links to `releases/latest/download/<name>` always find the newest release (see [site/README.md](site/README.md)). The names are made in one place, the "Asset names" step of the `prepare` job. A name change needs a change on the website too. The Homebrew cask points at the tag's own download path (`releases/download/v<version>/FlatCraft-macos-universal.dmg`), so each cask version keeps its file.

## The handwriting model

FlatCraft writes by hand with a model file that is not in git. It comes from a release of [Gargot](https://github.com/jordiboehme/gargot) and adds about 15 MB to every download. `.github/scripts/handwriting-model.sh` fetches it into `target/handwriting`. It keeps a file that is there and has the right SHA-256. Else it downloads the file without a token and gives it its name only when the sum is right. The `windows`, `linux` and `macos` jobs run it before they pack, and `macos-app.sh all` runs it for a local build. `pack.sh` runs it too, so it never packs a file with another sum. `macos-app.sh app` runs it with `--check`, which downloads nothing and stops when the file is missing or wrong. Pull requests do not need it: the tests use a tiny model of random numbers.

The app finds the file beside the binary, or in `Contents/Resources` on macOS. A debug build also looks in `target/handwriting`, so run the script once to write by hand with a debug build of your own.

**New files of Ductus.** A weekly job in the Gargot repository ("Upstream") opens an issue there when Ductus has new model files. Look for an open issue in Gargot before each release. A new model is taken only after Jordi has seen a new sample sheet.

To take a new model:

1. Gargot publishes it as a new release with a new file name.
2. In `.github/scripts/handwriting-model.sh`, change `name`, `url` and `sha256`.
3. Change the file name in `crates/flatcraft/src/handwriting_model.rs`, `pack.sh`, `macos-app.sh` and `tests/all/handwriting_model.rs`, which checks that they agree.
4. Update the part "Handwriting model" of `assets/licenses/THIRD-PARTY.txt` (its text is in `tests/all/licenses.rs`): the Ductus commit, the licence and the citation.
5. Look at the name inside the file (`name` in its header; it is `ductus-base` in `ductus-base-1.fchw`). Lines of 0.5.0 and the bundled samples find the built-in hand by that name alone. If a new model has another one, keep the old name known as the built-in hand in `crates/flatcraft-engine/src/handwriting/writer.rs` (`BUILT_IN_MODEL`), and change the sum in `tests/all/handwriting_model.rs`.

## Secrets

The secrets are environment secrets of the GitHub environment `release` (Settings > Environments > release). Only main and `v*` tags may use that environment.

Only three jobs declare `environment: release`: `prepare` (it checks that the secrets are there), `macos` (signing and notarization) and `cask` (the tap token). Every job that runs `cargo build` (and so runs build scripts and proc macros of the dependencies) has no secret: `windows`, `linux`, `licenses` and `macos-build`. The `macos` job builds nothing and runs no built code. It checks out a fresh tree for the scripts and gets the two Mac binaries from `macos-build` as an artifact, outside the checkout. Then it merges them with lipo, makes and signs the app, notarizes and staples the app, makes the DMG from the stapled app, and signs, notarizes and staples the DMG. That is two waits for Apple's notary service. The app carries its own ticket, so its first launch needs no network, also after Homebrew copies it out of the DMG.

A tag build also checks that the tagged commit is on main. That catches a tag on a feature branch by mistake. A tag ruleset ("release tags", target `refs/tags/v*`) restricts creation, update and deletion of these tags, so only the admin can push a `v*` tag.

Set a secret from a terminal; gh asks for the value, or reads it from stdin:

```sh
gh secret set APPLE_TEAM_ID --env release
base64 -i cert.p12 | gh secret set APPLE_CERTIFICATE_P12 --env release
gh secret set APPLE_API_KEY_P8 --env release < AuthKey_XXXXXXXXXX.p8
```

| Secret | What it holds |
|---|---|
| `APPLE_CERTIFICATE_P12` | The Developer ID Application certificate with its private key, exported as .p12, base64 encoded (`base64 -i cert.p12`) |
| `APPLE_CERTIFICATE_PASSWORD` | The password of that .p12 |
| `APPLE_TEAM_ID` | The Apple team ID (10 characters). The workflow picks the certificate of this team |
| `APPLE_API_KEY_P8` | An App Store Connect API key for notarytool, the .p8 file as plain PEM text |
| `APPLE_API_KEY_ID` | The ID of that key |
| `APPLE_API_ISSUER_ID` | The issuer ID shown above the key list in App Store Connect |
| `TAP_GITHUB_TOKEN` | A fine-grained token with Contents read and write on `jordiboehme/homebrew-tap` only |

The rules:

- A tag build needs all seven. Without them it stops in the first job, before anything is built.
- A rehearsal with all six Apple secrets signs and notarizes. Without any of them it builds unsigned files and says so in a notice. Only some of them is an error.
- A rehearsal never uses the tap token.

## Rehearse

Run it from main. It builds every platform, signs and notarizes the Mac app (when the secrets are set) and keeps the files as artifacts of the run for 14 days. It creates no tag, no release and no tap change.

```sh
gh workflow run release.yml --ref main
gh run watch
```

A run from any other branch fails at once. When `release-notes/v<version>.md` is missing, the rehearsal warns, since a tag would fail there.

Pull requests do not build the archives. Before a release, start the app from each archive of the rehearsal and write one line by hand.

To check the Mac app on your own Mac, download the DMG from the run, open it and start FlatCraft. A notarized app opens without a warning. `spctl --assess --type open --context context:primary-signature -v <dmg>` should say "accepted", and so should `spctl --assess --type execute -v /Applications/FlatCraft.app`. `xcrun stapler validate` works on both.

## Main builds

Every merge to main, except the merge of a release, builds the app again and puts it on one GitHub pre-release: [main build](https://github.com/jordiboehme/flatcraft/releases/tag/main-build). People can try a change there before the next release.

- A merge that changes only Markdown files, `docs/`, `site/` or the issue templates builds nothing.
- The job `main-build` deletes the release `main-build` with its tag and makes it again at the merged commit, with the page text (`.github/scripts/main-build-notes.sh`) and all six files. gh uploads the files to a draft and publishes it last. For a minute or two during an update the page is gone. The download links stay the same: `releases/download/main-build/<name>`.
- Moving the tag instead would fail after any merge that changes a workflow file, because GITHUB_TOKEN cannot have the `workflows` permission.
- Only the newest commit of main is published. A re-run of an older run builds but does not publish.
- The page is a pre-release and never becomes "latest". The website, the `releases/latest` links and the Homebrew cask stay on the last release.
- The Mac app is signed and notarized like a release.
- The build id is `main.<N>.<commit>`, where N counts the commits since the last `v*` tag (`.github/scripts/build-id.sh`). Help and About show it, and the app bar shows "v0.2.0 · main 14". A release and a rehearsal carry the short commit as their build id, and a local build says "dev".
- The merge of a release makes no main build: it sets a new version in `Cargo.toml` and brings `release-notes/v<version>.md`, and the tag builds the same commit right after. Until the next merge the page keeps the build from before the release.
- Main builds share one queue. A run that has started always finishes. When several merges wait, only the newest one runs.

## Release

1. Set the version in the root `Cargo.toml` (`[workspace.package]`). Run `cargo build` once, so `Cargo.lock` follows.
2. Write `release-notes/v<version>.md` (see [release-notes/README.md](../release-notes/README.md)). Its first line is a `# ` heading: the title of the release page. The whole file is the page.
3. Merge both into main. Rehearse once if anything in the build changed.
4. Tag the merge commit and push the tag:

   ```sh
   git switch main && git pull
   git tag -a v0.1.0 -m v0.1.0
   git push origin v0.1.0
   ```

The tag run then:

1. checks that the tag is `v` plus the version in `Cargo.toml`, that the tagged commit is on main, that the notes file exists and that every secret is set;
2. builds and packs every platform, signs, notarizes and staples the Mac app, then the DMG;
3. writes `SHA256SUMS`;
4. creates the GitHub release with the notes file as its body;
5. starts the Pages workflow, so the website shows the new version;
6. updates `Casks/flatcraft.rb` in `jordiboehme/homebrew-tap` (version, url and sha256).

A tag with a `-` is a pre-release, for example `v0.2.0-rc.1` for the version `0.2.0-rc.1`. It becomes a GitHub pre-release that is not marked "latest", so the website keeps the last real release. It does not start the Pages deploy and does not touch the cask. In the Mac app the bundle version is the number part only (`0.2.0`), because macOS takes only numbers and dots there.

Two tag runs never run at the same time: all tag builds share one concurrency group, so they cannot race on "latest" or on the tap.

A failed run can be started again with "Re-run failed jobs". The release step replaces the files of a release that already exists, and the cask step does nothing when the cask is already up to date.

A later fix to the release notes is a commit to the notes file on main. `release-notes.yml` copies it to the release page.

After the release, bring the repository's description, website and topics up to date with what the release can do:

```bash
gh repo view jordiboehme/flatcraft --json description,homepageUrl,repositoryTopics
gh repo edit jordiboehme/flatcraft --description "..." --add-topic <topic> --remove-topic <topic>
```

The description is short, in plain words and has no em-dash.

## The Mac app on your own Mac

`.github/scripts/macos-app.sh` makes the app and the DMG. The workflow calls it step by step. On a Mac with both Rust targets (`rustup target add aarch64-apple-darwin x86_64-apple-darwin`) one command does it all:

```sh
.github/scripts/macos-app.sh all
open target/macos/FlatCraft.app
```

It builds both architectures, merges them with `lipo`, makes `target/macos/FlatCraft.app` and `target/macos/FlatCraft-macos-universal.dmg`. Without `CODESIGN_IDENTITY` it signs ad hoc (`-`): fine on your own Mac, refused by Gatekeeper on others. With `CODESIGN_IDENTITY` set to a Developer ID Application identity (its name or its SHA-1 hash, as `security find-identity -v -p codesigning` shows them; the workflow uses the hash) it signs for real, with the hardened runtime and a secure timestamp. codesign is tried up to five times, since Apple's timestamp service sometimes fails.

The app does not register the `.flatcraft` document type yet, because FlatCraft does not open a file that Finder hands it. When it learns that, add `CFBundleDocumentTypes` to the Info.plist in the script, with the icon `assets/branding/icon/export/application-x-flatcraft.icns`.

## Windows notes

A release build of `flatcraft.exe` is a Windows GUI program (`windows_subsystem = "windows"` in `crates/flatcraft/src/main.rs`), so a double-click opens no console window. A debug build keeps the console.

- An MCP client starts `flatcraft mcp` with pipes for stdin and stdout. Windows gives a GUI program those pipes like any other program, so the MCP server works the same.
- When the app cannot start or stops on a bug, a message box says so (`crates/flatcraft/src/startup_error.rs`), and the error is still written to stderr. A headless `flatcraft mcp` shows no box: an agent reads its stderr.
- Started from a terminal without a redirect, the program attaches to that terminal's console, so `flatcraft --version`, `--help` and the logs show up there. The terminal does not wait for a GUI program, so the prompt may come back before the output.

`crates/flatcraft/build.rs` puts `assets/branding/icon/export/io.github.jordiboehme.flatcraft.ico` into the exe with embed-resource. It runs only when Windows builds for Windows (it needs the Windows SDK's resource compiler); a cross check from Linux or macOS builds without the icon.
