import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertLocalRequests, browserResult, browsers, callBrowser, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest, objectPath } from './projects.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const site = resolve(process.argv[2]);
const cliPath = resolve(process.argv[3]);
const mcpPath = resolve(process.argv[4] ?? join(dirname(cliPath), 'quanta-mcp'));
const pack = resolve(process.env.QUANTA_TEST_STYLE_PACK_DIR);
const packFiles = ['manifest.json', 'style-prediction.onnx', 'style-transfer.onnx'].map((name) => join(pack, name));
const fixture = (name) => join(root, 'tests/fixtures/segmentation-held-out', name);
const source = process.env.QUANTA_TEST_STYLE_SOURCE || fixture('lunar-astronaut.png');
const firstReference = fixture('earthrise.png');
const secondReference = fixture('camera-hair.png');
const { server, url, setServing } = await serveViewer(site);
const temp = await mkdtemp(join(tmpdir(), 'quanta-style-browser-'));

async function run(browser, directory, engine) {
  const context = await browser.newContext();
  const requests = [];
  context.on('request', req => requests.push([req.method(), req.url(), req.postData()]));
  try {
    const page = await context.newPage();
    await page.goto(url);
    await page.waitForFunction(() => navigator.serviceWorker?.controller, {}, { timeout: 60_000 });
    setServing(false);
    await pickFiles(page, '#welcome-model', packFiles);
    await page.locator('#toast').filter({ hasText: 'Installed quanta-magenta-style-onnx' }).waitFor();
    await pickFiles(page, '#welcome-new', source);
    await waitManaged(page);
    const document = await page.evaluate(() => window.quanta.project());
    const original = await browserResult(page, 'describe', { document });
    assert.equal(original.model_packs.find(({ id }) => id === 'quanta-magenta-style-onnx').status, 'installed');
    const { head } = original;
    const settings = { targets: ['receipt'] };
    const render = async (revision) => browserResult(page, 'render', { document, revision, ...settings });
    const before = await render(head);
    const { width, height } = before.frame;
    const tileCount = Math.ceil(width / 256) * Math.ceil(height / 256);
    const position = (x, y) => [x * width / 320, y * height / 312];
    const selection = await browserResult(page, 'segment', { document, model: 'cpu-point-v2', revision: head,
      frame: before.frame.id, idempotency_key: 'styled-source-mask', positive_points: [position(142, 122)], negative_points: [position(290, 15)] });
    const [mask] = selection.mask_ids;

    await page.locator('#show-style').click();
    await page.locator('#style-reference').setInputFiles(firstReference);
    await page.locator('#style-mask').selectOption(mask);
    const previewTime = performance.now();
    await page.locator('#style-preview').click();
    await page.locator('#style-preview-image').waitFor({ timeout: 45_000 });
    await page.waitForFunction(() => Math.max(document.querySelector('#style-preview-image').naturalWidth,
      document.querySelector('#style-preview-image').naturalHeight) === 384);
    const previewMs = Math.round(performance.now() - previewTime);
    const afterPreview = await browserResult(page, 'describe', { document });
    assert.equal(afterPreview.head, head);
    assert.deepEqual(Object.keys(afterPreview.revisions), [head]);
    const time = performance.now();
    await page.locator('#style-submit').click();
    await page.locator('#style-dialog').waitFor({ state: 'hidden', timeout: 120_000 });
    const firstMs = Math.round(performance.now() - time);
    await page.locator('#comparison-photo-b canvas').waitFor({ timeout: 90_000 });
    const selected = await page.locator('#comparison-photo-b canvas').getAttribute('data-revision');
    const styled = await browserResult(page, 'describe', { document, revision: selected });
    const [node] = styled.revision.recipe.operations;
    assert.equal(node.type, 'reference_style');
    assert.equal(node.mask, mask);
    const receipt = Object.values(styled.inferences).find(({ metadata }) => metadata.candidate === selected).metadata;
    assert.equal(receipt.reference_sha256, digest(await readFile(firstReference)));
    assert.equal(receipt.patches.length, tileCount);
    assert.deepEqual(receipt.patches, node.params.patches);
    const first = await render(selected);
    assert.notEqual(first.pixel_digest, before.pixel_digest);

    const alternative = async (id, reference) => {
      const reply = await callBrowser(page, 'style', { document, revision: head, id, reference: basename(reference) }, {
        reference: { name: basename(reference), bytes: Array.from(await readFile(reference)) },
      });
      assert.equal(reply.type, 'result', JSON.stringify(reply.error));
      assert.equal(reply.progress.filter(({ phase }) => phase === 'inference').length, tileCount);
      return reply.result;
    };
    const different = await alternative('alternate_reference', secondReference);
    assert.notEqual(different.inference.embedding_sha256, receipt.embedding_sha256);
    assert.notDeepEqual(different.inference.patches, receipt.patches);
    const repeated = await alternative('repeat_reference', firstReference);
    assert.equal(repeated.inference.embedding_sha256, receipt.embedding_sha256);
    assert.deepEqual(repeated.inference.patches, receipt.patches);
    const invalid = await callBrowser(page, 'apply', { document, base_revision: selected, edits: [
      { action: 'insert', node: { id: 'changed_upstream', type: 'exposure', version: 1, params: { ev: 0.2 } } },
    ] });
    assert.equal(invalid.error.code, 'stale_style_result');
    const { revision: zero } = await browserResult(page, 'apply', { document, base_revision: selected, edits: [
      { action: 'set', node_id: node.id, params: { strength: 0 } },
    ] });
    assert.equal((await render(zero.id)).pixel_digest, before.pixel_digest);

    await page.locator('#save-project').click();
    await page.locator('#save-project:disabled').waitFor();
    const arriving = page.waitForEvent('download');
    await page.locator('#download-project').click();
    const archive = join(directory, 'style.zip');
    await (await arriving).saveAs(archive);
    execFileSync('unzip', ['-q', archive, '-d', directory]);
    const portable = join(directory, basename(source, extname(source)) + '.quanta');
    for (const id of receipt.patches) assert.equal(digest(await readFile(join(portable, objectPath(id)))), id);
    const env = { ...process.env, QUANTA_DISABLE_INFERENCE: '1' };
    const replay = { document: portable, revision: selected, ...settings };
    assert.equal(cli(cliPath, 'verify', { document: portable }, env).source_verified, true);
    assert.equal(cli(cliPath, 'open', { document: portable }, env).head, selected);
    assert.equal(cli(cliPath, 'render', replay, env).pixel_digest, first.pixel_digest);
    assert.equal((await callMcp(mcpPath, 'render', replay, env)).pixel_digest, first.pixel_digest);

    await page.evaluate(() => new Promise((resolve, reject) => {
      const deletion = indexedDB.deleteDatabase('quanta-models');
      deletion.onsuccess = resolve;
      deletion.onerror = () => reject(deletion.error);
    }));
    await page.reload({ waitUntil: 'domcontentloaded' });
    await waitManaged(page);
    assert.equal((await render(selected)).pixel_digest, first.pixel_digest);
    const image = await callBrowser(page, 'export', { document, revision: selected, destination: 'style.png', format: 'png', compression: 'none' });
    assert.equal(image.type, 'result', JSON.stringify(image.error));
    const nativeImage = join(directory, 'reference.png');
    cli(cliPath, 'export', { document: portable, revision: selected, destination: nativeImage, format: 'png', compression: 'none' }, env);
    assert.equal(image.files.image.digest, digest(await readFile(nativeImage)));
    assertLocalRequests(requests, url, engine);
    return { width, height, firstMs, previewMs, patches: receipt.patches, pixel: first.pixel_digest };
  } finally { setServing(true); await context.close(); }
}

try {
  for (const engine of browsers) {
    const browser = await launchBrowser(engine);
    const directory = await mkdtemp(join(temp, `${engine}-`));
    try { console.log(JSON.stringify({ browser: `${engine} ${browser.version()}`, ...await run(browser, directory, engine), result: 'pass' })); }
    finally { await browser.close(); }
  }
} finally {
  server.close();
  await rm(temp, { force: true, recursive: true });
}
