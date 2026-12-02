import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { readFile, readdir, mkdir, writeFile } from 'node:fs/promises';
import { execFileSync } from 'node:child_process';
import { extname, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

import { cli, digest } from './projects.mjs';
import { writeProjectArchive } from '../../viewer/project-archive.js';

const [site, pack, image, native, report] = process.argv.slice(2).map(path => resolve(path));
assert.ok(site && pack && image && native && report,
  'Usage: node portrait.mjs SITE PACK_DIR GROUP_PNG QUANTA OUTPUT_DIR');
assert.equal(digest(await readFile(image)), 'bd39a196f5bc729fc96f02666370e34b67acf56dece4492d562df64eadb92d63');
await mkdir(report, { recursive: true });
const types = {
  '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript',
  '.json': 'application/json', '.wasm': 'application/wasm',
};
const server = createServer(async (request, response) => {
  const prefix = '/quanta/';
  try {
    const path = new URL(request.url, 'http://localhost').pathname;
    if (!path.startsWith(prefix)) throw new Error('Path outside viewer');
    const file = resolve(site, decodeURIComponent(path.slice(prefix.length)) || 'index.html');
    if (!file.startsWith(site + sep)) throw new Error('Path outside viewer');
    const body = await readFile(file);
    response.writeHead(200, { 'Content-Type': types[extname(file)] ?? 'application/octet-stream' }).end(body);
  } catch {
    response.writeHead(404).end();
  }
});
server.listen(0, '127.0.0.1');
await once(server, 'listening');
const url = `http://127.0.0.1:${server.address().port}/quanta/`;
const browser = await chromium.launch({
  executablePath: process.env.QUANTA_CHROMIUM_EXECUTABLE,
  args: ['--disable-webgl'],
});
const context = await browser.newContext({ viewport: { width: 1360, height: 870 } });
const page = await context.newPage();
const timeout = 40_000;
const packFiles = ['manifest.json', 'selfie-multiclass.onnx', 'face-detector.onnx', 'face-landmarks.onnx', 'selfie-general.onnx']
  .map(name => resolve(pack, name));
async function install(caller) {
  await caller.locator('#model-input').setInputFiles(packFiles);
  await caller.waitForFunction(async () =>
    (await window.quanta.models.status()).some(pack => pack.id === 'mediapipe-portrait' && pack.status === 'installed'),
  null, { timeout });
}
const call = async (command, request, caller = page) => caller.evaluate(async ({ command, request, timeout }) => {
  const port = window.quanta.connect();
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`No reply to ${command}`)), timeout);
    port.onmessage = ({ data }) => {
      if (data.type === 'progress') return;
      clearTimeout(timer);
      port.close();
      if (data.type === 'error') reject(new Error(JSON.stringify(data.error)));
      else resolve(data.result);
    };
    port.postMessage({ id: crypto.randomUUID(), version: 3, command, request });
  });
}, { command, request, timeout });

