import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertLocalRequests, browserResult, callBrowser, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest, objectPath } from './projects.mjs';

const [tag, commit, site, native, pack, packArchive, output] = process.argv.slice(2);
assert.ok(output, 'Run scripts/check-live-portable-grade with the release tag and merged commit.');
const local = site.startsWith('https:') ? null : await serveViewer(site);
const url = local?.url ?? new URL('viewer/', site).href;
const expectedBuild = { version: tag.slice(1), commit, channel: 'release' };
const packId = 'quanta-adaptive-grade';
const packUrl = `https://github.com/cyruscook/quanta/releases/download/${tag}/${packId}-1.zip`;
const gradeStrength = 0.45;
const source = fileURLToPath(new URL('../fixtures/orientation/portrait-6.jpg', import.meta.url));
const manifest = join(pack, 'manifest.json');
const graph = join(pack, 'grade.onnx');
const manifestBytes = await readFile(manifest);
const graphBytes = await readFile(graph);
const archiveDigest = digest(await readFile(packArchive));
const graphPin = JSON.parse(manifestBytes).assets.find(({ name }) => name === 'grade.onnx');
assert.equal(graphBytes.length, graphPin.bytes);
assert.equal(digest(graphBytes), graphPin.sha256);

const quanta = join(native, 'quanta');
const mcp = join(native, 'quanta-mcp');
const nativeEnv = { ...process.env };
delete nativeEnv.QUANTA_DISABLE_INFERENCE;
const replayEnv = { ...nativeEnv, QUANTA_DISABLE_INFERENCE: '1' };
delete replayEnv.QUANTA_MODEL_PACKS_DIR;
delete replayEnv.QUANTA_ONNXRUNTIME_LIBRARY;
const renderSettings = { targets: ['receipt'] };
const encoding = { format: 'png', compression: 'none' };
const engine = process.env.QUANTA_LIVE_BROWSER ?? 'chromium';
const temp = await mkdtemp(join(tmpdir(), 'quanta-live-release-'));

function modelStatus(page) {
  return page.evaluate(async id => (await window.quanta.models.status()).find(pack => pack.id === id).status, packId);
}

async function prepareOffline(context, page) {
  await page.goto(url);
  const build = await page.evaluate(async () => (await fetch('../version.json')).json());
  assert.deepEqual(build, expectedBuild, 'The live page must serve the requested release build');
  const registry = await page.evaluate(async () => (await fetch('../models/runtime.json')).json());
  const registered = registry.packs.find(({ manifest }) => manifest.id === packId);
  assert.equal(registered.digest, digest(manifestBytes));
  assert.equal(registered.download_url, packUrl);
  await page.waitForFunction(() => navigator.serviceWorker?.controller);
  await context.setOffline(true);
  const uncachedRequest = await page.evaluate(async () => {
    try { await fetch('../version.json?verify-network-is-offline', { cache: 'no-store' }); return true; }
    catch { return false; }
  });
  assert.equal(uncachedRequest, false, 'An uncached request must fail while the installed app is offline');
  return build;
}

async function exportBrowser(page, document, revision) {
  const result = await callBrowser(page, 'export', { document, revision, destination: 'graded.png', ...encoding });
  assert.equal(result.type, 'result', JSON.stringify(result.error));
  return result.files.image.digest;
}

