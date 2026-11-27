# Quanta

Quanta develops one photograph at a time. A document directory holds its source fingerprint, edit history, saved head, and materialized masks. The command-line client and the MCP server call the same Rust service. Each edit names its base revision, so an agent can try several edits before saving one.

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

## Renderer and formats

The reference target is Linux x86-64 with Rust's baseline x86-64 CPU features and the checked-in dependency lock. Build with the standard target flags. The reference renderer uses scalar floating-point arithmetic and hashes packed row-major RGBA, with four little-endian IEEE 754 binary32 samples per pixel. A render receipt identifies the version, frame, settings, pixel format and digest. Exact regions crop the full output grid after sharpening. The source bytes must match the digest recorded at open.

The operation registry includes exposure, RAW white balance, crop, quarter-turn rotation, flip and sharpening. Masks can be constructed in a rendered frame and reused in a revision of the same source. Exports support JPEG and PNG. RAW support is specific to the camera and recording mode reported by the codec registry. The small fixtures include a synthetic portrait DNG and a separate linear DNG. The release corpus also exercises a full-size, 14-bit Bayer Canon EOS 7D CR2. Single-plane, uncompressed, untagged RGB16 TIFF strips can be opened with `interpretation: "scene-linear-srgb-v1"`.

## Release checks

The small conformance suite runs on ordinary CPUs. The built-in `cpu-point-v1` segmentation model fits foreground and background color distributions from the image and prompts, then uses a graph cut to select connected foreground. It runs on the CPU with no downloads. Positive and negative points name coordinates in a rendered frame. Inspect the mask using the `coverage` or `overlay` option of `render`. The separate SAM 3.1 adapter requires a user-provided CUDA environment and checkpoint. [Model setup](crates/quanta-ml/README.md)

The CPU release check measures overlap against a labeled reference. A separate test worker exercises interrupted transport delivery and retry. The full release suite also verifies the large Canon RAW corpus. The RAW portrait test saves a masked edit, clears caches, reopens the document with inference disabled and checks exact pixels across the mask boundary.

Run `scripts/check-release` on the reference target for the optimized build and full acceptance suite. Set `QUANTA_RAW_CACHE` to reuse the checksum-verified camera downloads.

The source distribution includes a verified offline Cargo build and third-party sources. [Distribution details](packaging/DISTRIBUTION.md)
