import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertLocalRequests, browserResult, browsers, callBrowser, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest, objectPath } from './projects.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const site = resolve(process.argv[2]);
const binary = resolve(process.argv[3]);
const mcp = resolve(process.argv[4] ?? join(dirname(binary), 'quanta-mcp'));
const pack = resolve(process.env.QUANTA_TEST_GRADE_PACK_DIR);
const packArchive = process.env.QUANTA_TEST_GRADE_PACK_ZIP;
const source = join(root, 'benchmarks/agentic-drive/cases/photo-01/photo-01-source.jpg');
const manifest = join(pack, 'manifest.json');
const graph = join(pack, 'grade.onnx');
const bytes = await readFile(graph);
const registry = JSON.parse(await readFile(join(site, 'models', 'runtime.json'), 'utf8'));
const packUrl = registry.packs.find(({ manifest }) => manifest.id === 'quanta-adaptive-grade').download_url;
const uninstalled = packUrl ? 'downloadable' : 'missing';
const corrupt = Buffer.from(bytes);
corrupt[corrupt.length - 1] ^= 1;
const { server, url, setServing } = await serveViewer(site);
const temp = await mkdtemp(join(tmpdir(), 'quanta-grade-browser-'));

async function portableReplay(browser, directory) {
  const context = await browser.newContext();
  const requests = [];
  context.on('request', req => requests.push([req.method(), req.url(), req.postData()]));
  try {
    const page = await context.newPage();
    await page.goto(url);
    await page.waitForFunction(() => navigator.serviceWorker?.controller);
    setServing(false);
    const status = () => page.evaluate(() => window.quanta.models.status());
    assert.equal((await status()).find(({ id }) => id === 'quanta-adaptive-grade').status, uninstalled);
    if (packUrl) assert.equal(await page.locator('#welcome-download-model').getAttribute('href'), packUrl);
    await pickFiles(page, '#welcome-model', [
      { name: 'manifest.json', mimeType: 'application/json', buffer: await readFile(manifest) },
      { name: 'grade.onnx', mimeType: 'application/octet-stream', buffer: corrupt },
    ]);
    await page.waitForFunction(() => document.querySelector('#notice-message').textContent.includes('is damaged'));
    assert.equal((await status()).find(({ id }) => id === 'quanta-adaptive-grade').status, uninstalled);
    await pickFiles(page, '#welcome-model', packArchive || [manifest, graph]);
    await page.locator('#toast').filter({ hasText: 'Installed quanta-adaptive-grade' }).waitFor();
    await page.reload({ waitUntil: 'domcontentloaded' });
    await page.locator('#welcome-model').waitFor();
    assert.equal((await status()).find(({ id }) => id === 'quanta-adaptive-grade').status, 'installed');
    await pickFiles(page, '#welcome-new', source);
    await waitManaged(page);
    const document = await page.evaluate(() => window.quanta.project());
    const discovered = await browserResult(page, 'describe', { document });
    assert.equal(discovered.model_packs.find(({ id }) => id === 'quanta-adaptive-grade').status, 'installed');
    const { head } = discovered;
    const baseline = await browserResult(page, 'render', { document, revision: head, long_edge: 96, targets: ['receipt'] });
    await page.locator('#show-grade').click();
    assert.equal(await page.locator('#grade-strength').inputValue(), '0.45');
    const started = performance.now();
    await page.locator('#grade-submit').click();
    await page.locator('#grade-dialog').waitFor({ state: 'hidden' });
    const firstMs = performance.now() - started;
    await page.locator('#comparison-photo-b canvas').waitFor({ timeout: 90_000 });
    const revision = await page.locator('#comparison-photo-b canvas').getAttribute('data-revision');
    const candidate = await browserResult(page, 'describe', { document, revision });
    const [node] = candidate.revision.recipe.operations;
    assert.equal(node.type, 'adaptive_grade');
    assert.equal(node.params.strength, 0.45);
    const receipt = Object.values(candidate.inferences).find(({ metadata }) => metadata.candidate === revision).metadata;
    assert.equal(receipt.runtime, 'onnxruntime-web-wasm-1.23.2');
    assert.equal(receipt.lut_sha256, node.params.lut);
    const rendered = await browserResult(page, 'render', { document, revision, long_edge: 96, targets: ['receipt'] });
    assert.notEqual(rendered.pixel_digest, baseline.pixel_digest);
    const { revision: zero } = await browserResult(page, 'apply', { document, base_revision: revision, edits: [
      { action: 'set', node_id: node.id, params: { strength: 0 } },
    ] });
    assert.equal((await browserResult(page, 'render', { document, revision: zero.id, long_edge: 96, targets: ['receipt'] })).pixel_digest,
      baseline.pixel_digest);
    await page.locator('#save-project').click();
    await page.locator('#save-project:disabled').waitFor();
    const arriving = page.waitForEvent('download');
    await page.locator('#project-tools').click();
    await page.locator('#download-project').click();
    const zip = join(directory, 'grade.zip');
    await (await arriving).saveAs(zip);
    execFileSync('unzip', ['-q', zip, '-d', directory]);
    const portable = join(directory, 'photo-01-source.quanta');
    const lut = await readFile(join(portable, objectPath(receipt.lut_sha256)));
    assert.equal(lut.length, 431244);
    assert.equal(digest(lut), receipt.lut_sha256);

    process.env.QUANTA_DISABLE_INFERENCE = '1';
    try {
      cli(binary, 'verify', { document: portable });
      const replay = { document: portable, revision, long_edge: 96, targets: ['receipt'] };
      assert.equal(cli(binary, 'render', replay).pixel_digest, rendered.pixel_digest);
      assert.equal((await callMcp(mcp, 'render', replay)).pixel_digest, rendered.pixel_digest);
    } finally { delete process.env.QUANTA_DISABLE_INFERENCE; }

    // Reloading abandons the worker session. Deleting the pack leaves the committed LUT intact.
    await page.evaluate(() => new Promise((resolve, reject) => {
      const deletion = indexedDB.deleteDatabase('quanta-models');
      deletion.onsuccess = resolve;
      deletion.onerror = () => reject(deletion.error);
    }));
    await page.reload({ waitUntil: 'domcontentloaded' });
    await waitManaged(page);
    assert.equal((await status()).find(({ id }) => id === 'quanta-adaptive-grade').status, uninstalled);
    assert.equal((await browserResult(page, 'describe', { document })).head, revision);
    assert.equal((await browserResult(page, 'render', { document, revision, long_edge: 96, targets: ['receipt'] })).pixel_digest,
      rendered.pixel_digest);
    const missing = await callBrowser(page, 'grade', { document, revision: head, id: 'missing_pack' });
    assert.equal(missing.error.code, 'model_unavailable');
    const image = await callBrowser(page, 'export', { document, revision, destination: 'grade.png', format: 'png', compression: 'none' });
    assert.equal(image.type, 'result', JSON.stringify(image.error));
    const imagePath = join(directory, 'native.png');
    cli(binary, 'export', { document: portable, revision, destination: imagePath, format: 'png', compression: 'none' });
    assert.equal(image.files.image.digest, digest(await readFile(imagePath)));

    let freshLutMaxAbs;
    if (process.env.QUANTA_ONNXRUNTIME_LIBRARY && process.env.QUANTA_MODEL_PACKS_DIR) {
      const request = { document: portable, revision: head, id: 'native-grade', strength: 0.85 };
      const nativeGrade = cli(binary, 'grade', request);
      const mcpGrade = await callMcp(mcp, 'grade', { ...request, id: 'mcp-grade' });
      assert.equal(nativeGrade.inference.input_sha256, receipt.input_sha256);
      assert.equal(nativeGrade.inference.lut_sha256, mcpGrade.inference.lut_sha256);
      const nativeLut = await readFile(join(portable, objectPath(nativeGrade.inference.lut_sha256)));
      freshLutMaxAbs = 0;
      for (let offset = 0; offset < lut.length; offset += 4) {
        freshLutMaxAbs = Math.max(freshLutMaxAbs, Math.abs(lut.readFloatLE(offset) - nativeLut.readFloatLE(offset)));
      }
      assert.ok(freshLutMaxAbs <= 2e-4, `Fresh cross-runtime LUT sample error: ${freshLutMaxAbs}`);
      const nativeRevision = nativeGrade.revision.id;
      cli(binary, 'save', { document: portable, revision: nativeRevision, expected_head: revision });
      setServing(true);
      const reopened = await browser.newContext();
      try {
        const reverse = await reopened.newPage();
        await reverse.goto(url);
        await pickFiles(reverse, '#welcome-import', portable);
        await reverse.locator(`#photo canvas[data-revision="${nativeRevision}"]`).waitFor();
        const encoding = { format: 'png', compression: 'none' };
        const replay = await callBrowser(reverse, 'export', { document, revision: nativeRevision, destination: 'native-grade.png', ...encoding });
        assert.equal(replay.type, 'result', JSON.stringify(replay.error));
        const nativeExport = join(directory, 'native-grade.png');
        cli(binary, 'export', { document: portable, revision: nativeRevision, destination: nativeExport, ...encoding });
        assert.equal(replay.files.image.digest, digest(await readFile(nativeExport)));
      } finally { await reopened.close(); }
    }
    assertLocalRequests(requests, url);
    return { firstMs: Math.round(firstMs), pack: receipt.pack_manifest_sha256, lut: receipt.lut_sha256, freshLutMaxAbs };
  } finally { setServing(true); await context.close(); }
}

try {
  for (const name of browsers) {
    const browser = await launchBrowser(name);
    const directory = await mkdtemp(join(temp, `${name}-`));
    try {
      const evidence = await portableReplay(browser, directory);
      console.log(JSON.stringify({ browser: `${name} ${browser.version()}`, ...evidence, result: 'pass' }));
    } finally { await browser.close(); }
  }
} finally {
  server.close();
  await rm(temp, { force: true, recursive: true });
}
