# Learned denoise feasibility gates

Freeze the five crops defined in `review.py` and synthetic independent RGB Gaussian noise at σ = 12 sRGB code values. For each crop require at least 1 dB PSNR improvement over the synthetic noisy input. On existing grain, retain at least 90% of the eye contrast and 85% of the adjacent-pixel luma RMS in fabric and foliage, limit near-roof sky movement to one code value, and reduce shadow adjacent-luma RMS by at least 10%. Compare native and web results within 0.001 in normalized sRGB and full versus tiled results within 0.00002 over all pixels on each engine. Known clean crops make synthetic PSNR interpretable. The original crops do not establish noise ground truth or high-ISO behavior. Quanta denoise v2 is the shipping quality comparator.

FFDNet-color consumes developed display sRGB in `[0,1]` with a constant normalized noise estimate at channel 12 of the packed tensor. The four 2 × 2 phases preserve their upper-left origin across the complete output. Use twelve 3 × 3 convolutions with zero padding on this half-resolution lattice. Fast inference on the full grid uses disjoint cores and a 24-pixel halo on each side, trimmed after inference. Clip input halo at the true image border. Replicate the last row or column for odd frame dimensions, and remove that sample after inference. Invert the display transfer before blending strength in linear RGB. Keep alpha from the input. RAW inference takes place after development and the display transform. A float32 RGB artifact uses 12 bytes per pixel. The complete 24 MP output requires up to 288,000,000 uncompressed payload bytes before store headers or deduplication. Alpha remains in the upstream frame.

