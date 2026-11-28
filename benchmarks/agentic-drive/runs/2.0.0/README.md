# Quanta 2.0.0 editing evaluation

## Five supplied reconstructions

The editor received each original `photo-*-edits.md` and its source JPEG. These briefs include measured sample colors, crop coordinates and tone anchors. The editor used those textual measurements to choose a shared tone curve and fit either hue and saturation on the prior renderer or a linear RGB matrix on the candidate. Quanta made every pixel edit and exported JPEGs at quality 95. The reference files were withheld until both sets of outputs were saved.

All ten first-pass exports matched the requested dimensions. The mean absolute error is the average absolute difference per 8-bit sRGB channel. The overall row gives every photograph equal weight.

| Photograph | Prior main | 2.0 candidate | Blind reviewer’s judgment of the 2.0 result |
| --- | ---: | ---: | --- |
| Coastal garden | 4.99 | 3.72 | Equivalent at ordinary display size. Creamy light and golden beach retained. Minor differences in the sky and hedge. |
| Pool | 2.13 | 2.34 | Visible cloud scratches, surf strand and pool speck survived the first repair. The reviewer slightly preferred the prior pool color. |
| Mountain | 4.49 | 4.53 | Both candidates retained foreground texture in the silhouette and coarse color grain in the cyan sky. |
| Bridge | 4.55 | 4.64 | Close at ordinary size. The reviewer preferred the candidate’s cyan sky and warm tiles but saw residual bright openings and a brown cast in the wall. |
| Planter | 7.52 | 7.16 | Close at ordinary size. The reviewer preferred the warning colors and sign. The foliage remained too dark. |
| **Mean** | **4.74** | **4.48** | **One equivalent, two qualified, and two missed the requested appearance.** |

A separate GPT-6.2 Sol reviewer compared anonymous, randomly ordered exports with the supplied references at thumbnail size, fit-to-screen and native-size crops. Review took place before revealing the randomization key. The original editor authored the parameter-fitting script before the metered sessions. The three metered Quanta calls per case cover open, apply and save. The recorded session times exclude script authoring and the coordinator’s export. These are reconstruction and replay results for five known briefs. [Measurements and output hashes](reconstruction.json)

The five adjacent `photo-*.json` files hold the first-pass 2.0 recipes. Provide the original source to `open`, supply its head and document path alongside the recorded edits to `apply`, then export that revision. Full-resolution reference images and original briefs are in the [case directory](../../cases).

The separate historical beach experiment started with a fitted 1.x document and a different reference JPEG. That saved document reproduced its original PNG byte for byte. [Archived beach replay](../../../beach-reconstruction/README.md)

## Retained local revisions

After the first blind review, the coastal, mountain, bridge and planter branches received spatial corrections. The mountain, bridge and planter also exercised the new hue-selective operation. A fresh editor handled the pool from its original text and source, using 26 local clone strokes. These runs retain their individual settings and have different budgets from the first comparison. Their scores and export digests are available alongside the editable documents. [Recorded revisions](revised.json)

From the root of the checkout, replay a case into a fresh destination with the release CLI and Python 3.11+.

```sh
python3 benchmarks/agentic-drive/runs/2.0.0/replay.py target/release/quanta photo-02 /tmp/quanta-pool.jpg
```
