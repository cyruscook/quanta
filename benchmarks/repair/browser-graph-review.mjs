#!/usr/bin/env node
// Run the actual graph in a single-thread Chromium worker with a local-file fixture route.
import { createRequire } from 'node:module';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const [dependencies, vectors, report, chromiumPath] = process.argv.slice(2);
if (!chromiumPath) throw new Error('Usage: browser-graph-review.mjs dependency-directory vectors output.json chromium-binary');
const require = createRequire(join(resolve(dependencies), 'package.json'));
const { chromium } = require('playwright-core');
const dist = join(resolve(dependencies), 'node_modules', 'onnxruntime-web', 'dist');
const runtime = JSON.parse(await readFile(join(dist, '..', 'package.json'), 'utf8')).version;
const workerScript = fileURLToPath(new URL('./graph-worker.mjs', import.meta.url));
const metadata = new Map();
const files = new Map([['/worker.mjs', workerScript]]);
for (const fixture of (await readdir(vectors)).sort()) {
  const directory = join(vectors, fixture);
  const vector = JSON.parse(await readFile(join(directory, 'vector.json'), 'utf8'));
  metadata.set(fixture, vector);
  files.set(`/graphs/${vector.sha256}`, vector.model);
  for (const file of await readdir(directory)) files.set(`/vectors/${fixture}/${file}`, join(directory, file));
}

const browser = await chromium.launch({ executablePath: chromiumPath, args: ['--disable-gpu'] });
try {
  const context = await browser.newContext({ serviceWorkers: 'block' });
  const unexpectedRequests = [];
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    if (url.origin === 'https://restoration.test') {
      if (path === '/') return route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>Restoration graph bench</title>' });
      if (files.has(path)) {
        const contentType = path.endsWith('.mjs') ? 'text/javascript' : 'application/octet-stream';
        return route.fulfill({ path: files.get(path), contentType });
      }
      if (/^\/ort\/[\w.-]+\.(mjs|wasm)$/.test(path)) {
        const contentType = path.endsWith('.mjs') ? 'text/javascript' : 'application/wasm';
        return route.fulfill({ path: join(dist, path.slice(5)), contentType });
      }
    }
    unexpectedRequests.push(url.href);
    await route.abort();
  });
  const page = await context.newPage();
  await page.goto('https://restoration.test');
  const results = await page.evaluate(async pairs => {
    const worker = new Worker('/worker.mjs', { type: 'module' });
    const out = [];
    for (const [fixture, vector] of pairs) {
      // Withhold the local graph path from the worker.
      const { model, ...contract } = vector;
      const result = await new Promise((accept, reject) => {
        const timer = setTimeout(() => reject(new Error(`Fixture ${fixture} timed out`)), 180_000);
        worker.onmessage = ({ data }) => { clearTimeout(timer); accept(data); };
        worker.onerror = event => { clearTimeout(timer); reject(new Error(event.message)); };
        worker.postMessage({ fixture, vector: contract });
      });
      out.push(result);
    }
    worker.terminate();
    return out;
  }, Array.from(metadata));
  const session = await browser.newBrowserCDPSession();
  const { processInfo } = await session.send('SystemInfo.getProcessInfo');
  const processes = await Promise.all(processInfo.map(async ({ id, type, cpuTime }) => {
    const status = await readFile(`/proc/${id}/status`, 'utf8').catch(() => '');
    const hwm = /^VmHWM:\s+(\d+)/m.exec(status);
    return { type, cpuSeconds: cpuTime, peakRssKibLinux: hwm ? Number(hwm[1]) : null };
  }));
  await writeFile(report, JSON.stringify({ chromium: browser.version(), onnxruntimeWeb: runtime,
    threads: 1, unexpectedRequests, results, processes }, null, 2) + '\n');
  if (results.some(result => result.error) || unexpectedRequests.length) process.exitCode = 1;
} finally {
  await browser.close();
}
