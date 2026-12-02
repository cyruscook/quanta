import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { arch, cpus, platform, release, totalmem } from 'node:os';
import { dirname, extname, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium, firefox } from 'playwright';

const [directory, engine = 'chrome'] = process.argv.slice(2);
assert.ok(directory, 'Pass the packaged viewer directory');
assert.ok(['chrome', 'firefox'].includes(engine), `Unknown browser: ${engine}`);
const site = resolve(directory);
const chromiumExecutable = process.env.QUANTA_CHROME_EXECUTABLE;
const reportPath = resolve(process.env.QUANTA_HOSTED_VIEWER_REPORT ?? `target/qualification/hosted-${engine}.json`);
const fixture = await readFile(new URL('../fixtures/orientation/portrait-6.jpg', import.meta.url), 'base64');
const pack = new URL('../../packaging/model-packs/quanta-adaptive-grade/', import.meta.url);
const gradePack = {
  manifest: await readFile(new URL('manifest.json', pack), 'base64'),
  graph: await readFile(new URL('grade.onnx', pack), 'base64'),
};
const script = fileURLToPath(new URL('./windows-authoring-page.js', import.meta.url));
const contentTypes = {
  '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript',
  '.mjs': 'text/javascript', '.json': 'application/json', '.wasm': 'application/wasm',
};
const requests = [];
const unknownRequests = [];
const server = createServer(async (request, response) => {
  const path = new URL(request.url, 'http://localhost').pathname;
  requests.push({ method: request.method, path });
  if (request.method !== 'GET' || !path.startsWith('/quanta/')) {
    response.writeHead(404).end();
    return;
  }
  try {
    const destination = resolve(site, decodeURIComponent(path.slice(8)) || 'index.html');
    if (!destination.startsWith(site + sep)) {
      response.writeHead(404).end();
      return;
    }
    const bytes = await readFile(destination);
    response.writeHead(200, { 'Content-Type': contentTypes[extname(destination)] ?? 'application/octet-stream' });
    response.end(bytes);
  } catch {
    response.writeHead(404).end();
  }
}).listen(0, '127.0.0.1');
await once(server, 'listening');

async function stopServing() {
  if (!server.listening) return;
  await new Promise((finish, reject) => {
    server.close(error => error ? reject(error) : finish());
    server.closeAllConnections();
  });
}

const url = `http://127.0.0.1:${server.address().port}/quanta/`;
let browser;
try {
  browser = engine === 'chrome'
    ? await chromium.launch(chromiumExecutable ? { executablePath: chromiumExecutable } : { channel: 'chrome' })
    : await firefox.launch();
  const context = await browser.newContext({ viewport: { width: 1360, height: 900 } });
  const page = await context.newPage();
  context.on('request', request => {
    if (request.url().startsWith('data:') || request.url().startsWith('blob:')) return;
    if (!request.url().startsWith(url) || request.method() !== 'GET' || request.postData() !== null) {
      unknownRequests.push({ url: request.url(), method: request.method() });
    }
  });
  await page.goto(url);
  await page.addScriptTag({ path: script });
  const authoring = await page.evaluate(({ fixture, sha }) =>
    globalThis.hostedAuthoring.renderFixture(fixture, sha),
  { fixture, sha: process.env.GITHUB_SHA ?? null });
  assert.deepEqual(unknownRequests, []);

  await stopServing();
  await context.setOffline(true);
  authoring.grade = await page.evaluate(({ pack, authored }) =>
    globalThis.hostedAuthoring.renderGrade(pack, authored), { pack: gradePack, authored: authoring });
  await page.evaluate(() => globalThis.hostedAuthoring.deleteModelCache());
  const started = performance.now();
  await page.reload();
  await page.addScriptTag({ path: script });
  await page.evaluate(expected => globalThis.hostedAuthoring.replayFixture(expected), authoring);
  const offlineReloadAndExportMs = performance.now() - started;
  assert.deepEqual(unknownRequests, []);

  const report = {
    system: { platform: platform(), release: release(), architecture: arch(), cpu: cpus()[0]?.model,
      logicalCpuCount: cpus().length, memoryBytes: totalmem() },
    browser: { engine, version: browser.version(), distribution: engine === 'chrome' ? (chromiumExecutable ? 'Chromium override' : 'Chrome') : 'Playwright Firefox' },
    ...authoring,
    offlineReloadAndExportMs, assetRequestCount: requests.length,
  };
  const json = JSON.stringify(report, null, 2) + '\n';
  await mkdir(dirname(reportPath), { recursive: true });
  await writeFile(reportPath, json);
  console.log(json);
} finally {
  await browser?.close();
  await stopServing();
}
