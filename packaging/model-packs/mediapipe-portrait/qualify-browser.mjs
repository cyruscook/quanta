import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { join } from 'node:path';
import { once } from 'node:events';

import { chromium } from 'playwright';

const [assets, vectors, runtime, chromiumPath] = process.argv.slice(2);
if (![assets, vectors, runtime, chromiumPath].every(Boolean)) {
  throw new Error('Usage: node qualify-browser.mjs ASSETS VECTORS RUNTIME_DIST CHROMIUM_PATH');
}
const load = async (relative) => JSON.parse(await readFile(new URL(relative, import.meta.url)));
const manifest = await load('manifest.json');
const runtimeLock = await load('../onnxruntime-web-1.23.2.json');
const routes = new Map();
routes.set('/', { bytes: Buffer.from('<!DOCTYPE html><title>Portrait qualification</title>'), type: 'text/html' });
for (const [prefix, directory, entries] of [
  ['assets', assets, manifest.assets],
  ['runtime', runtime, runtimeLock.assets],
]) {
  for (const item of entries) {
    const bytes = await readFile(join(directory, item.name));
    if (bytes.length !== item.bytes || createHash('sha256').update(bytes).digest('hex') !== item.sha256) {
      throw new Error(`Asset integrity check failed for ${item.name}`);
    }
    const type = item.name.endsWith('.mjs') ? 'text/javascript' :
      item.name.endsWith('.wasm') ? 'application/wasm' : 'application/octet-stream';
    routes.set(`/${prefix}/${item.name}`, { bytes, type });
  }
}

const cases = [
  {
    graph: 'selfie-general.onnx', inputName: 'pixel_values',
    input: 'person.input', dims: [1, 3, 256, 256],
    outputs: { alphas: 'person.alphas' },
  },
  {
    graph: 'selfie-multiclass.onnx', inputName: 'input_29',
    input: 'portrait.input', dims: [1, 256, 256, 3],
    outputs: { Identity: 'portrait.logits' },
  },
  {
    graph: 'face-detector.onnx', inputName: 'input',
    input: 'detector.input', dims: [1, 128, 128, 3],
    outputs: { regressors: 'detector.regressors', classificators: 'detector.logits' },
  },
  {
    graph: 'face-landmarks.onnx', inputName: 'input_12',
    input: 'landmarks.input', dims: [1, 256, 256, 3],
    outputs: { Identity: 'landmarks.points', Identity_1: 'landmarks.presence' },
  },
];
for (const entry of cases) {
  for (const filename of [entry.input, ...Object.values(entry.outputs)]) {
    const bytes = await readFile(join(vectors, filename));
    routes.set(`/vectors/${filename}`, { bytes, type: 'application/octet-stream' });
  }
}
const server = createServer((req, res) => {
  const item = routes.get(req.url);
  if (item) {
    res.writeHead(200, { 'Content-Type': item.type });
    res.end(item.bytes);
  } else {
    res.writeHead(404).end();
  }
});
server.listen(0, '127.0.0.1');
await once(server, 'listening');
const origin = `http://127.0.0.1:${server.address().port}`;
try {
  const browser = await chromium.launch({ executablePath: chromiumPath, args: ['--disable-webgl'] });
  try {
    const page = await browser.newPage();
    await page.route('**/*', route =>
      new URL(route.request().url()).origin === origin ? route.continue() : route.abort()
    );
    await page.goto(origin);
    console.log(JSON.stringify(await page.evaluate(async ({ cases, runtimeLock }) => {
      if (crossOriginIsolated || document.createElement('canvas').getContext('webgl')) {
        throw new Error('Qualification requires WASM without WebGL or cross-origin isolation');
      }
      const module = await import('/runtime/ort.wasm.bundle.min.mjs');
      const ort = module.default;
      ort.env.wasm.numThreads = runtimeLock.threads;
      ort.env.wasm.proxy = false;
      ort.env.wasm.wasmPaths = {
        mjs: '/runtime/ort-wasm-simd-threaded.mjs',
        wasm: '/runtime/ort-wasm-simd-threaded.wasm',
      };
      const read = async (path) => {
        const response = await fetch(path);
        if (!response.ok) throw new Error(`Cannot load ${path}`);
        return response.arrayBuffer();
      };
      const start = performance.now();
      const sessions = [];
      for (const entry of cases) {
        const graph = new Uint8Array(await read(`/assets/${entry.graph}`));
        sessions.push(await ort.InferenceSession.create(graph, { executionProviders: ['wasm'] }));
      }
      const startupMs = performance.now() - start;
      try {
        const results = [];
        for (const [index, entry] of cases.entries()) {
          const input = new Float32Array(await read(`/vectors/${entry.input}`));
          const started = performance.now();
          const outputs = await sessions[index].run({
            [entry.inputName]: new ort.Tensor('float32', input, entry.dims),
          });
          const inferenceMs = performance.now() - started;
          const summary = { graph: entry.graph, inferenceMs, outputs: {} };
          for (const [key, vector] of Object.entries(entry.outputs)) {
            const reference = new Float32Array(await read(`/vectors/${vector}`));
            const tensor = outputs[key];
            if (tensor.data.length !== reference.length) {
              throw new Error(`Unexpected output shape for ${key}`);
            }
            let maxAbsoluteError = 0;
            for (const [offset, value] of tensor.data.entries()) {
              if (!Number.isFinite(value) || !Number.isFinite(reference[offset])) {
                throw new Error(`Nonfinite output in ${key}`);
              }
              maxAbsoluteError = Math.max(maxAbsoluteError, Math.abs(value - reference[offset]));
            }
            summary.outputs[key] = { shape: tensor.dims, maxAbsoluteError };
          }
          results.push(summary);
        }
        return { startupMs, threads: ort.env.wasm.numThreads, userAgent: navigator.userAgent, results };
      } finally {
        await Promise.all(sessions.map(session => session.release()));
      }
    }, { cases, runtimeLock })));
  } finally {
    await browser.close();
  }
} finally {
  server.close();
}