try {
  await page.goto(url);
  await install(page);
  await page.locator('#new-project-input').setInputFiles(image);
  await page.waitForFunction(() => window.quanta.project() !== null, null, { timeout });
  const document = await page.evaluate(() => window.quanta.project());
  const { head } = await call('describe', { document });
  const { frame } = await call('render', { document, revision: head, long_edge: 640, targets: ['receipt'] });
  const request = { document, revision: head, frame: frame.id, model: 'mediapipe-portrait',
    idempotency_key: 'portrait-second', positive_points: [[484, 163]] };
  const portrait = await call('segment', request);
  assert.equal(portrait.metadata.selected_face, 2);
  assert.equal(portrait.metadata.faces.length, 2);
  assert.deepEqual(Object.keys(portrait.metadata.named_masks).sort(),
    ['body-skin', 'clothing', 'face-skin', 'hair', 'left-eye', 'lips', 'person', 'right-eye']);
  assert.deepEqual(await call('segment', request), portrait);

  await page.locator('#show-selection').click();
  await page.locator('#selection-canvas').waitFor({ state: 'visible', timeout });
  await page.locator('#selection-model').selectOption('mediapipe-portrait');
  const bounds = await page.locator('#selection-canvas').boundingBox();
  await page.mouse.click(bounds.x + 160 / 640 * bounds.width, bounds.y + 156 / 480 * bounds.height);
  await page.locator('#selection-preview').click();
  await page.waitForFunction(() => !document.querySelector('#selection-apply').disabled, null, { timeout });
  await page.locator('#selection-apply').click();
  await page.locator('#selection-dialog').waitFor({ state: 'hidden', timeout });
  const after = await call('describe', { document });
  const candidate = Object.values(after.revisions).find(revision => revision.id !== head);
  assert.ok(candidate);
  assert.ok(candidate.recipe.operations.some(node => node.type === 'exposure' && node.mask));
  await call('save', { document, revision: candidate.id, expected_head: head });
  const authored = await call('render', { document, revision: candidate.id, targets: ['receipt'] });
  const download = page.waitForEvent('download');
  await page.locator('#download-project').click();
  const archive = resolve(report, 'portrait.zip');
  await (await download).saveAs(archive);
  execFileSync('unzip', ['-q', archive, '-d', report]);
  const directories = await readdir(report);
  const nativeDocument = resolve(report, directories.find(name => name.endsWith('.quanta')));
  process.env.QUANTA_DISABLE_INFERENCE = '1';
  const nativeRender = cli(native, 'render', { document: nativeDocument, revision: candidate.id, targets: ['receipt'] });
  assert.equal(nativeRender.pixel_digest, authored.pixel_digest);
  cli(native, 'verify', { document: nativeDocument });

  await page.waitForFunction(() => navigator.serviceWorker.controller !== null, null, { timeout });
  await page.evaluate(async () => {
    await new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase('quanta-models');
      request.onsuccess = resolve;
      request.onerror = reject;
      request.onblocked = () => reject(new Error('The model cache is still open'));
    });
  });
  await context.setOffline(true);
  await page.reload();
  await page.waitForFunction(id => window.quanta?.project() === id, document, { timeout });
  assert.deepEqual(await call('segment', request), portrait);
  const replayed = await call('render', { document, revision: candidate.id, targets: ['receipt'] });
  assert.equal(replayed.pixel_digest, authored.pixel_digest);

  const { id: exposure } = candidate.recipe.operations.find(node => node.type === 'exposure');
  const revised = cli(native, 'apply', { document: nativeDocument, base_revision: candidate.id, edits: [
    { action: 'set', node_id: exposure, params: { ev: 0.18 } },
  ] }).revision.id;
  cli(native, 'save', { document: nativeDocument, revision: revised, expected_head: candidate.id });
  const nativeChanged = cli(native, 'render', { document: nativeDocument, revision: revised, targets: ['receipt'] });
  const transfer = resolve(report, 'native-retouch.quanta');
  cli(native, 'backup', { document: nativeDocument, destination: transfer, bundle_source: true });
  const entries = new Map();
  entries.set('manifest.json', new Blob([await readFile(resolve(transfer, 'manifest.json'))]));
  async function addObjects(directory) {
    for (const item of await readdir(resolve(transfer, directory), { withFileTypes: true })) {
      const path = `${directory}/${item.name}`;
      if (item.isDirectory()) await addObjects(path);
      else entries.set(path, new Blob([await readFile(resolve(transfer, path))]));
    }
  }
  await addObjects('objects');
  const nativeArchive = await writeProjectArchive('native-retouch.quanta', entries);
  const archivePath = resolve(report, nativeArchive.name);
  await writeFile(archivePath, new Uint8Array(await nativeArchive.blob.arrayBuffer()));
  const fresh = await browser.newContext({ viewport: { width: 1360, height: 870 } });
  const returned = await fresh.newPage();
  await returned.goto(url);
  await returned.locator('#archive-input').setInputFiles(archivePath);
  await returned.locator('#edit-copy').click({ timeout });
  await returned.locator('#save-project').waitFor({ state: 'visible', timeout });
  const statuses = await returned.evaluate(() => window.quanta.models.status());
  assert.equal(statuses.find(pack => pack.id === 'mediapipe-portrait').status, 'missing');
  const crossHost = await call('render', { document, revision: revised, targets: ['receipt'] }, returned);
  assert.equal(crossHost.pixel_digest, nativeChanged.pixel_digest);

  await install(returned);
  const naturalFixture = fileURLToPath(new URL('../fixtures/portrait-validation/group-dog-show.png', import.meta.url));
  assert.equal(digest(await readFile(naturalFixture)), '7a9135f17bec9402d5eb1e8cd306571fec039242cc0fbdb2e5f1e4551401a423');
  await returned.locator('#new-project-input').setInputFiles(naturalFixture);
  await returned.waitForFunction(id => window.quanta?.project() && window.quanta.project() !== id, document, { timeout });
  const naturalDocument = await returned.evaluate(() => window.quanta.project());
  const naturalHead = (await call('describe', { document: naturalDocument }, returned)).head;
  const naturalFrame = (await call('render', { document: naturalDocument, revision: naturalHead, targets: ['receipt'] }, returned)).frame;
  const distant = await call('segment', { document: naturalDocument, revision: naturalHead, frame: naturalFrame.id,
    model: 'mediapipe-portrait', idempotency_key: 'distant-face', positive_points: [[34.5, 14.5]],
  }, returned);
  assert.equal(distant.metadata.person_detected, true);
  assert.ok(distant.metadata.selected_face && distant.metadata.named_masks['face-skin']);
  console.log(JSON.stringify({ document, revision: candidate.id, pixel_digest: replayed.pixel_digest,
    browser: browser.version(), native_replay: true, offline_browser_replay: true,
    native_to_browser_replay: true, native_revision_pixel_digest: crossHost.pixel_digest,
    distant_face_selected: distant.metadata.selected_face,
    selected_face: portrait.metadata.selected_face, rasters: portrait.mask_ids.length }));
} finally {
  await browser.close();
  server.close();
}
