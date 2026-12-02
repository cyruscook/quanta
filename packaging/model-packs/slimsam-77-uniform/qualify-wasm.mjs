import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';

import ort from 'onnxruntime-web/wasm';

const [directory, vectors] = process.argv.slice(2);
if (!directory || !vectors) {
  throw new Error('Usage: node qualify-wasm.mjs ASSET_DIRECTORY VECTOR_DIRECTORY');
}
const manifest = JSON.parse(await readFile(new URL('manifest.json', import.meta.url), 'utf8'));
const expected = manifest.runtime.browser;
if (ort.env.versions.web !== expected.version) {
  throw new Error(`Unexpected ONNX Runtime Web version ${ort.env.versions.web}`);
}
const graph = async ({ name, bytes, sha256 }) => {
  const content = await readFile(join(directory, name));
  if (content.length !== bytes || createHash('sha256').update(content).digest('hex') !== sha256) {
    throw new Error(`Model asset integrity check failed for ${name}`);
  }
  return content;
};
const input = async (name, ArrayType) => {
  const content = await readFile(join(vectors, name));
  return new ArrayType(content.buffer.slice(content.byteOffset, content.byteOffset + content.byteLength));
};
ort.env.wasm.numThreads = expected.threads;
ort.env.wasm.proxy = false;
const options = { executionProviders: ['wasm'] };
const start = performance.now();
const [encoder, decoder] = await Promise.all(manifest.assets.map(async asset =>
  ort.InferenceSession.create(await graph(asset), options)
));
const startupMs = performance.now() - start;
try {
  const pixels = await input('photo.f32', Float32Array);
  const points = await input('points.f32', Float32Array);
  const labels = await input('labels.i64', BigInt64Array);
  const reference = await input('reference.f32', Float32Array);
  const encodeStart = performance.now();
  const embeddings = await encoder.run({
    pixel_values: new ort.Tensor('float32', pixels, [1, 3, 1024, 1024]),
  });
  const encodeMs = performance.now() - encodeStart;
  const prompt = {
    ...embeddings,
    input_points: new ort.Tensor('float32', points, [1, 1, labels.length, 2]),
    input_labels: new ort.Tensor('int64', labels, [1, 1, labels.length]),
  };
  const decodeStart = performance.now();
  const { pred_masks: masks } = await decoder.run(prompt);
  const decodeMs = performance.now() - decodeStart;
  if (masks.data.length !== reference.length) {
    throw new Error('WASM masks do not match the reference shape');
  }
  let differingSigns = 0;
  let maxAbsoluteError = 0;
  for (const [index, logit] of masks.data.entries()) {
    if (!Number.isFinite(logit) || !Number.isFinite(reference[index])) {
      throw new Error('Mask vector contains nonfinite data');
    }
    differingSigns += Number((logit > 0) !== (reference[index] > 0));
    maxAbsoluteError = Math.max(maxAbsoluteError, Math.abs(logit - reference[index]));
  }
  console.log(JSON.stringify({
    startupMs, encodeMs, decodeMs,
    signDisagreement: differingSigns / reference.length,
    maxAbsoluteError,
    processRssBytes: process.memoryUsage().rss,
    provider: 'wasm',
    threads: ort.env.wasm.numThreads,
  }));
} finally {
  await Promise.all([encoder.release(), decoder.release()]);
}
