# Source distribution

The source and native binary release archives include the Quanta Agent Skill at `skills/quanta/SKILL.md`. Copy the entire `skills/quanta` directory into your agent client's skills directory. Use the skill from the same release as your Quanta executables.

`scripts/package-source` archives the current commit, copies every locked Rust dependency into a pristine vendor directory, installs the matching Cargo source configuration, and builds the prepared tree with Cargo networking disabled. The archive includes its notices and a SHA-256 sidecar in `dist/`. Extract the archive and use `cargo build --workspace --frozen` with the toolchain from `rust-toolchain.toml`.

The RAW adapter uses the unmodified rawler source. The source archive includes its Cargo package, authorship, license text and camera data under `vendor/rawler-*/`. The upstream project publishes the library under LGPL-2.1. The upstream URL, selected version and checksum travel in the package metadata and lockfile. A downstream binary distributor needs to account for the library's license, including the recipient's ability to modify the library and relink. Quanta 0.0.1 shipped a source archive. Quanta 1.0 introduced Linux executables, and 1.0.1 adds native macOS executables for Apple Silicon. [dnglab / rawler](https://github.com/dnglab/dnglab/tree/main/rawler)

The optional SAM 3.1 worker uses a separately installed inference environment. Obtain model weights from the model publisher under its access terms. The source bundle contains the integration and reference fixtures. Fixture credits and redistribution terms are recorded alongside each corpus.

The rawspeed.rs decoder entry point at `c3ff3a9af8777a61294585dcf6f6dcf8d7b5bedc` selects its headerless-data demuxer. Quanta uses rawler 0.8.0 at `ae01bcb2d0f8a74f9dfbb9f7b5c7e315c8e668b7` for container inspection and packed samples. The Canon reference compares the sample plane against LibRaw and its calibration tags against ExifTool. [RAW fixture references](../tests/fixtures/raw/manifest.json)

## Publish a GitHub release

After merging the release changes, fetch `main` and select the merged commit. Use the workspace version in that commit to create the draft and push an annotated tag. Set `release_notes` to the path of the release notes before running the commands.

```sh
git fetch origin main
commit=$(git rev-parse origin/main)
version=$(git show "$commit:Cargo.toml" | sed -n 's/^version = "\([^"]*\)"$/\1/p')
tag="v$version"
gh release create "$tag" --draft --target "$commit" --title "Quanta $version" --notes-file "$release_notes"
git tag -a "$tag" "$commit" -m "Quanta $version"
git push origin "refs/tags/$tag"
```

The tag workflow runs the optimized acceptance suite, builds the static site and tests it in the browser under `/quanta/`. It then builds the vendored archive from that commit. It attaches the source archive, standalone Linux and macOS CLI archives, the tested viewer ZIP and the browser-installable grade pack ZIP with their checksums to the draft. The Linux runner also attaches the Claude Desktop extension. The Apple Silicon runner builds from the same source download and attaches the macOS archive, the Claude Desktop extension, and the ChatGPT Desktop plugin and marketplace ZIPs. Each download has a SHA-256 sidecar. The clean-install jobs unpack the plugins, discover the embedded app through their declared server commands, and exercise the bundled grading runtime. [Installation guide](../docs/desktop-plugins.md) On each platform the standalone CLI has its own clean-install job. The legacy check installs the existing packages, checks the site entry points and grade pack, rebuilds offline and exercises library replacement.

Find the workflow run for the exact tag and commit, then watch it with `gh run watch RUN_ID --exit-status`. Once it succeeds, verify that the draft includes the source archive, both standalone CLI archives, both legacy platform archives, the Viewer ZIP, the grade pack ZIP, both Claude extensions and both ChatGPT ZIPs with their SHA-256 sidecars. Publish the draft from an authenticated local session with `gh release edit "$tag" --verify-tag --draft=false --latest`.

```sh
gh run list --workflow check.yml --branch "$tag" --commit "$commit" --event push
gh release view "$tag" --json assets --jq '.assets[].name'
```

## Switch local reviews to Studio

1. Deploy the anonymous Studio route **before** releasing clients that depend on it. Run `bash scripts/check-studio-review` and verify a CLI link plus an embedded MCP fallback on a fresh browser profile. Select managed and linked projects, compare both revisions, download feedback and check `review-read` against the original IDs. Reject redirects, sign-in, uploads and missing previews.
2. Run the normal tag gates, including the Studio route check, without changing draft asset counts. After publication check `viewer-published.yml` at the exact tag: it verifies the route and the downloadable Viewer ZIP, but does not deploy a site. Run `scripts/check-live-portable-grade "$tag" "$commit"` to exercise offline grading against the checksummed archives.
3. Verify both Homebrew formulae and desktop upgrades before retiring the previous site. Update the repository homepage and human-maintained README. Warn users to [export browser-only projects](../docs/compatibility.md#browser-authoring-and-review) first: local storage does not transfer between origins. Older binaries and issued links do not redirect automatically. Provide [recovery instructions](../docs/local-cli.md#review-a-local-project-in-studio).
4. Only then disable Pages in repository settings. Keep the release archives intact. If checks fail, stop the cutover and keep the previous site available. After retirement, restore the last known-good Studio route or use the offline Viewer archive with the original fragment; never change a released tag.

## Native binary distributions

The standalone archive `quanta-VERSION-cli-PLATFORM.tar.gz` carries `quanta`, its local agent skill, optional model runtime, the complete corresponding vendored source archive, a dependency-license inventory, the rawler license and relinking instructions. The release runner builds the standalone executable from that offline source tree. Legacy archives keep their existing names and include both executables. The supplementary alloc-stdlib BSD notice is copied from upstream revision ae42d22078b98549e987d2f03d12df7b984fde47. [Binary terms and relinking](BINARY-NOTICE.md)

The standalone clean-install check uses an EXIF-oriented JPEG to create two candidates, compare them, save against the observed head, export, back up and reopen a format-3 project. It blocks network access, detects internet socket attempts, checks the backup and verifies the same PNG digest after a 25-hour clock jump. The legacy clean-install check imports and masks a RAW photograph, reads a review and renders through stdio MCP, and verifies the CLI export. [Compatibility](../docs/compatibility.md)

The release gate runs cargo-audit against the locked dependency graph, records the advisory database revision, and fails on known vulnerabilities. The Quanta 6 audit reports two informational warnings. Chrono 0.4.45, a dependency of rawler 0.8.0, is unmaintained. SHA-2 0.11.2, a dependency of rmcp 3.12.0, is yanked. [RustSec advisory](https://rustsec.org/advisories/RUSTSEC-2026-0543.html)

Once the release is public, update Homebrew using the verified archive URLs and their published SHA-256 sidecars. The `quanta-cli` formula installs the standalone CLI and tests its local workflow. Update the existing `quanta` formula from the legacy archives during the hosted cutover. Continue qualifying legacy desktop packages until the hosted service passes live parity and both real host gates. [Homebrew tap](https://github.com/cyruscook/homebrew-tap)

## Offline adaptive grade pack

The native distribution contains the CPU runtime and an offline copy of the Apache-2.0 adaptive grade pack. To install the pack, create a local directory for model packs and copy the contents of `offline-packs/quanta-adaptive-grade` into `quanta-adaptive-grade/1/` beneath it. Set `QUANTA_MODEL_PACKS_DIR` to the parent of `quanta-adaptive-grade`. Set `QUANTA_ONNXRUNTIME_LIBRARY` to the absolute path of `runtime/libonnxruntime.so.1.23.2` on Linux or `runtime/libonnxruntime.1.23.2.dylib` on macOS. Start the CLI or stdio MCP process with those variables. Each inference verifies the 2,377,934-byte graph against the built-in manifest. A saved grade retains its table in the project and can be rendered with inference disabled.

To install the browser pack, select the release ZIP through **Install model pack**. The viewer validates the manifest and graph before making the pack available.

The source archive contains the native libraries and the single-thread browser runtime in `packaging/runtime/`, plus the locked npm packages for Linux x86‑64 and macOS arm64 in `packaging/npm-cache/`. For an offline site build, install the pinned Rust toolchain, `wasm32-unknown-unknown` target, matching wasm-bindgen CLI and Node.js 24 (24.11 or later). Run these commands from the extracted source.

```sh
npm ci --prefix viewer --offline --cache "$PWD/packaging/npm-cache" --include=dev --no-audit --no-fund
QUANTA_ORT_DIST="$PWD/packaging/runtime/web" CARGO_NET_OFFLINE=true scripts/build-viewer
```
