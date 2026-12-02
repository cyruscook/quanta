# Portable authoring release scope

Quanta 6.6 focuses on opening a photo locally, selecting a subject with CPU V2, comparing an edit, saving a portable revision and exporting. The browser, CLI and MCP share the resulting project. Adaptive grade is the optional model pack in this release. The combined eight-feature build is archived for research. [Full feature matrix and photographic reports](https://github.com/cyruscook/quanta/blob/26f13bb7e96ef972e69d5880685f29fd6d8aed54/packaging/qualification/browser-ml.md)

| Feature | Product decision | Reason |
| --- | --- | --- |
| Point selection | Keep CPU V2. Exclude the learned selector. | CPU V2 supports correction and retained masks. MobileSAM took 4.66 s to encode and missed the initial occluded target. |
| Portrait masks | Defer the pack. | Isolating either person in a group worked. The independent labels do not cover the range of skin tones, lighting and occlusion needed to trust face and hair edits across portraits. |
| Adaptive grade | Include as an optional suggestion at 0.45 starting strength. | Users can compare with the original, adjust strength and mask, and save explicitly. The accepted grade replays without the model. Full strength put 22,113 of 299,520 component values at a display endpoint on one test photo. A 0.45 blend reduced that to 366. On seven independent photographs, 0.45 introduced no new clipping under the review thresholds and reduced median forehead color shifts by 28–30% relative to 0.65. [Photographic review](../../benchmarks/grade-depth-style/photographic-review/README.md) |
| Generative repair | Defer the model. Keep the established repair tools. | The masked patch preserved surrounding pixels and passed the controlled repairs. A warm repair took 19.4 s in Firefox. The quality result warrants retaining the experiment. |
| Learned denoise | Defer the model. Keep standard denoise. | The learned path caps each edge at 1024 pixels and requires a developed display-referred source. Camera-resolution photographs are central to the intended use. |
| Depth editing | Exclude the current models. | The best candidate passed two of five near-range checks, and blur produced visible edge halos. |
| Scratch and dust detection | Exclude the current detector. | It found 2.63% of defects on fresh paired scans. New candidates need fresh independently annotated originals. |
| Reference style | Defer the pack. | A roughly one-megapixel result reached 1.32 GiB in Chromium. Camera-size texture, seams and export remain unqualified. |

This checkout carries browser authoring, CPU V2 and grade across the public interfaces. Experiments and benchmark manifests in the source tree do not install additional packs. The earlier broader build passed hosted transport checks. Those results are recorded against their original commit. [Hosted checks](https://github.com/cyruscook/quanta/actions/runs/46861663598) · [Grade evaluation](../../benchmarks/grade-depth-style/README.md)
