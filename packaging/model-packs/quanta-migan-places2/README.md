# Quanta MI-GAN Places2 256

Obtain the precise Places2 checkpoint in the pinned upstream asset listing. Build the graph with the documented converter and verify the size and SHA-256 in `manifest.json`. Retain the included Picsart AI Research weight license with a distribution. [Upstream weight grant](https://github.com/Picsart-AI-Research/MI-GAN/blob/2b793c5ece43f4253e32d4afc257120a5deed6f5/LICENSE-WEIGHTS) · [Exact checkpoint](https://drive.google.com/file/d/1rEJ8uJszUOkP95hcq4Bbr-4M-dlyDeMa/view)

```sh
python benchmarks/repair/convert_migan.py /tmp/MI-GAN migan_256_places2.pt 256 repair.onnx
```

Place `repair.onnx` in `$QUANTA_MODEL_PACKS_DIR/quanta-migan-places2/1/` for native local inference. The browser installs `manifest.json` and `repair.onnx` together. Both hosts verify the exact graph bytes. The resulting image patch remains part of the project after model removal. [Repair evaluation](../../../benchmarks/repair/hybrid-qualification.md)
