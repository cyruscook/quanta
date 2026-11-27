# Point-guided segmentation

## CPU model

`cpu-point-v1` fits regularized foreground and background color distributions to each frame. Positive and negative points supply local training samples and hard labels. A fitted model of the image border provides background evidence, and an edge-aware graph cut joins the useful color estimates into connected foreground. The model returns lossless binary coverage in the input frame and records its versioned prior digest, fitted parameters digest, inference settings, and coordinate mapping.

The CPU model is built into Quanta. It runs without Python, GPUs, or external weights. Use `QUANTA_DISABLE_INFERENCE=1` to verify that an existing document replays from saved mask data alone.

```sh
cargo run --locked -p quanta-ml --example cpu_point_release
```

The CPU model check measures foreground intersection over union against a labeled chart. The RAW portrait conformance test exercises segmentation during a saved local edit and verifies replay from fresh processes.

## Optional Meta SAM 3.1 worker

Quanta runs Meta SAM 3.1 Object Multiplex on one rendered frame using positive and negative points. The worker applies Meta's image loader to a lossless RGB8 PNG of that frame and returns binary coverage on the same grid. Quanta records the frame mapping, checkpoint and worker digests, preprocessing, and inference settings when it materializes coverage. Saved masks can be used without loading SAM again.

### Install the SAM worker runtime

Use Python 3.12, a CUDA GPU with native bfloat16 support, and a driver compatible with CUDA 12.8. The installation below uses Meta's deployment approach and the pinned Quanta source revision. It installs `setuptools` with `pkg_resources`, which the pinned Meta code imports.

```sh
python3.12 -m venv /absolute/path/to/quanta-sam31
/absolute/path/to/quanta-sam31/bin/python -m pip install \
  torch==2.10.0 torchvision==0.25.0 --index-url https://download.pytorch.org/whl/cu128
/absolute/path/to/quanta-sam31/bin/python -m pip install \
  setuptools==80.9.0 einops psutil scipy scikit-image pycocotools \
  'sam3 @ git+https://github.com/facebookresearch/sam3.git@31cb7e624e4fe95301b1be1d4e809111593d2e45'
```

Request access to [Meta's SAM 3.1 checkpoint](https://huggingface.co/facebook/sam3.1) and review the [Meta SAM License](https://github.com/facebookresearch/sam3/blob/31cb7e624e4fe95301b1be1d4e809111593d2e45/LICENSE). Download `sam3.1_multiplex.pt` from the pinned model revision `daa63191845a41281374e725f4c9e51c7a824460` using an approved Hugging Face account. Its published file SHA-256 is `0567debeec80ba4ac6369540c6c248025283cb3ff2b92827509e57e2b3541cb6`. Quanta verifies it before inference. The checkpoint and Meta's code are distributed separately from Quanta.

```sh
export QUANTA_SAM31_PYTHON=/absolute/path/to/quanta-sam31/bin/python
export QUANTA_SAM31_CHECKPOINT=/absolute/path/to/sam3.1_multiplex.pt
cargo run --locked -p quanta-ml --example sam31_release
```

The optional SAM check runs the pinned model on an original labeled chart and compares foreground intersection over union against the fixture's minimum of `0.8`. It fails on missing model dependencies, unexpected fixture or checkpoint bytes, or a mask below the threshold. Both model checks write the actual mask, label mask, and binary difference on below-threshold results. By default the files go under `target/quanta-cpu-point-failure` or `target/quanta-sam31-failure`. Set `QUANTA_SEGMENT_FAILURE_DIR` to choose a destination. The transport tests that exercise disconnections use a deterministic fixture worker.
