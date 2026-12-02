# Model pack contracts and qualification

A host supplies a trusted `ModelPackManifest` before it accepts graph bytes from a
local file or download. Fix the model ID and revision, upstream weight provenance,
license, graph digests, tensor shapes, preprocessing, runtime, and memory limits
before collecting release evidence. The manifest digest identifies the complete
contract. Asset names are lowercase, flat file names.

Use `quanta_ml::verify_pack` to verify an installed asset set against that
manifest. The `native-onnx` feature supplies the explicit local file and dynamic
library adapter. It loads ONNX Runtime CPU with one thread and opens sessions
from verified graph bytes. Browser hosts use the matching CPU-only
[ONNX Runtime Web asset lock](onnxruntime-web-1.23.2.json).

The manifests and runners for SlimSAM and MediaPipe portrait are qualification
candidates. Their graphs are separate downloads, and both candidates are pending
production integration and release qualification.
[SlimSAM](slimsam-77-uniform/README.md) · [MediaPipe portrait](mediapipe-portrait/README.md)