For the real high-ISO exploratory review, use the first two CC0 Canon full-size RAW entries with ISO ≥3200 among the first 75 eligible Canon rows in the raw.pixls.us snapshot. Freeze an odd-size 383 × 249 native crop centered in each developed frame to exercise both odd borders. There is no clean exposure pair; record native-grid detail and directional luma differences for all three methods, and render native-scale comparisons for visual inspection. [Canon EOS M3 capture, ISO 5000](https://raw.pixls.us/getfile.php/1002/exif/IMG_4635.CR2.exif.txt) · [Canon EOS 77D capture, ISO 3200](https://raw.pixls.us/getfile.php/1332/exif/IMG_4049.CR2.exif.txt)

## Candidate rights and conversion

The DnLUT upstream repository at `0c53a39189d13e54ca8bac5ed90e925159bd03de` contains training and conversion scripts. The public tree and releases lack a pretrained state dictionary and LUT. The publisher described release negotiations and a codec dependency in public issue replies. The repository lacks a license file. [Upstream source](https://github.com/Stephen0808/DnLUT/tree/0c53a39189d13e54ca8bac5ed90e925159bd03de) · [Publisher’s replies](https://github.com/Stephen0808/DnLUT/issues/5) · [Weight availability](https://github.com/Stephen0808/DnLUT/issues/11)

The FFDNet author publishes the 3,411,551-byte `ffdnet_color.pth` through KAIR release `v1.0` asset `43863485`, with SHA-256 `286f04f7e3a20254c067ba95efb5d3339f4fc8a09a365a93cd469184d4cdb279`. KAIR carries Kai Zhang’s MIT notice and its own model downloader names this release asset. The release provides no asset-specific license statement. Confirm MIT coverage for this specific redistribution before packaging. The separately distributed FFDNet `.mat` files and IPOL `.pth` files have separate provenance and were unused. [Exact asset](https://github.com/cszn/KAIR/releases/download/v1.0/ffdnet_color.pth) · [Publisher’s MIT notice](https://github.com/cszn/KAIR/blob/fc1732f4a4514e42ce15e5b3a1e18c828af47a1e/LICENSE) · [Published downloader](https://github.com/cszn/KAIR/blob/fc1732f4a4514e42ce15e5b3a1e18c828af47a1e/main_download_pretrained_models.py)

The converter emits a 3,410,479-byte opset-17 graph with SHA-256 `5ca116bff02f57a029861e70b5bf766088e3af4b5fd69f91abe24606c74c542f`. The float32 tensor layout is NCHW. The host packs phase channels in RGB order and then in `(dy, dx)` order. The first twelve channels of the result use the same order. [Converter](convert_ffdnet.py)

## Results

Single-thread ORT CPU improved synthetic PSNR on all five crops by 5.58–8.86 dB. At σ = 12 the eye remained at 99.4% of original contrast, fabric and foliage retained 89.0% and 91.7% of adjacent-luma RMS, sky movement was 0.052 code values and the shadow RMS fell from 9.667 to 1.807. Real detail changes require visual review at working strength. The benchmark exports Quanta denoise v2 alongside the learned result. [Native measurements](learned-results/native.json) · [Skin and eyelashes at 100%](learned-results/skin.png)

Whole and tiled model outputs matched exactly on the five native and Chromium fixtures. The maximum cross-engine discrepancy was `1.252e-6`. CPU process peak RSS was 151.4 MiB. Crop inference took 1.79–6.74 seconds natively and 8.19–16.52 seconds in Chromium on the shared cloud AMD EPYC 9V74 host. The Linux cgroup limits the shared host to four CPU equivalents and 16 GiB. These are measurements on a 96,000-pixel crop under contention. Consumer-device measurements and 6–24 MP resource envelopes remain open. [Chromium measurements](learned-results/chromium.json)

## Reproduce

Use Python 3.12, `torch==2.10.0+cpu`, `onnx==1.20.1`, `onnxruntime==1.24.4`, `numpy==2.3.5`, `pillow==13.0.0` and `rawpy==0.25.1`. For Chromium install `onnxruntime-web@1.24.3` and `playwright-core@1.58.2` into the directory passed as the browser runner’s first argument. The runner uses a real Chromium worker, routes each request to local bytes, and records any attempted external request.

```sh
python benchmarks/detail/convert_ffdnet.py ffdnet_color.pth /tmp/ffdnet.onnx
python benchmarks/detail/learned_review.py target/release/quanta /tmp/ffdnet.onnx /tmp/ffdnet-review
node benchmarks/repair/browser-graph-review.mjs /tmp/ort-deps /tmp/ffdnet-review/vectors /tmp/ffdnet-web.json /usr/bin/chromium
```

For the RAW comparison cache the three original `.CR2` files as `iso5000.CR2`, `iso3200.CR2` and `iso1250.CR2`. The original EOS 7D goes directly through Quanta native development. EOS M3 and EOS 77D are outside Quanta’s verified CR2 camera contract. For these two files the benchmark uses the pinned LibRaw wrapper for demosaicing and sRGB development, then opens the developed crop in Quanta. [EOS M3 original](https://raw.pixls.us/getfile.php/1002/nice/Canon%20-%20EOS%20M3%20-%20RAW%20%283%3A2%29.CR2) · [EOS 77D original](https://raw.pixls.us/getfile.php/1332/nice/Canon%20-%20EOS%2077D%20-%20RAW%20%283%3A2%29.CR2) · [EOS 7D original](https://raw.pixls.us/getfile.php/131/nice/Canon%20-%20EOS%207D%20-%20RAW%20%283%3A2%29.CR2)

```sh
OMP_NUM_THREADS=1 python benchmarks/detail/learned_raw_review.py target/release/quanta /tmp/ffdnet.onnx /tmp/raw-cache /tmp/ffdnet-raw
```

## Developed RAW and smaller candidate results

FFDNet reduced adjacent-luma RMS from 8.130 to 2.715 at ISO 5000, from 4.976 to 1.649 at ISO 3200, and from 5.845 to 2.250 on the natively developed EOS 7D ISO 1250. Odd-size whole and tiled samples matched exactly on native CPU and Chromium. The largest CPU-to-Chromium error on the RAW crops was `5.97e-7`. Native-scale inspection shows softer fine structure at ISO 5000 and visible low-frequency blotching in otherwise flat areas at ISO 3200. These files have no clean matching exposure. The shipping quality gate still needs a judged real-noise corpus and operating-strength review. [Native RAW measurements](learned-results/raw.json) · [Chromium RAW measurements](learned-results/raw-chromium.json) · [EOS 7D comparison](learned-results/iso1250.png)

A five-layer network trained entirely on procedurally generated sRGB textures and Gaussian noise produced a reproducible 86,664-byte graph with SHA-256 `cad064ca848ebd4d8acccf2bfd257709cc00be34873c51313644a3cd95f41117` and delivered a 44.4 ms repeat on the Chromium skin fixture. Native and browser outputs agreed within `1.20e-7`. Synthetic PSNR improvements were only 0.14–0.90 dB, below the 1 dB threshold on all five crops. The smaller candidate remains a performance experiment pending quality improvements. [Training script](train_small_denoiser.py) · [Native results](learned-results/small-native.json) · [Chromium results](learned-results/small-chromium.json)
