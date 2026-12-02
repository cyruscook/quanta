# Scratch and dust proposal benchmark

The benchmark trains an eight-channel U-Net to propose possible scan defects and measures the proposals on untouched originals. It emits per-proposal confidence and coverage. Proposal generation reads source pixels without editing the image. [Training](train.py) · [Evaluation](evaluate.py)

## Original splits and permissions

| Use | Originals | Reference |
| --- | ---: | --- |
| Training | 11 | FILM-R expert restorations from CineStill, Gold, Superia and UltraMax. Synthetic defects are injected into native 64 × 64 crops. |
| Threshold selection | 4 | Ektar and Provia FILM-R pairs. |
| Paired test | 4 | Ektachrome, Portra and Velvia FILM-R pairs. |
| Annotated test | 4 | FILM-AA scans 1, 4, 7 and 9, with original expert polygon labels. |
| Hard negatives | 4 | Separate digital photographs of wires, eyelashes, wave crests and woven fabric. |
| Clean scan | 1 | The restored image from the held-out Ektachrome pair. |
| Manual test | 1 | Quanta’s pool scan and reviewed native-scale brush traces. |

Each FILM-R original and its restoration share one split. The selected training, development and test emulsion names are disjoint. Frozen source identities, licenses and downloads are in [corpus.json](corpus.json). FILM-R and FILM-AA were published by Daniela Ivanova under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The FILM-R scans were contributed by d@analog.cafe. Each source page for the digital hard negatives identifies its photographer and applies the CC0 dedication. The pool scan and reviewed marks were already in the Quanta benchmark. The source archive does not specify a photo license. It is used in the existing local benchmark and excluded from training and model assets. [FILM-R](https://doi.org/10.6084/m9.figshare.21803304.v2) · [FILM-AA](https://doi.org/10.6084/m9.figshare.21803292.v1) · [Pool benchmark](../agentic-drive/runs/fine-retouch/README.md)

## Qualification

The tests use native-resolution decoded sRGB. FILM-AA scan 9 has labels on a 3296 × 2256 grid that maps to the 4944 × 3384 JPEG at 1.5×. The original polygons match the visible marks on that grid. FILM-AA frames are blank and densely damaged. FILM-R measures photo conditions with approximate masks made from pixel differences following the authors’ evaluation approach. This approximation can omit subtle defects and include restoration or JPEG differences. The digital hard negatives and restored scan are scored on total proposals per megapixel. [Research and evaluation examples](https://daniela997.github.io/FilmDamageSimulator/)

A proposal is an eight-connected component of at least five native pixels. One-to-one matching requires an overlap of at least 0.15 intersection over union. A trace endpoint counts as missed when no proposed pixel falls within three pixels of the manually traced endpoint. The pool trace uses the source JPEG cropped to the same native coordinates as the reviewed repair. The benchmark approximates the manual brush raster from the reviewed control points for scoring. Unmatched marks and accepted regions needing coverage extensions are estimates of editing actions. They need an agent trial to establish actual correction counts. The pool scan has no clean original for repair error measurements. [Frozen quality gates](gates.json)

The developed input is float32 NCHW encoded sRGB scaled from RGB8 to [0, 1]. The ONNX graph consumes 1 × 3 × 128 × 128 and produces 1 × 1 × 128 × 128 confidence. A native 96 × 96 output tile uses a 16-pixel halo and replicated frame-edge RGB. Tiles keep consistent pooling alignment. Connected components are computed across tile boundaries. The proposal receipt includes the original SHA-256, crop parameters, bounding box, uncalibrated mean confidence and binary coverage encoded as row-major runs. A run can span two consecutive rows inside its bounding box.

## Reproduce

Use Python 3.12 and the pinned dependencies. Use the PyTorch CPU wheel 2.8.0 for the reproducible training recipe. Build reference data locally from the licensed originals.

```sh
python -m venv /tmp/quanta-scratch-env
. /tmp/quanta-scratch-env/bin/activate
python -m pip install -r benchmarks/scratch/requirements.txt
python -m pip install --index-url https://download.pytorch.org/whl/cpu torch==2.8.0
python benchmarks/scratch/fetch.py /tmp/quanta-scratch-data
python -m unittest discover -s benchmarks/scratch
python benchmarks/scratch/train.py /tmp/quanta-scratch-data /tmp/quanta-scratch-pack
python benchmarks/scratch/evaluate.py /tmp/quanta-scratch-data /tmp/quanta-scratch-pack/scratch-unet.onnx /tmp/quanta-scratch-results
npm install --prefix /tmp/quanta-scratch-node onnxruntime-web@1.22.0
NODE_PATH=/tmp/quanta-scratch-node/node_modules node benchmarks/scratch/verify_wasm.cjs /tmp/quanta-scratch-pack
```

The ONNX export checks the graph and compares ONNX Runtime CPU with PyTorch. The Node check exercises the graph through the single-threaded ONNX Runtime Web WASM provider. Public interface, cross-surface replay and browser performance remain separate qualification work.

To inspect an individual pool proposal through Quanta Repair, review the generated overlay first and pass the chosen proposal ID and corresponding reviewed mark ID. The benchmark converts the accepted binary coverage to exact native-grid rectangle masks through the installed CLI. It writes separate candidate and manual repairs, checks preservation outside accepted coverage and leaves the saved head at the original. Both branches use the same ungraded crop. [Repair comparison](repair_pool.py)

```sh
python benchmarks/scratch/repair_pool.py /path/to/quanta \
  /tmp/quanta-scratch-results/pool-proposals.json /tmp/quanta-scratch-repair \
  --accept "$proposal_id" --manual "$reviewed_mark_id"
```

The fixed candidate, vector inventory and held-out results are recorded in the [qualification report](candidate/qualification.md). To repeat the local Chromium graph check, copy [verify_browser.html](verify_browser.html) to a temporary web root as `index.html`. In the same root, link `ort` to the installed `onnxruntime-web/dist` directory and `model` to [candidate](candidate). Serve the directory through a local static server and open it in Chromium. The result reports the reference error and whether cross-origin isolation was active.
