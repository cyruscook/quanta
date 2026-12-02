# Actual-pixel scratch segmentation

This trial predicts a dense native-grid defect mask from the developed sRGB image. It uses a small residual network with localized signed contrast, polarity and texture features. Training draws multiscale patches around real defects and hard negatives. It uses the frozen original-level groups from the prior precision filter. [Protocol](protocol.json) · [Frozen split and licenses](../reranker/corpus.json)

## Supervision

- **FILM-AA** supplies expert polygons on three original blank film scans. The rasterized labels contain 852,373 positive pixels and 4,754 regions. Only 23 regions are explicitly labeled Scratch, across two of the three training scans.
- **FILM-R** supplies four original photos with aligned expert-restored versions. The frozen RGB-difference threshold and connected-component minimum produce 69,255 positive pixels in 3,161 regions. These paired differences are approximate defect masks. They can include restoration and codec differences and miss subtle defects.
- **Commons** supplies four CC0 originals of wires, waves, eyelashes and fabric. Contrast mining samples likely confusers from those originals and from photographic context. Random background patches complement the contrast samples.

Patch extraction stays within each frozen original. The loader verifies source hashes and uses the recorded annotation coordinate grids. Training applies rotations, flips, exposure adjustments and scale factors 0.75, 1.0 and 1.25. Loss is evaluated inside a 16-pixel halo. The frozen inference policy runs overlapping 160-pixel tiles and assembles their non-overlapping 128-pixel cores.

## Independence and release gate

Prior synthetic U-Net and reranker results were visible before this experiment. Their original test suite, its pool scan, and the reranker's formerly fresh holdouts have already been scored. Those originals would provide regression evidence for this trial. All ten FILM-AA originals are assigned to training, development or a previously evaluated holdout. The one formerly fresh FILM-AA scan has zero explicit Scratch labels. The task corpus contains no untouched independently annotated scratch-endpoint holdout.

The runner reads only the frozen training and development groups. A single development threshold must deliver at least 65% precision and 55% recall, and at most ten false proposals per megapixel, independently on both labeled development corpora. Matching uses the existing 0.15 IoU and five-pixel component minimum. [Release gates](../gates.json)

## Development result

**The supervised model failed the frozen development gates.** None of the eleven tested thresholds met the three limits on either corpus. The paired photos peaked at 25.97% recall, below the 55% requirement. On the expert polygons, 72.12% recall at confidence 0.80 came with 46.38% precision and 46.82 unmatched proposals per megapixel. In both corpora, every threshold within the false-proposal budget yielded zero matched regions. [Complete per-original and per-threshold results](development.json)

| Corpus | Confidence threshold | Precision | Recall | Unmatched proposals per MP |
| --- | ---: | ---: | ---: | ---: |
| FILM-R, highest recall | 0.35 | 7.25% | 25.97% | 465.76 |
| FILM-R, highest precision | 0.50 | 13.17% | 10.64% | 98.24 |
| FILM-AA, highest precision | 0.80 | 46.38% | 72.12% | 46.82 |
| FILM-AA, highest recall | 0.50 | 11.68% | 96.58% | 410.20 |

Training used 921,628 positive pixels from seven labeled scans and four additional hard-negative originals. Mean training focal loss in the last hundred steps was 0.05516. The checked 30,419-byte ONNX graph produced identical confidences in a 128 × 96 overlapping crop from two synthetic CPU inference tiles. Full-grid CPU inference took 7.56 to 8.82 seconds for the three photos and 17.98 to 26.21 seconds for the two blank scans. The trial stopped at development. [Training inventory](training.json)

## Reproduce

Use the original scratch benchmark requirements with scikit-learn 1.8.0. The reference run used PyTorch 2.8.0 CPU and ONNX Runtime 1.22.1 on Linux. Large source downloads and scratch outputs live outside the repository.

```sh
python benchmarks/scratch/fetch.py "$cache" --manifest benchmarks/scratch/reranker/corpus.json
OMP_NUM_THREADS=2 OPENBLAS_NUM_THREADS=1 python benchmarks/scratch/supervised/run.py "$cache" "$output"
```
