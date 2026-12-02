import assert from 'node:assert/strict';
import { createReadStream } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const [modelDir, vectorDir, dependencies] = process.argv.slice(2).map(path => resolve(path));
assert(modelDir && vectorDir && dependencies, 'Pass model, vector, and installed node_modules directories.');
const require = createRequire(join(dependencies, 'depth-case.cjs'));
const { chromium } = require('playwright-core');
const data = JSON.parse(await readFile(join(vectorDir, 'native.json')));
const corpus = JSON.parse(await readFile(join(here, 'corpus.json')));
const files = new Map();
for (const [id, profile] of Object.entries(corpus.model_profiles)) {
  const asset = profile.asset ?? corpus.model_profiles[profile.same_asset_as].asset;
  files.set(asset, join(modelDir, asset));
  files.set(`${id}.input.f32le`, join(vectorDir, `${id}.input.f32le`));
  files.set(`${id}.native.f32le`, join(vectorDir, `${id}.native.f32le`));
}
const runtime = join(dependencies, 'onnxruntime-web/dist');
const server = createServer((request, response) => {
  const name = request.url.slice(1);
  if (name === '') {
    response.writeHead(200, { 'Content-Type': 'text/html' }).end(
      '<!doctype html><meta charset="utf-8"><script src="/ort.wasm.min.js"></script>',
    );
    return;
  }
  const path = files.get(name) ?? (/^ort[.-][a-z0-9.-]+$/.test(name) ? join(runtime, name) : undefined);
  if (!path) return response.writeHead(404).end();
  const mime = name.endsWith('.wasm') ? 'application/wasm'
    : /\.m?js$/.test(name) ? 'text/javascript' : 'application/octet-stream';
  createReadStream(path)
    .on('error', () => response.writeHead(404).end())
    .on('open', function () {
      response.writeHead(200, { 'Content-Type': mime });
      this.pipe(response);
    });
});
await new Promise(resolveListening => server.listen(0, '127.0.0.1', resolveListening));
const url = `http://127.0.0.1:${server.address().port}/`;
let browser;
const reports = {};
try {
  browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_BIN ?? '/usr/bin/chromium',
    args: ['--no-sandbox', '--disable-gpu', '--disable-dev-shm-usage'],
  });
  for (const [name, source] of Object.entries(corpus.model_profiles)) {
    const profile = { ...corpus.model_profiles[source.same_asset_as], ...source };
    const context = await browser.newContext();
    const outbound = [];
    await context.route('**/*', route => {
      if (route.request().url().startsWith(url)) return route.continue();
      outbound.push(route.request().url());
      return route.abort();
    });
    const page = await context.newPage();
    await page.goto(url);
    const load = await page.evaluate(async ({ name, profile, model }) => {
      async function download(file) {
        const response = await fetch('/' + file);
        if (!response.ok) throw new Error(`Unavailable probe asset ${file}`);
        return new Uint8Array(await response.arrayBuffer());
      }
      async function hash(bytes) {
        const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
        return Array.from(digest, byte => byte.toString(16).padStart(2, '0')).join('');
      }
      ort.env.wasm.numThreads = 1;
      ort.env.wasm.proxy = false;
      ort.env.wasm.wasmPaths = '/';
      const [graph, input, expectation] = await Promise.all([
        download(profile.asset), download(`${name}.input.f32le`), download(`${name}.native.f32le`),
      ]);
      if (graph.length !== profile.bytes || await hash(graph) !== profile.sha256) throw new Error('Weight verification failed');
      graph[graph.length - 1] ^= 1;
      const corruptionRejected = await hash(graph) !== profile.sha256;
      graph[graph.length - 1] ^= 1;
      if (!corruptionRejected) throw new Error('Weight corruption went undetected');
      const started = performance.now();
      const session = await ort.InferenceSession.create(graph, { executionProviders: ['wasm'] });
      const loadMs = performance.now() - started;
      window.depthProbe = {
        session,
        input: new ort.Tensor('float32', new Float32Array(input.buffer), model.browser_input_shape),
        expected: new Float32Array(expectation.buffer),
      };
      return { loadMs, graphBytes: graph.length, corruptionRejected, crossOriginIsolated };
    }, { name, profile, model: data[name] });
    const offlineRequests = [];
    page.on('request', request => offlineRequests.push(request.url()));
    await context.setOffline(true);
    const inference = await page.evaluate(async () => {
      const { session, input, expected } = window.depthProbe;
      const prediction = async () => {
        const started = performance.now();
        const result = await session.run({ [session.inputNames[0]]: input });
        return [result[session.outputNames[0]].data, performance.now() - started];
      };
      const [result, firstMs] = await prediction();
      const [repeat, repeatMs] = await prediction();
      let lower = Infinity, upper = -Infinity, absMax = 0, absSum = 0;
      if (result.length !== expected.length) throw new Error('Unexpected depth output shape');
      for (let i = 0; i < result.length; i++) {
        const absolute = Math.abs(result[i] - expected[i]);
        if (!Number.isFinite(absolute) || result[i] !== repeat[i]) throw new Error('Nonfinite or unstable output');
        lower = Math.min(lower, expected[i]);
        upper = Math.max(upper, expected[i]);
        absMax = Math.max(absMax, absolute);
        absSum += absolute;
      }
      await session.release();
      return { firstMs, repeatMs, maxAbsoluteError: absMax, meanAbsoluteError: absSum / result.length, nativeRange: upper - lower };
    });
    assert.deepEqual(outbound, []);
    assert.deepEqual(offlineRequests, []);
    const relative = inference.maxAbsoluteError / inference.nativeRange;
    reports[name] = {
      ...load, ...inference, maxErrorRelativeToNativeRange: relative,
      numericPass: relative <= corpus.gates.native_wasm_error_relative_to_native_range,
      offlineRequests,
    };
    await context.close();
    console.error(`${name}: WASM parity ${relative}`);
  }
  console.log(JSON.stringify({ chromium: browser.version(), threads: 1, profiles: reports }, null, 2));
} finally {
  if (browser) await browser.close();
  server.closeAllConnections();
  server.close();
}
