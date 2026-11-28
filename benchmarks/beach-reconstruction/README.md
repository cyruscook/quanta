# Beach reconstruction

This is the historical target-assisted fit from the supplied `quanta_eval.zip`. Its source JPEG is identical to the first agentic-drive photograph. This directory retains the fitted document manifest, its distinct Darktable reference JPEG, and the original measurements. The archived document uses renderer 1.0.0 and stores both gradients as editable masks. The source locator has been replaced by a portable filename.

Run from the checkout with Python 3.11+ and Pillow installed. Choose a fresh output path.

```sh
python3 benchmarks/beach-reconstruction/replay.py target/release/quanta /tmp/beach-replay.png
```

The runner relinks the original, exports the saved head from an empty cache, checks the SHA-256 of the original delivered PNG and measures its full-resolution mean absolute RGB error against the independent reference. The archived result is **3.691** in 8-bit sRGB code values, down from **11.715** for the geometrically aligned source. The five-case editing benchmark uses its own supplied reference for photo-01. [Brief-driven evaluation](../agentic-drive/README.md)
