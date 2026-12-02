# MediaPipe portrait qualification candidate

The manifest pins four Apache-2.0 ONNX graphs from the SelfieMulticlass,
Selfie Segmentation General, and Face Landmarker model families. Direct ONNX execution avoids
the WebGL graph dependency observed when MediaPipe Tasks Vision was started
with its CPU delegate on Chromium with WebGL disabled.
[Manifest and upstream weight digests](manifest.json) ·
[SelfieMulticlass model card](https://huggingface.co/litert-community/MediaPipe-ImageSegmenter-Selfie-Multiclass/blob/c7b7e9e0f1e73c10a12114379077b5257e60c25c/README.md) ·
[Face Landmarker model card](https://huggingface.co/litert-community/MediaPipe-FaceLandmarker/blob/cfb66f449dc5cb9f8dada3d52174d4cdae1c9ef1/README.md)

## Reproduce

Copy the four graph files from the manifest's pinned URLs into a local
asset directory. With Python 3.12, NumPy 2.2.6, Pillow 12.0.0, and ONNX Runtime
1.23.2, run the native probe. The optional outputs include soft person, hair,
body skin and clothing coverage. Each detected face gets a face-skin mask and
separate left-eye, right-eye and lip regions in the input display frame.

```sh
python packaging/model-packs/mediapipe-portrait/qualify.py \
  "$ASSET_DIR" "$PHOTO" --output "$REVIEW_DIR" --vectors "$VECTOR_DIR"
```

The native run writes little-endian float32 tensors for cross-provider checks.
For the Chromium probe, install Playwright 1.62.1 and ONNX Runtime Web 1.23.2
in a disposable directory. Copy `qualify-browser.mjs` and the portrait
`manifest.json` to a subdirectory alongside the shared runtime lock in the
parent directory. Run the probe with the model and vector directories, the
installed `onnxruntime-web/dist` directory, and the local Chromium executable.

```sh
node qualify-browser.mjs "$ASSET_DIR" "$VECTOR_DIR" "$RUNTIME_DIST" "$CHROMIUM"
```

The source photograph used in the native and browser probe was the MediaPipe
test portrait with SHA-256
`a6f11efaa834706db23f275b6115058fa87fc7f14362681e6abe14e82749de3e`.
[Test portrait](https://storage.googleapis.com/mediapipe-assets/portrait.jpg)

To probe two faces, crop the test portrait to `(230,55,575,575)` and Eileen
Collins's astronaut portrait to `(130,45,315,310)` using Pillow's half-open
rectangles. Resize each to `320 × 480` with bicubic interpolation, then place
the astronaut crop on the left in an RGB PNG at `640 × 480`. The resulting PNG
used here has SHA-256
`bd39a196f5bc729fc96f02666370e34b67acf56dece4492d562df64eadb92d63`.
[Source astronaut photo](https://raw.githubusercontent.com/scikit-image/scikit-image/v0.23.2/skimage/data/astronaut.png)

## Observed results

The native ONNX probe detected one face in each source portrait and two faces
in the close group composite, with noses at **(162.3, 156.5)** and
**(484.3, 164.1)** in display pixels. It reported zero faces in the espresso
fixture. The initial wider composite was missed by MediaPipe Tasks on its CPU
backend, indicating sensitivity to face scale. The native ONNX probe took
**133 ms** to segment and **20 ms** to detect and map landmarks for the test
portrait in a lower-contention run.

In the two-face development image, the per-face lift changed **24,805** and
**33,088** pixels, respectively. Each preview preserved every RGB8 pixel in
the other person's half, every pixel that the clothing mask classified above
half coverage, and every pixel at zero coverage in the selected face mask.
At full crop resolution the preview shows a visible line near the clipped jaw
edge, where the landmark boundary suppresses otherwise soft face coverage.

On two independently traced selection fixtures, the candidate scored **0.756**
hard IoU and **0.412** soft IoU on camera operator hair. On lunar astronaut
person coverage scored **0.469** hard IoU and **0.259** soft IoU. These are
exploratory measurements on an existing point-selection corpus. The portrait
quality gate needs its own labels and thresholds.
[Selection labels](../../../tests/fixtures/segmentation-held-out/manifest.json)

Chromium 156 with WebGL disabled and no cross-origin isolation ran all three
graphs with ONNX Runtime Web 1.23.2 in single-thread CPU WASM. The
lower-contention run took **572 ms** to initialize all sessions and **777 ms**
for segmenter inference. Detector and landmarker graph calls took **24.5 ms**
and **20.1 ms**, respectively. The segmenter logits on the test portrait
agreed with native within **1.51e-5** absolute error. The browser measurement
covered graph execution, with face association and coverage assembly measured
in the native probe.

The product path uses `segment` with model `mediapipe-portrait` and a single
display-frame point. The receipt names the available masks and explicitly
associates the selected face. A frame supports up to 4 Mi pixels and 4096
pixels per edge. The pack reports a person when a face is detected or at
least 2% of the segmentation grid supports a person class at 0.55 confidence
or higher. The latter check suppresses weak segmentation responses from
isolated objects on no-person frames.

On the pinned two-face image, the native CLI selected the left face and
stdio MCP selected the right with the same frame. Applying the retained
left-face raster, saving, reopening and exporting with inference disabled
changed **25,041** pixels. Every RGB pixel in the second person's half,
the high-confidence clothing region, and the zero-coverage region was
preserved. `verify` confirmed all 12 distinct mask objects reachable across
the two receipts.

Revision 2 retains the general Selfie Segmentation alpha for the whole-person
mask and uses the multiclass head for hair, skin, and clothing. The native
product path scored **0.797** hard IoU and **0.707** soft IoU on the lunar
astronaut independent label. Hair scored **0.755** hard IoU and **0.411**
soft IoU. Both met their respective **0.55** and **0.60** thresholds. The
unrestricted binary graph gave false foreground on the espresso fixture.
The product's multiclass presence check left every pixel at zero coverage.
[Native product probe](qualify-native.py)

The four-graph build passed a real Chromium 156 local install, selection
through the public agent port and normal editing controls, and model-disabled
offline replay. A browser-created edit rendered with the same pixel digest in
native Quanta, and a native adjustment to the saved mask rendered with the
same digest in a fresh browser profile without the pack.

Revision 3 adds a click-centered detector crop if the whole-frame detector
produces no proposals and the multiclass head supports a person. The natural
group photograph contains two independently annotated person instances plus
other unlabeled people. The person mask retained **0.975** and **0.987** of the
two labelled instances at half coverage, above the registered **0.65** recall
minimum. The full-frame detector missed the distant faces. The crop recovered
one face around the original prompt, and a point inside that face selected
its skin mask in Chromium. The close development composite continued to
produce two independently selectable faces.
[Natural group allocation and labels](../../../tests/fixtures/portrait-validation/manifest.json)

Release qualification still needs broader independent portrait labels across
the specified lighting, pose and occlusion conditions and measurements on the
required consumer hardware. The two-person integration fixture is a fixed
development composite with source crops described above.