let browser;
try {
  browser = await launchBrowser(engine);
  const requests = [];
  const openContext = async () => {
    const context = await browser.newContext({ viewport: { width: 1360, height: 900 }, acceptDownloads: true });
    context.on('request', request => requests.push([request.method(), request.url(), request.postData()]));
    return { context, page: await context.newPage() };
  };
  const { context, page } = await openContext();
  const build = await prepareOffline(context, page);
  await page.locator('#welcome-download-model').waitFor();
  assert.equal(await page.locator('#welcome-download-model').getAttribute('href'), packUrl);
  assert.equal(await modelStatus(page), 'downloadable');
  await pickFiles(page, '#welcome-model', packArchive);
  await page.locator('#toast').filter({ hasText: `Installed ${packId}` }).waitFor().catch(async error => {
    throw new Error(`Grade ZIP installation did not complete. ${await page.locator('#notice-message').textContent()}`, { cause: error });
  });
  await page.reload({ waitUntil: 'domcontentloaded' });
  assert.equal(await modelStatus(page), 'installed');
  await pickFiles(page, '#welcome-new', source);
  await waitManaged(page);
  const document = await page.evaluate(() => window.quanta.project());
  const { head } = await browserResult(page, 'describe', { document });
  const baseline = await browserResult(page, 'render', { document, revision: head, ...renderSettings });
  await page.locator('#show-grade').click();
  assert.equal(Number(await page.locator('#grade-strength').inputValue()), gradeStrength);
  const started = performance.now();
  await page.locator('#grade-submit').click();
  await page.locator('#comparison-photo-a canvas').waitFor();
  const before = await page.locator('#comparison-photo-a canvas').getAttribute('data-revision');
  assert.equal(before, head);
  const candidate = page.locator('#comparison-photo-b canvas');
  await candidate.waitFor({ timeout: 90_000 });
  const gradeAndCompareMs = Math.round(performance.now() - started);
  const revision = await candidate.getAttribute('data-revision');
  const details = await browserResult(page, 'describe', { document, revision });
  assert.equal(details.head, head);
  assert.equal(details.revision.recipe.operations.find(({ type }) => type === 'adaptive_grade').params.strength, gradeStrength);
  const receipt = Object.values(details.inferences).find(({ metadata }) => metadata.candidate === revision).metadata;
  assert.equal(receipt.pack_manifest_sha256, digest(manifestBytes));
  assert.equal(receipt.runtime, 'onnxruntime-web-wasm-1.23.2');
  const authored = await browserResult(page, 'render', { document, revision, ...renderSettings });
  assert.notEqual(authored.pixel_digest, baseline.pixel_digest);
  await page.locator('#save-project').click();
  await page.locator('#save-project:disabled').waitFor();
  await page.evaluate(() => new Promise((resolve, reject) => {
    const removal = indexedDB.deleteDatabase('quanta-models');
    removal.onsuccess = resolve;
    removal.onerror = () => reject(removal.error);
    removal.onblocked = () => reject(new Error('The browser did not release its model cache'));
  }));
  await page.reload({ waitUntil: 'domcontentloaded' });
  await waitManaged(page);
  assert.equal(await modelStatus(page), 'downloadable');
  const missing = await callBrowser(page, 'grade', { document, revision: head, id: 'missing_pack' });
  assert.equal(missing.error.code, 'model_unavailable');
  assert.equal((await browserResult(page, 'describe', { document })).head, revision);
  const browserPng = await exportBrowser(page, document, revision);
  const arriving = page.waitForEvent('download');
  await page.locator('#project-tools').click();
  await page.locator('#download-project').click();
  const archive = join(output, 'browser-authored.zip');
  await (await arriving).saveAs(archive);
  await context.close();

  execFileSync('unzip', ['-q', archive, '-d', temp]);
  const portable = join(temp, 'portrait-6.quanta');
  const browserLut = await readFile(join(portable, objectPath(receipt.lut_sha256)));
  assert.equal(digest(browserLut), receipt.lut_sha256);
  assert.equal(cli(quanta, 'verify', { document: portable }, replayEnv).source_verified, true);
  const request = { document: portable, revision, ...renderSettings };
  assert.equal(cli(quanta, 'render', request, replayEnv).pixel_digest, authored.pixel_digest);
  assert.equal((await callMcp(mcp, 'render', request, replayEnv)).pixel_digest, authored.pixel_digest);
  const destination = join(output, 'browser-authored.png');
  cli(quanta, 'export', { document: portable, revision, destination, ...encoding }, replayEnv);
  assert.equal(digest(await readFile(destination)), browserPng);

  const nativeProject = join(temp, 'native-authored.quanta');
  const opened = cli(quanta, 'open', { document: nativeProject, source }, replayEnv);
  const nativeRequest = { document: nativeProject, revision: opened.head, id: 'native_grade' };
  const nativeGrade = cli(quanta, 'grade', nativeRequest, nativeEnv);
  const mcpGrade = await callMcp(mcp, 'grade', { ...nativeRequest, id: 'mcp_grade' }, nativeEnv);
  for (const { revision } of [nativeGrade, mcpGrade]) {
    assert.equal(revision.recipe.operations.find(({ type }) => type === 'adaptive_grade').params.strength, gradeStrength);
  }
  assert.equal(nativeGrade.inference.lut_sha256, mcpGrade.inference.lut_sha256);
  assert.equal(nativeGrade.inference.input_sha256, receipt.input_sha256);
  const nativeLut = await readFile(join(nativeProject, objectPath(nativeGrade.inference.lut_sha256)));
  assert.equal(nativeLut.length, browserLut.length);
  let freshLutMaxAbs = 0;
  for (let offset = 0; offset < nativeLut.length; offset += 4) {
    freshLutMaxAbs = Math.max(freshLutMaxAbs, Math.abs(nativeLut.readFloatLE(offset) - browserLut.readFloatLE(offset)));
  }
  assert.ok(freshLutMaxAbs <= 2e-4, `Fresh LUT difference ${freshLutMaxAbs}`);
  const nativeRevision = nativeGrade.revision.id;
  cli(quanta, 'save', { document: nativeProject, revision: nativeRevision, expected_head: opened.head }, replayEnv);

  const { context: reverseContext, page: reverse } = await openContext();
  await prepareOffline(reverseContext, reverse);
  assert.equal(await modelStatus(reverse), 'downloadable', 'The reverse browser profile should have no weights');
  await pickFiles(reverse, '#welcome-import', nativeProject);
  await reverse.locator(`#photo canvas[data-revision="${nativeRevision}"]`).waitFor();
  await reverse.locator('#edit-copy').click();
  await waitManaged(reverse);
  const reversedDocument = await reverse.evaluate(() => window.quanta.project());
  const render = { document: reversedDocument, revision: nativeRevision, ...renderSettings };
  const nativePixels = cli(quanta, 'render', { ...render, document: nativeProject }, replayEnv).pixel_digest;
  assert.equal((await browserResult(reverse, 'render', render)).pixel_digest, nativePixels);
  const edits = [{ action: 'set', node_id: nativeRequest.id, params: { strength: 0.37 } }];
  const { revision: edited } = await browserResult(reverse, 'apply', { document: reversedDocument, base_revision: nativeRevision, edits });
  const nativeEdit = cli(quanta, 'apply', { document: nativeProject, base_revision: nativeRevision, edits }, replayEnv);
  assert.equal(edited.id, nativeEdit.revision.id);
  await browserResult(reverse, 'save', { document: reversedDocument, revision: edited.id, expected_head: nativeRevision });
  await reverse.reload({ waitUntil: 'domcontentloaded' });
  await waitManaged(reverse);
  assert.equal((await browserResult(reverse, 'describe', { document: reversedDocument })).head, edited.id);
  const editedPng = await exportBrowser(reverse, reversedDocument, edited.id);
  const nativeEdited = join(output, 'native-project-browser-edited.png');
  cli(quanta, 'export', { document: nativeProject, revision: edited.id, destination: nativeEdited, ...encoding }, replayEnv);
  assert.equal(digest(await readFile(nativeEdited)), editedPng);
  assert.notEqual(editedPng, browserPng);
  assertLocalRequests(requests, url);

  const evidence = {
    result: 'pass', mode: local ? 'local-preflight' : 'published-pages', url, build,
    browser: { engine, version: browser.version() }, localGetRequests: requests.length,
    pack: { url: packUrl, zipSha256: archiveDigest, manifest: digest(manifestBytes), graph: graphPin.sha256, bytes: graphBytes.length },
    browserToNative: { revision, pixels: authored.pixel_digest, png: browserPng, lut: receipt.lut_sha256,
      defaultStrength: gradeStrength, gradeAndCompareMs, offlineReplayAfterPackRemoval: true },
    nativeToBrowser: { revision: nativeRevision, pixels: nativePixels, lut: nativeGrade.inference.lut_sha256,
      freshLutMaxAbs, editedRevision: edited.id, editedPng },
  };
  const json = JSON.stringify(evidence, null, 2) + '\n';
  await writeFile(join(output, 'live-grade.json'), json);
  process.stdout.write(json);
} finally {
  await browser?.close();
  local?.server.close();
  await rm(temp, { recursive: true, force: true });
}
