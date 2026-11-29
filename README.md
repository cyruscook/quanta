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

## Install Quanta 3.4.0

Download the archive and its SHA-256 sidecar for your platform.

| Platform | Archive |
| --- | --- |
| macOS on Apple Silicon | `quanta-3.4.0-macos-arm64.tar.gz` |
| Linux x86-64 | `quanta-3.4.0-linux-x86_64.tar.gz` |

Verify the archive with `shasum -a 256 -c ARCHIVE.tar.gz.sha256` before extracting it. Run `./quanta --version` from the extracted directory to check the installation. Each archive includes the CLI, the stdio MCP server, and the corresponding vendored sources for offline builds with the pinned Rust toolchain. [Release downloads](https://github.com/cyruscook/quanta/releases/tag/v3.4.0) · [Distribution and relinking](packaging/DISTRIBUTION.md)

For releases that include the [Quanta Agent Skill](skills/quanta/SKILL.md), copy the extracted `skills/quanta` directory into your agent client's skills directory.

Run `quanta --schemas` to discover the versioned command contracts. Run `describe` on an open document to see operation versions, supported parameters, renderer availability, model IDs and codec capabilities. [Schema catalog](schemas/README.md)

## Review edits in a browser

Open your `.quanta` project folder in desktop Chrome or Edge, or import a snapshot. If the original JPEG or PNG lives outside the folder, select it when prompted. An agent can use `review-link` to open a particular project or revision and `label` to name a revision. The first time you follow a link, choose the matching local project. Project files and pixels stay on your device. [Quanta Viewer](https://cyruscook.github.io/quanta/)

Browse a parent’s children or open the full tree. Compare a candidate with its parent, the saved revision, or another baseline. Switch between the two images, place them side by side, or open the current image full screen. Scroll over a preview to zoom in and out.

Choose **Export image** to pick any retained revision and see its full-resolution dimensions. Download a JPEG, PNG, or TIFF while keeping your current comparison open. An 8-bit JPEG or PNG export can handle a 6,000 × 4,000 photograph with an exposure adjustment. For a project that requires native replay, choose **Copy agent request** in the export dialog and give it to your agent to export with the same settings. The CLI and MCP server handle project edits and saves.

For a revision that needs a native preview, ask your agent to render that revision with the default sRGB profile and a `long_edge` such as 1600. Keep the document’s `cache` directory in a snapshot so the viewer can verify and display the preview. [Agent review workflow](skills/quanta/SKILL.md#review-a-candidate-with-someone)

To run the viewer locally, download `quanta-3.4.0-viewer.zip` and its SHA-256 sidecar. Verify and extract the archive, then open `http://localhost:8080/`. [Release downloads](https://github.com/cyruscook/quanta/releases/tag/v3.4.0)

```sh
shasum -a 256 -c quanta-3.4.0-viewer.zip.sha256
unzip quanta-3.4.0-viewer.zip
python3 -m http.server 8080 --bind 127.0.0.1 --directory viewer
```

To serve the viewer from a checkout, build its WebAssembly and static assets. Open `http://localhost:8080/` after starting the server.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked --version 0.2.130
scripts/build-viewer
python3 -m http.server 8080 --bind 127.0.0.1 --directory dist/viewer
```

## Remove an object

Trace the distraction in a preview or paint its target with a brush mask. A `remove` v1 node fills that mask from the photograph at native resolution. Give it a sampling mask to select where texture can come from, a protection mask for areas such as a sleeve or furniture, and optional guides along ridges or seams that cross the target. The grain control adjusts how much local donor detail survives the repair. In the Viewer, choose **Remove** to draw the masks and guides, then copy the request to your agent. In fullscreen, choose **Actual pixels** to inspect a browser-renderable candidate at 100% and scroll across the repair.

Use a separate node for each object. Compare the candidate with its parent at 100%, then refine its masks, guides or grain, or remove the node from the recipe. The original photo and earlier revisions remain available. Call `discover` with `{"intent":"remove_distraction"}` for the CLI and MCP workflow. [Mask and guide example](skills/quanta/SKILL.md#remove-a-distraction)

## Editing from a brief

Run `echo '{}' | quanta discover --json -` for photographic workflows. The `warm_highlights` recipe uses a named RGB matrix and a feathered luminance mask. The `quiet_greens` recipe reduces foliage chroma across a feathered hue range. The `make_silhouette` recipe uses a spatial mask, offers solid-black and texture-preserving treatments, and includes native edge and black-level checks. The CLI and MCP expose the same recipes. [Agent skill](skills/quanta/SKILL.md)

To revise an earlier edit, call `describe` with the revision you reviewed and copy the operation ID from `revision.recipe.operations`. Send `apply` with that same `base_revision` and a `set` edit for the node. The child keeps the later operations and runs them on the revised image. Use `insert`, `move`, or `remove` to change the order or membership of the pipeline. [Editing examples](skills/quanta/SKILL.md#revise-an-earlier-step)

New documents use renderer 2.0.0. The resolved plan in `describe` shows the signal, conversions, operation order, mask dependencies and pixel grid at native resolution for sRGB delivery. Exposure and channel mixing work in linear light. RAW uses a versioned highlight shoulder and gamut mapping. Existing 1.x documents retain renderer 1.0.0 until you migrate a revision. [Color and delivery](docs/color.md) · [Compatibility](docs/compatibility.md)

The manual product benchmark includes the five supplied photographs, original editing briefs and reference JPEGs. Fifteen additional photographic briefs exercise selective editing and follow-up requests on different sources, including RAW captures. [Manual benchmark](benchmarks/agentic-drive/README.md) · [2.0 editing results](benchmarks/agentic-drive/runs/2.0.0/README.md) · [RAW view comparisons](benchmarks/raw-view/README.md)

## Editing and delivery

Quanta verifies the source fingerprint, decodes photographic plane zero and develops RAW samples into working RGB. Recipes support white balance, highlight reconstruction, exposure, black and white points, channel and luminance curves, contrast, saturation, hue rotation, hue-selective grading, RGB matrices, monochrome, denoise, sharpening, clone, heal and mask-based object removal. Geometry includes cropping, flips, rotation, perspective and calibrated lens corrections. Inspection, measurements and materialized masks name the revision and frame they belong to. A render receipt identifies the renderer, frame, settings and pixel digest over packed row-major little-endian RGBA float32.

| Source or delivery | Qualified scope |
| --- | --- |
| JPEG and PNG input | JPEG8 and still PNG up to 16 bits. Embedded RGB and grayscale ICC profiles are interpreted. |
| TIFF input | One stripped chunky RGB or straight-alpha RGBA plane, 8 or 16 bits, uncompressed or Deflate. Untagged files require an explicit interpretation. Scene-linear sRGB requires 16 bits. |
| RAW input | Canon EOS 7D full-resolution 14-bit Bayer CR2, Raspberry Pi HQ IMX477 12-bit mosaiced DNG, Canon EOS 5D Mark III Adobe-converted 16-bit uncompressed linear DNG and the two Quanta reference DNG modes. |
| Delivery | JPEG8 sRGB with white composite and 4:4:4 sampling, PNG8/16 sRGB, TIFF8/16 sRGB and TIFF16 display-linear sRGB. PNG and TIFF can preserve straight alpha. Select metadata and compression in the export request. |
| Processor | Reference qualification uses Linux x86-64 CPU builds. Decoding accepts up to 64 million pixels. |
| Segmentation | `cpu-point-v2` is qualified for point-guided binary masks on Linux x86-64. `cpu-point-v1` remains available. Saved masks replay offline. SAM 3.1 is an optional CUDA integration. [Model results](crates/quanta-ml/README.md) |

The bundled lens calibration covers the Canon EF-S 17–55 mm at 17 mm, f/2.8 and 10 m on the recorded 1.622 crop-factor geometry. Its profile ID is `canon-efs-17-55-17-f28-10m-v1`.

Source eligibility depends on the recording mode and layout as well as the camera name. The camera manifest records file digests, licenses, the reference decoder and the expected unsupported cases. [Color and output controls](docs/color.md) · [Geometry and lens calibration](docs/geometry.md) · [Camera corpus](tests/fixtures/raw/manifest.json) · [Model setup and validation](crates/quanta-ml/README.md)

## Reopen, migrate and recover

Keep source bytes and the document's permanent assets together in backups. Reopen a historical revision with the matching renderer installed. Explicit migration creates a candidate and reports pixel changes for review before saving. [Compatibility and historical renderer installation](docs/compatibility.md) · [Backup and recovery](docs/RECOVERY.md)

## Qualify a release

Install the checksum-verified historical renderer and set `QUANTA_RENDERER_0_0_1` to its absolute path. Run `scripts/check-release` on the reference target with the independent reader from `packaging/qualification/reader-requirements.txt`. Set `QUANTA_RAW_CACHE` to reuse verified camera downloads. The suite exercises both transports, historical replay, the large camera corpus, mask quality, encoded exports, parser limits and resource budgets. The tag workflow downloads the actual draft assets onto a fresh runner, tests both executables and rebuilds from their corresponding sources. [Release qualification matrix](packaging/qualification/README.md)
