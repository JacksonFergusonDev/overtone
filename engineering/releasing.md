# Releasing Overtone

A release is one pushed tag. [`.github/workflows/release.yml`](../.github/workflows/release.yml) verifies the tag and changelog via `ci-cd-release-infrastructure`, reruns CI on the tagged commit, and builds the macOS and Linux apps, the CLI, and the Linux home server in parallel, each for Arm and x86_64. Once all checks and builds pass, it publishes a GitHub release with `latest.json` and updates the Homebrew formula. Nothing about a version is edited by hand.

## Cutting a release

Before tagging, use the [short verification pass](manual-verification.md#short-verification-pass) to select the manual checks for the builds and workflows in this release.

1. Each user-visible change adds a note file to [`changelog.d/`](../changelog.d/README.md) in the same commit. Before releasing, read them all with `just gather-notes --dry-run`, compare them with `git log --oneline $(git describe --tags --abbrev=0)..` (once a first tag exists) and add a note file for any missing `feat` or `fix`. To reword or reorder the notes as a whole, run `just gather-notes`, which moves them under **Unreleased** in [`CHANGELOG.md`](../CHANGELOG.md) and pushes that to `main`, then edit them there.
2. On `main`, run `just release 0.1.0` (or `patch`, `minor`, `major`) with Git hooks installed (`prek install`). Preflight checks that the checkout is clean and matches `origin/main`, the manifests agree, there are unreleased notes, and the requested version is unused in the changelog and in local and remote tags.
3. If note files are waiting, it gathers them into `CHANGELOG.md`, deletes them, and pushes that to `main` as its own commit, because the release script starts only from a checkout that matches `origin/main`. If that push fails, `main` goes back to where it was ([why it works this way](decisions/changelog-notes.md)).
4. The script updates `Cargo.toml`, `Cargo.lock`, `app/package.json`, `app/src-tauri/tauri.conf.json`, and `CHANGELOG.md`, commits `chore(release): v0.1.0`, creates an annotated `v0.1.0` tag, and pushes `main` and the tag together in one atomic push. If any step fails or is interrupted, it removes the tag and resets to the starting commit.

Add `--dry-run` to run preflight, print the release notes including the waiting note files, and change nothing. Add `--no-push` to stop after committing and tagging. `--no-push` refuses to start while note files are waiting, because gathering them pushes to `main`: run `just gather-notes` first.

To test a release build without publishing, run the **Release** workflow manually from the Actions tab (`gh workflow run release.yml --ref BRANCH`). Dry runs check that manifests agree, rerun CI, build the app and CLIs without the real signing keys, take the release notes from **Unreleased** plus the waiting note files, write `latest.json` and the rendered Homebrew formula, and upload them as workflow artifacts without publishing or pushing to the tap. Pull requests don't start one automatically, because a dry run holds most of the account's macOS runners for a long time and a real release publishes nothing until every build has passed. Run one by hand before merging a change to how releases are built.

A version with a hyphen, such as `0.2.0-beta.1`, is published as a prerelease. Prereleases are never marked latest and do not update Homebrew, so the in-app updater keeps offering the newest stable version.

## What a release contains

| File | Used by |
| --- | --- |
| `Overtone_<version>_apple-silicon.dmg` and `Overtone_<version>_intel.dmg` | Direct macOS downloads, one per chip. Each has only its own code, ffmpeg, and Beat This! model. |
| `Overtone_<version>_<chip>.app.tar.gz` and `.sig` | The in-app updater, verified against `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json`. |
| `latest.json` | The updater manifest read from `releases/latest/download/latest.json`. It points each Mac chip at its own archive, and each Linux chip at its `.deb` or AppImage (`linux-x86_64-deb`, `linux-x86_64-appimage`, and so on), so an update keeps the kind of package that was installed. |
| `Overtone_<version>_linux-x86_64.deb` and `Overtone_<version>_linux-arm64.deb`, and an `.AppImage` of each | Direct Linux downloads. Each has its own ffmpeg and the Beat This! model. The `.sig` beside each is for the updater. |
| `overtone-ffmpeg-source-<version>.tar` | The source archives and build script of the LGPL ffmpeg inside the app. The license requires offering them, so never publish the app without this file. |
| `overtone-cli-<version>-<target>.tar.gz` and `.sha256` | Homebrew (`Formula/overtone-cli.rb`, Mac only) and manual CLI installs, for both Mac and both Linux chips. Each archive contains `overtone-cli` and `LICENSE`. |
| `overtone-server-<version>-<target>.tar.gz` and `.sha256` | The home server for both Linux chips, with its systemd unit and example settings ([user guide](../docs/home-server.md#install), [packaging](decisions/home-server-packaging.md)). |

## What an Android prerelease contains

Android builds don't wait for a release. When a push to `main` changes the app or a crate it uses, the **Android APK** workflow ([`android.yml`](../.github/workflows/android.yml)) builds an arm64 APK and publishes it as a prerelease tagged `android-<versionCode>`, with `overtone-aarch64.apk`, a copy named with the version code, and a `latest.json` that the phone's **App updates** card reads. It keeps the two newest and deletes older ones with their tags. Prereleases never become the latest release, so the desktop updater ignores them.

The signing keys are listed under [Android prereleases](#android-prereleases).

## Track map models

Track maps on Linux, Windows, Android, and Macs without Apple's Music Understanding download four Open-Unmix `umxhq` ONNX models (about 142 MB) from the `models-umxhq-v1` release on first use, plus `yamnet.onnx` from its pinned Hugging Face commit. The app checks every file against the BLAKE3 hash pinned in [`activity.rs`](../crates/audio/src/analysis/activity.rs), so the release must hold exactly those bytes.

Publish them once, before the first release that maps tracks on those platforms, by running the **Track map models** workflow (`gh workflow run models.yml`). It exports the models with [`export_umxhq_onnx.py`](../scripts/export_umxhq_onnx.py) and the pinned `umxhq` uv group, stops unless all four hashes match the pins, and creates `models-umxhq-v1` as a prerelease so it never becomes the latest release the updater reads. Rerunning it only uploads missing files and fails rather than replace one that differs.

To change the models, export them, pin the new hashes in `activity.rs`, and publish to a new tag (`models-umxhq-v2`) in `DEFAULT_UMX_BASE_URL` and the workflow's `TAG`, so installed copies keep downloading the files they pin.

## Secrets

### Desktop and CLI releases

Add these to the `release` environment, under **Settings > Environments**, except `TAP_GITHUB_TOKEN`, which is a repository secret under **Settings > Secrets and variables > Actions** because a called workflow uses it. Only `v*` tags can use the environment, so other branches can't read the keys, and a dry run signs the app ad hoc and its updates with a throwaway key.

| Secret | Needed for | Without it |
| --- | --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | Signing update archives | Real releases fail; dry runs sign with a throwaway key. |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Password for the updater key, if encrypted | Leave unset if the key has no password. |
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` | Developer ID signing | The app is signed ad hoc and macOS Gatekeeper requires allowing it in **System Settings > Privacy & Security**. |
| `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` | Apple notarization (`APPLE_PASSWORD` is an app-specific password) | The app is not notarized. |
| `TAP_GITHUB_TOKEN` | Pushing `Formula/overtone-cli.rb` to `JacksonFergusonDev/homebrew-tap` | The Homebrew tap push is skipped with a warning. Use a fine-grained token with **Contents: read and write** on the tap only. |

### Generating the updater signing key

Before cutting the first release (`v0.1.0`):

1. Generate the keypair locally: `pnpm --dir app exec tauri signer generate -w ~/.tauri/overtone-updater.key`.
2. Store the contents of `~/.tauri/overtone-updater.key` in the `release` environment as the secret `TAURI_SIGNING_PRIVATE_KEY` (and its password in `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, if you set one).
3. Copy the contents of `~/.tauri/overtone-updater.key.pub` into `plugins.updater.pubkey` in [`app/src-tauri/tauri.conf.json`](../app/src-tauri/tauri.conf.json).

### Android prereleases

[`android.yml`](../.github/workflows/android.yml) publishes a prerelease for each `main` build that changes the Android app. Only `main` can use its two environments. Pull request builds sign with a throwaway key, because they run new dependency code before anyone reviews it, so their APK can't be installed over a published build.

| Secret | Environment | Needed for |
| --- | --- | --- |
| `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD` | `android-signing` | Signing the APK. Without all four, nothing is published. Back up the keystore: an APK signed with another key can't update an installed copy. |
| `ANDROID_TAG_DEPLOY_KEY` | `android-prerelease` | Pushing the `android-<versionCode>` tag. It is the private half of a deploy key with write access. |

## Installing the CLI

- **Homebrew:** `brew install jacksonfergusondev/tap/overtone-cli` installs the prebuilt binary archive for your Mac architecture. `brew install --HEAD` builds `main` from source via Cargo. Stable releases delegate formula rendering and updates to `ci-cd-release-infrastructure`'s `update-homebrew-binary.yml`. By decision, `Formula/overtone-cli.rb` should declare `depends_on "ffmpeg"` (needs support in `update-homebrew-binary.yml` or the tap formula).
- **Cargo:** `cargo install --locked --git https://github.com/JacksonFergusonDev/overtone overtone-cli` builds from source.
