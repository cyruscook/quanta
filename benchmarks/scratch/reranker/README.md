# Precision-first scratch proposal filter

Prototype 1 over-proposed around fabric, wires and foam. This experiment learns to score each connected component using its shape, confidence, nearby proposal density, local contrast, texture and chroma. It filters the original native-grid components and keeps their exact coverage. The threshold is selected on development scans, with priority given to achieving at least 65% precision and at most 10 unmatched proposals per megapixel on every development original. If that operating point is unavailable, it chooses the best development F0.5 for failure analysis. [Runner](run.py)

## Data separation

Training uses three FILM-AA originals with expert polygons, four FILM-R originals with expert-damaged/restored pairs and four independent digital hard negatives with CC0 dedications. Those four FILM-R originals were already in the U-Net training split as clean images. Development uses two other FILM-AA originals and three of the original FILM-R development pairs. All source choices are recorded by original ahead of training. The primary novel holdout contains FILM-AA scan 10 and three FILM-R pairs that were unseen in the first experiment. Scans 8 and 10 require scaling of the annotation coordinates from the documented grids by 1.5. [Frozen inputs](corpus.json)

The first experiment's test results informed the feature choices. Its full test suite, including the pool and four original hard negatives, is repeated separately with the original metrics and release limits. Those repeated results are regression evidence. Only the fresh holdout estimates generalization after that model choice. FILM-AA's single fresh scan contains 77 expert labels and has no label categorized as Scratch. FILM-R paired-image differences are approximate damage masks. These two constraints limit independent scratch-specific conclusions. [Original release gates](../gates.json)

## Upstream checkpoint inspection

- The original FilmDamageSimulator author repository provides annotated material and a simulation recipe. Its README and project page identify the segmentation models used in the paper. They supply usage links for the datasets without an identifiable downloadable segmentation checkpoint. The CC BY 4.0 FILM-AA dataset includes ten original expert-annotated blank frames. [Source](https://github.com/daniela997/FilmDamageSimulator) · [FILM-AA](https://doi.org/10.6084/m9.figshare.21803292.v1)
- The later ARTeFACT dataset includes hand-labeled masks on photographed analogue media. Its supplement identifies mixed original image licenses, including CC BY-NC. The author’s published EoMT-DINOv3 checkpoint is 1,259,289,544 bytes at revision `031376d0d18550a0bcc027aeab225a48441762e1`. Its model card leaves the license and training-data fields unspecified. The published checkpoint exceeds the size of the compact CPU path and lacks model-specific distribution terms. [Dataset and licenses](https://openaccess.thecvf.com/content/WACV2025/supplemental/Ivanova_ARTeFACT_Benchmarking_Segmentation_WACV_2025_supplemental.pdf) · [Author checkpoint](https://huggingface.co/danielaivanova/artefact-eomt-dinov3/tree/031376d0d18550a0bcc027aeab225a48441762e1)
- The VideoGorillas fork carries actual dust checkpoints alongside MIT-licensed software. Its README only identifies a private filesystem path for training images and masks. The repository has no separate checkpoint provenance or data permission statement. The local probe pins the source and weight bytes, loads only tensors and preserves upstream BGR channel order. This experiment uses a 1 MP crop of the existing Provia development original. [Pinned weights folder](https://github.com/videogorillas/pytorch-unet-dust/tree/102114f7f66b2f39b697a4244dd5f52eb24a7891/weights) · [License](https://github.com/videogorillas/pytorch-unet-dust/blob/102114f7f66b2f39b697a4244dd5f52eb24a7891/LICENSE) · [Probe](probe_videogorillas.py)

## Reproduce

Use the original scratch benchmark environment and scikit-learn 1.8.0. The filter exports pure JSON tree nodes with ordered numeric features and leaf scores. It verifies exported scoring against scikit-learn on real development vectors before running held-out tests.

```sh
python -m pip install scikit-learn==1.8.0
python benchmarks/scratch/fetch.py /tmp/quanta-scratch-data
python benchmarks/scratch/fetch.py /tmp/quanta-scratch-data --manifest benchmarks/scratch/reranker/corpus.json
OMP_NUM_THREADS=2 OPENBLAS_NUM_THREADS=1 python benchmarks/scratch/reranker/run.py \
  /tmp/quanta-scratch-data benchmarks/scratch/candidate/scratch-unet.onnx /tmp/quanta-scratch-reranker
```

The VideoGorillas conversion produced a 2,018,094-byte graph. CPU reference error was 3.58 × 10⁻⁷. The highest precision sampled on the frozen development crop was 20.47%, with 36.97% recall and 226.0 unmatched proposals per megapixel. Running the 1.05 MP crop took 10.49 seconds on the shared Linux reference environment. That development result is already below the photographic targets. [Pinned measurement](videogorillas-probe.json)

## Independent result

**F7 remains blocked by recall.** The 0.90 acceptance threshold was selected before evaluating the fresh originals. Development precision was 82.75%, recall was 15.36%, and the worst development original had 7.59 unmatched proposals per megapixel. The entire fresh set was evaluated at that fixed threshold. [Fresh and repeated per-original results](results.json) · [Frozen classifier and graph identities](inventory.json)

| Fresh test | U-Net precision | U-Net recall | U-Net false proposals per MP | Filtered precision | Filtered recall | Filtered false proposals per MP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Three FILM-R photo pairs | 15.83% | 35.19% | 173.52 | 88.00% | 2.63% | 0.33 |
| FILM-AA scan 10, 77 expert annotations | 0.09% | 97.40% | 5,204.79 | 100.00% | 7.79% | 0.00 |

The filter retained 50 proposals on Portra, including 44 matches. It retained zero on Ektachrome and Velvia, where the restored-reference differences yielded 720 and 219 components respectively. It matched six FILM-AA annotations, including one of 33 dust marks. Both fresh test sets fell far below the frozen 55% recall requirement. Reusing the original test results to design the feature set limits the original-suite replay to regression evidence. [Original gates](../gates.json)

## Original-suite replay

The frozen original suite provided a diagnostic repeat because its first result informed the filter design. The filter passed six of nine gates. It reached 95.85% precision and 45.45% recall on the four manually annotated FILM-AA scans. It reached 93.42% precision and 3.55% recall on the four paired photographs. Both sets passed their false-proposal budgets. The clean restored scan, wires and eyelashes each produced zero proposals. Fabric returned two, and waves returned five. The worst hard-negative rate was 1.79 proposals per megapixel against the limit of five.

The pool retained one unmatched proposal, matched zero of 21 manually traced marks and missed 37 of 38 endpoints. This confirms the practical limit of using precision filtering alone for these photographs. The original suite failed both recall gates and the pool endpoint gate, even as the independent originals exposed a larger recall drop. [Complete frozen replay](results.json)
