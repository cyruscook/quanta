# Quanta

Quanta is a deterministic, incremental image compiler, designed to be used by agents to perform photography editing workflows on behalf of a user.

Agents interact with Quanta via the CLI or MCP server. Users open the matching `.quanta` project in [local Studio](docs/local-cli.md#review-a-local-project-in-studio) to compare native previews and return feedback. Keep the downloadable [offline Viewer](./viewer/) for independent authoring and export.

The README for this project is human-written and you must not edit it. If it requires updating, inform the user.
Other than that, you own this project, including this file. None of it is human-reviewed or human-edited.

## Build and run

Install the Rust toolchain in `rust-toolchain.toml`, then build from the checkout.

```sh
cargo build --workspace --locked
cargo test --workspace --locked
target/debug/quanta --help
```

The CLI reads one request on stdin and writes one JSON result on stdout. This example uses the included EXIF chart, applies an exposure adjustment, exports the result, and saves the editable head. It requires Bash and jq.

```sh
set -e
q=target/debug/quanta
doc=$(mktemp -d)/example.quanta
source_image=tests/fixtures/orientation/portrait-6.jpg
opened=$(jq -n --arg document "$doc" --arg source "$source_image" \
  '{document:$document,source:$source}' | "$q" open --json -)
head=$(jq -r .head <<<"$opened")

candidate=$(jq -n --arg document "$doc" --arg base "$head" \
  '{document:$document,base_revision:$base,edits:[{action:"insert",
    node:{id:"lift",type:"exposure",version:1,params:{ev:0.35}}}]}' \
  | "$q" apply --json - | jq -r .revision.id)
jq -n --arg document "$doc" --arg revision "$candidate" \
  --arg destination "$(dirname "$doc")/developed.png" \
  '{document:$document,revision:$revision,destination:$destination,format:"png"}' \
  | "$q" export --json -
jq -n --arg document "$doc" --arg revision "$candidate" --arg prior "$head" \
  '{document:$document,revision:$revision,expected_head:$prior}' | "$q" save --json -
```

Start `target/debug/quanta-mcp` as a stdio MCP server. Discover tools with `tools/list`. For example, `quanta_apply` accepts the JSON body used by `quanta apply --json -`. Paths refer to the server's filesystem. To inspect supported operations, input interpretation, model availability, revisions and export formats, call `describe` with the document path. Include an operation name to retrieve its parameter schema.

Run `npm ci --prefix viewer` and `npm --prefix viewer run check` to check the frontend. Run
`scripts/build-viewer` to build the site. After changing the embedded MCP app, run
`scripts/bundle-mcp-app` and commit its generated bundle so Rust can build without Node.js.

## Qualify a release

Use the [local CLI installation and usage guide](docs/local-cli.md) for the public CLI. Keep stdio MCP and the existing desktop distributions through live renderer parity and a real ChatGPT and Claude acceptance pass. Those legacy checks have their own release jobs.

Support the current major release. Quanta provides no backward compatibility or migration tooling for earlier major releases.

Run `scripts/check-release` on the reference target with the independent reader from `packaging/qualification/reader-requirements.txt`. Set `QUANTA_RAW_CACHE` to reuse verified camera downloads. The tag workflow downloads the actual draft assets on clean Linux and Apple Silicon runners. The standalone CLI check blocks networking, removes provider credentials and reopens the project with the clock advanced by 25 hours. Legacy verification separately exercises both executables and source rebuilding. [Release qualification matrix](packaging/qualification/README.md)

## Operations and intents

An operation is a reusable, deterministic edit stored in the recipe. Add an operation when the renderer needs a distinct pixel or geometry transform, such as Gaussian blur. Give it a versioned schema with explicit units, ranges, defaults, stage, mask support, and signal contracts. Keep existing operation versions reproducible when adding capabilities. Include any neighborhood dependencies and scratch memory in render planning.

An intent is a photographic goal exposed by `discover`. Add an intent when a repeatable workflow helps an agent choose or combine existing operations, build selections, and check the result. Use descriptive photographic goals and provide executable steps, named inputs and captures, and concrete review checks. Keep the starting values adjustable for each photograph and make saving a separate step after review.

Use `describe` to expose operation details and `discover` to expose intent workflows. Teach the agent skill how to use those commands so their implementations stay the source of truth.

## Documentation

Avoid documenting what can already be inferred from the source code. Comments should only be written in order to explain "why" the code is written in some way in the case there is a reason that is tricky / non-obvious.
