# Quanta on your computer

Quanta's free command-line program edits, compares, saves and exports photos from your filesystem. It works offline after installation and requires no account or hosted service. Keep the `.quanta` folder and its backups for as long as you need them.

## Install

Download the matching standalone CLI archive for Linux x86-64 or macOS arm64 and its `.sha256` file from the releases page. Verify it with `shasum -a 256 -c ARCHIVE.tar.gz.sha256`, extract it, and put the `quanta` executable on your PATH. Keep the corresponding sources and notices from the archive. For Homebrew, use `brew install cyruscook/tap/quanta-cli` once the tap includes this release. [Releases](https://github.com/cyruscook/quanta/releases) · [Homebrew tap](https://github.com/cyruscook/homebrew-tap)

Copy the accompanying `skills/quanta` folder to a compatible agent's skills directory for workflow examples. Check the running binary with `quanta --version` and get the complete JSON contracts with `quanta --schemas`.

## Edit and keep the project

Send one request to `quanta COMMAND --json -` on standard input and read one JSON object on standard output. Each command below uses the same local project directory in `document`.

| Command | Request and result |
| --- | --- |
| `open` | Include a local `source` path to create and embed the original. Record the returned `head`. |
| `apply` | Pass that ID as `base_revision` and include schema-validated `edits`. Record `revision.id` for each candidate. |
| `compare` | Pass `revision`, `other_revision` and `mode: "aligned"`. Open the files in `aligned_previews`. |
| `save` | Pass the chosen `revision` and the observed `expected_head`. On a head conflict inspect the current head before making another save. |
| `export` | Pass the selected `revision`, a new local `destination` and `format`. The receipt identifies the revision, dimensions and SHA-256 digest. |
| `backup` | Pass a new directory path as `destination`; include `bundle_source: true` to embed a linked original. |
| `verify` and `open` | Use the backup directory as `document`. Verify the source and retained data, then reopen and check the saved head. |

The project stores candidates independently of the saved head. Keep the entire snapshot, including its catalog, objects and any review sidecars. The free Viewer can open a local folder or a supported ZIP to review the project. Its storage and file limits apply when editing in the browser. [Agent examples](../skills/quanta/SKILL.md) · [Backup and recovery](RECOVERY.md) · [Browser compatibility](compatibility.md)

## Review a local project in Studio

To try the Studio preview, run `quanta review-link --studio --json -` with the usual `document` and optional `revision`. For comparisons use `quanta review-create --studio --json -` with the same `items` you would send to `review-create`. For a linked original, add `--linked-source PATH` immediately after `--studio`. Choose the original yourself; the stored path alone does not grant access.

The CLI prepares local previews without changing the original or saving a different head. If you omit `revision`, the Studio link pins the saved head at the time the link is made. Open the returned URL and select the matching project on your device. The link includes the project name and IDs, not the photo or permission to read it. If Studio is unavailable, open the same project in Viewer using the returned `fragment`. Do not run `review-create` again to switch viewers: it creates a new review.

## Hosted MCP and existing desktop installations

Hosted MCP is a separate account-based integration for ChatGPT and Claude. A hosted project starts with an explicit upload through the service. Opening a local project in the CLI or Viewer keeps it on the device. Existing stdio desktop packages are available while the hosted integration is being qualified. [Desktop installation guide](desktop-plugins.md)
