import assert from 'node:assert/strict';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { arch, cpus, platform, release, totalmem } from 'node:os';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium, firefox } from 'playwright';
import { assertLocalRequests, serveViewer } from './local-browser.mjs';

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
let assetRequestCount = 0;
const { server, url } = await serveViewer(site, { onRequest: () => { assetRequestCount++; } });
const requests = [];

async function stopServing() {
  if (!server.listening) return;
  await new Promise((finish, reject) => {
    server.close(error => error ? reject(error) : finish());
    server.closeAllConnections();
  });
}

let browser;
try {
  browser = engine === 'chrome'
    ? await chromium.launch(chromiumExecutable ? { executablePath: chromiumExecutable } : { channel: 'chrome' })
    : await firefox.launch();
  const context = await browser.newContext({ viewport: { width: 1360, height: 900 } });
  const page = await context.newPage();
  context.on('request', request => requests.push([request.method(), request.url(), request.postData()]));
  await page.goto(url);
  await page.addScriptTag({ path: script });
  const authoring = await page.evaluate(({ fixture, sha }) =>
    globalThis.hostedAuthoring.renderFixture(fixture, sha),
  { fixture, sha: process.env.GITHUB_SHA ?? null });
  assertLocalRequests(requests, url);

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
  assertLocalRequests(requests, url);

  const report = {
    system: { platform: platform(), release: release(), architecture: arch(), cpu: cpus()[0]?.model,
      logicalCpuCount: cpus().length, memoryBytes: totalmem() },
    browser: { engine, version: browser.version(), distribution: engine === 'chrome' ? (chromiumExecutable ? 'Chromium override' : 'Chrome') : 'Playwright Firefox' },
    ...authoring,
    offlineReloadAndExportMs, assetRequestCount,
  };
  const json = JSON.stringify(report, null, 2) + '\n';
  await mkdir(dirname(reportPath), { recursive: true });
  await writeFile(reportPath, json);
  console.log(json);
} finally {
  await browser?.close();
  await stopServing();
}
