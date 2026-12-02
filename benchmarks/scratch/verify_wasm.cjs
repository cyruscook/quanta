const { readFile } = require('node:fs/promises');
const { join } = require('node:path');
const ort = require('onnxruntime-web');

function floats(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const values = new Float32Array(bytes.length / 4);
  for (let index = 0; index < values.length; index++) {
    values[index] = view.getFloat32(index * 4, true);
  }
  return values;
}

async function verify(directory) {
  ort.env.wasm.numThreads = 1;
  const [graph, input, reference] = await Promise.all(
    ['scratch-unet.onnx', 'input.f32le', 'confidence.f32le'].map(
      filename => readFile(join(directory, filename)),
    ),
  );
  const session = await ort.InferenceSession.create(graph, { executionProviders: ['wasm'] });
  try {
    const rgb = new ort.Tensor('float32', floats(input), [1, 3, 128, 128]);
    const { confidence } = await session.run({ srgb: rgb });
    const expected = floats(reference);
    if (confidence.data.length !== expected.length) {
      throw new Error('Reference vector shape mismatch');
    }
    let maxAbsoluteError = 0;
    for (let i = 0; i < expected.length; i++) {
      const error = Math.abs(confidence.data[i] - expected[i]);
      if (!Number.isFinite(error) || error > 1e-5 + 1e-4 * Math.abs(expected[i])) {
        throw new Error(`WASM confidence mismatch at index ${i}: ${error}`);
      }
      maxAbsoluteError = Math.max(maxAbsoluteError, error);
    }
    console.log(JSON.stringify({ threads: 1, provider: 'wasm', maxAbsoluteError }));
  } finally {
    await session.release();
  }
}

verify(process.argv[2]).catch(error => {
  console.error(error);
  process.exitCode = 1;
});
