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

The project stores candidates independently of the saved head. Keep the entire snapshot, including its catalog, objects and any review sidecars. For offline browser authoring and export, use the downloadable Viewer archive within its storage and file limits. [Agent examples](../skills/quanta/SKILL.md) · [Backup and recovery](RECOVERY.md) · [Browser compatibility](compatibility.md)

## Review a local project in Studio

Use `quanta review-link --json -` with `document` and optionally `revision`. Without a revision, the link pins the head as it is now. Use `quanta review-create --json -` with [candidate and baseline pairs](../skills/quanta/SKILL.md#review-a-candidate-with-someone) to collect comments. For linked originals, include an explicitly authorised `linked_source` path in the request. The stored path alone is not permission.

Open the returned URL and select the matching project directory on your device. Loading Studio requires a connection, not an account. The URL fragment contains the folder name and IDs, not an access key or a photo. Studio reads the prepared previews locally, without uploading the project or opening the original. To return feedback, put the downloaded file with its original name in the project's `review/` directory and use `review-read`. Do not overwrite an existing submission.

For a snapshot, include every candidate and baseline ID in `backup.review_revisions`. The full project can contain the original, so do not send the project to someone just to pass on a link.

**Old links:** upgrade the CLI or desktop plugin. For a single revision, make a fresh link. For an existing comparison, use `quanta_review_app_open` with the original review ID. With the CLI, find the pairs with `review-read`, run `review-link` once per distinct revision to restore previews, then append the original `#review?…` fragment to `https://quantaedit.com/studio/local`. Do not repeat `review-create`: that makes a different review. If Studio is unavailable, append that fragment to your [locally served Viewer](compatibility.md#browser-authoring-and-review) URL.

## Hosted MCP and existing desktop installations

Hosted MCP is a separate account-based integration for ChatGPT and Claude. A hosted project starts with an explicit upload through the service. Opening a local project in the CLI or Viewer keeps it on the device. Existing stdio desktop packages are available while the hosted integration is being qualified. [Desktop installation guide](desktop-plugins.md)
