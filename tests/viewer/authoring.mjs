import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertLocalRequests, browserResult as ok, browsers, callBrowser as call, callMcp, launchBrowser,
  pickFiles as pick, serveViewer, waitManaged as managed } from './local-browser.mjs';
import { cli, digest } from './projects.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const site = resolve(process.argv[2]);
const native = resolve(process.argv[3]);
const mcp = resolve(process.argv[4] ?? join(dirname(native), 'quanta-mcp'));
const source = join(root, 'tests/fixtures/orientation/portrait-6.jpg');
const { server, url, setServing } = await serveViewer(site);
const temp = await mkdtemp(join(tmpdir(), 'quanta-browser-author-'));

async function grantedFolderReplay(page, engine, revision, pixelDigest) {
  await page.locator('#project-tools').click();
  await page.locator('#export-folder').click();
  await page.locator('#toast').filter({ hasText: 'Project exported to portrait-6.quanta.' }).waitFor();
  const entries = await page.evaluate(async () => {
    if (window.__exportPickerMode !== 'readwrite') throw new Error('Write access was not explicitly selected');
    const folder = await (await navigator.storage.getDirectory()).getDirectoryHandle('portrait-6.quanta');
    const entries = [];
    async function read(handle, path) {
      for await (const entry of handle.values()) {
        const child = [...path, entry.name];
        if (entry.kind === 'directory') await read(entry, child);
        else entries.push([child, Array.from(new Uint8Array(await (await entry.getFile()).arrayBuffer()))]);
      }
    }
    await read(folder, []);
    return entries;
  });
  const document = join(temp, `${engine}-granted`, 'portrait-6.quanta');
  for (const [path, bytes] of entries) {
    const file = join(document, ...path);
    await mkdir(dirname(file), { recursive: true });
    await writeFile(file, Uint8Array.from(bytes));
  }
  cli(native, 'verify', { document });
  assert.equal(cli(native, 'render', { document, revision, targets: ['receipt'] }).pixel_digest, pixelDigest);
  await page.locator('#project-tools').click();
  await page.locator('#export-folder').click();
  await page.locator('#notice-message').filter({ hasText: 'A project already exists' }).waitFor();
}

async function run(browser, name) {
  const context = await browser.newContext({ viewport: { width: 1360, height: 870 } });
  const errors = [];
  const network = [];
  context.on('page', page => page.on('pageerror', error => errors.push(error.message)));
  context.on('request', request => network.push([request.method(), request.url(), request.postData()]));
  try {
    const page = await context.newPage();
    const grantedExport = ['chromium', 'chrome', 'edge'].includes(name);
    if (grantedExport) await page.addInitScript(() => {
      // Exercise the browser's actual writable handles with an already granted test directory.
      Object.defineProperties(navigator.storage, {
        estimate: { value: async () => ({ usage: 90 * 1024 * 1024, quota: 100 * 1024 * 1024 }) },
        persisted: { value: async () => Boolean(window.__persistedProjectStorage) },
        persist: { value: async () => { window.__persistedProjectStorage = true; return true; } },
      });
      window.showDirectoryPicker = ({ mode }) => {
        window.__exportPickerMode = mode;
        return navigator.storage.getDirectory();
      };
    });
    await page.goto(url);
    if (name === 'chrome' || name === 'chromium') {
      await page.locator('#welcome').evaluate((welcome, bytes) => {
        const transfer = new DataTransfer();
        transfer.items.add(new File([Uint8Array.from(bytes)], 'portrait-6.jpg', { type: 'image/jpeg' }));
        welcome.dispatchEvent(new DragEvent('drop', { dataTransfer: transfer, bubbles: true, cancelable: true }));
      }, [...await readFile(source)]);
    } else {
      await pick(page, '#welcome-new', source);
    }
    await managed(page);
    const document = await page.evaluate(() => window.quanta.project());
    const initial = await ok(page, 'describe', { document, operation: 'exposure' });
    const { head } = initial;
    assert.equal(initial.source.identity.interpretation.orientation, 6);
    assert.ok(initial.models.some(({ id }) => id === 'cpu-point-v2'));
    assert.ok((await ok(page, 'discover', { document })).recipes.length);
    await page.locator('#show-selection').click();
    const canvas = page.locator('#selection-canvas');
    await canvas.waitFor();
    const size = await canvas.evaluate(canvas => [canvas.width, canvas.height]);
    assert.deepEqual(size, [32, 48]);
    const tool = page.locator('#selection-tool');
    const previewMask = async () => {
      await page.locator('#selection-preview').click();
      await page.locator('#selection-apply:enabled').waitFor();
    };
    await tool.selectOption('gradient');
    await canvas.press('ArrowRight');
    await previewMask();
    await tool.selectOption('radial_gradient');
    assert.ok(await page.locator('#selection-apply').isDisabled());
    const box = await canvas.boundingBox();
    await page.mouse.move(box.x + box.width * 0.86, box.y + box.height * 0.5);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * 0.8, box.y + box.height * 0.65, { steps: 5 });
    await page.mouse.up();
    await page.locator('#selection-invert').check();
    await page.locator('#selection-opacity').press('ArrowLeft');
    await page.locator('#selection-view').selectOption('coverage');
    await previewMask();
    const { masks } = await ok(page, 'describe', { document });
    assert.ok(Object.values(masks).some(({ kind }) => kind.type === 'gradient' && kind.start[0] === 17));
    const adjusted = Object.values(masks).find(({ kind }) => kind.type === 'adjust').kind;
    assert.equal(adjusted.opacity, 0.99);
    assert.equal(adjusted.invert, true);
    assert.equal(masks[adjusted.mask].kind.type, 'radial_gradient');
    assert.ok(masks[adjusted.mask].kind.rotation_degrees > 10);
    await page.locator('#selection-dialog header button').click();
    await page.locator('#show-selection').click();
    await canvas.waitFor();
    const bounds = await canvas.boundingBox();
    await canvas.click({ position: { x: bounds.width * 0.25, y: bounds.height * 0.25 } });
    await page.locator('#selection-preview').click();
    await page.waitForFunction(() => document.querySelector('#selection-status').textContent.startsWith('Mask ready.'));
    await page.locator('#selection-feather').press('ArrowRight');
    await previewMask();
    assert.equal(Object.keys((await ok(page, 'describe', { document })).inferences).length, 1);
    await page.locator('#selection-feather').press('Home');
    await page.locator('#selection-mode').selectOption('exclude');
    await canvas.click({ position: { x: bounds.width * 0.75, y: bounds.height * 0.75 } });
    await page.locator('#selection-preview').click();
    await page.waitForFunction(() => document.querySelector('#selection-status').textContent.startsWith('Mask ready.'));
    await page.locator('#selection-apply').click();
    await page.locator('#selection-dialog').waitFor({ state: 'hidden' });
    await page.locator('#comparison-photo-b canvas').waitFor();
    const candidate = await page.locator('#comparison-photo-b canvas').getAttribute('data-revision');
    const edited = await ok(page, 'describe', { document, revision: candidate });
    assert.equal(edited.head, head);
    assert.equal(edited.revision.parent, head);
    assert.equal(Object.keys(edited.inferences).length, 2);
    const mask = edited.revision.recipe.operations[0].mask;
    assert.equal(edited.masks[mask].kind.type, 'raster');
    const correction = Object.values(edited.inferences).find(record => record.mask_ids.includes(mask) && record.metadata.prompt.negative_points.length);
    assert.equal(correction.metadata.prompt.negative_points.length, 1);
    await page.locator('#save-project').click();
    await page.locator('#save-project:disabled').waitFor();
    assert.equal((await ok(page, 'describe', { document })).head, candidate);

    const second = await context.newPage();
    await second.goto(url);
    await managed(second);
    const create = async (tab, id, ev) => (await ok(tab, 'apply', { document, base_revision: candidate,
      edits: [{ action: 'insert', node: { id, type: 'exposure', version: 1, params: { ev } } }] })).revision.id;
    const [a, b] = await Promise.all([create(page, 'race-a', 0.15), create(second, 'race-b', -0.15)]);
    const outcomes = await Promise.all([call(page, 'save', { document, revision: a, expected_head: candidate }),
      call(second, 'save', { document, revision: b, expected_head: candidate })]);
    assert.equal(outcomes.filter(({ type }) => type === 'result').length, 1);
    assert.equal(outcomes.find(({ type }) => type === 'error').error.code, 'head_conflict');
    const saved = outcomes.find(({ type }) => type === 'result').result.revision.id;
    await second.close();

    await page.evaluate(() => {
      const put = IDBObjectStore.prototype.put;
      IDBObjectStore.prototype.put = function (value, key) {
        if (key?.[1] === 'manifest.json') throw new DOMException('Test full storage', 'QuotaExceededError');
        return put.call(this, value, key);
      };
    });
    const failed = await call(page, 'save', { document, revision: candidate, expected_head: saved });
    assert.equal(failed.error.code, 'storage_quota');
    await page.reload();
    await managed(page);
    assert.equal((await ok(page, 'describe', { document })).head, saved);

    const snapshot = page.waitForEvent('download');
    await page.locator('#project-tools').click();
    await page.locator('#download-project').click();
    const archive = join(temp, `${name}.zip`);
    await (await snapshot).saveAs(archive);
    const extract = join(temp, name);
    execFileSync('unzip', ['-q', archive, '-d', extract]);
    const portable = join(extract, 'portrait-6.quanta');
    const browserArtifacts = await call(page, 'render', { document, revision: saved });
    assert.equal(browserArtifacts.type, 'result', JSON.stringify(browserArtifacts.error));
    const browserRender = browserArtifacts.result;
    assert.equal(browserArtifacts.files.preview.digest, browserRender.preview.digest);
    assert.equal(browserArtifacts.files.pixels.digest, browserRender.pixel_digest);
    assert.deepEqual([browserRender.frame.width, browserRender.frame.height], [32, 48]);
    if (grantedExport) await grantedFolderReplay(page, name, saved, browserRender.pixel_digest);
    process.env.QUANTA_DISABLE_INFERENCE = '1';
    try {
      const info = cli(native, 'open', { document: portable });
      assert.equal(info.head, saved);
      assert.equal(info.models.length, 0);
      assert.equal(info.inferences[correction.metadata.idempotency_key].metadata.raster_digest, correction.metadata.raster_digest);
      assert.equal(cli(native, 'render', { document: portable, revision: saved, targets: ['receipt'] }).pixel_digest, browserRender.pixel_digest);
      assert.equal((await callMcp(mcp, 'render', { document: portable, revision: saved, targets: ['receipt'] })).pixel_digest, browserRender.pixel_digest);
      cli(native, 'verify', { document: portable });
    } finally {
      delete process.env.QUANTA_DISABLE_INFERENCE;
    }

    const follow = cli(native, 'apply', { document: portable, base_revision: saved,
      edits: [{ action: 'insert', node: { id: 'native-followup', type: 'exposure', version: 1, params: { ev: 0.125 } } }] }).revision.id;
    cli(native, 'save', { document: portable, revision: follow, expected_head: saved });
    const independent = await browser.newContext();
    try {
      const reverse = await independent.newPage();
      await reverse.goto(url);
      await pick(reverse, '#welcome-archive', archive);
      await reverse.locator('#photo canvas[data-revision="' + saved + '"]').waitFor();
      await reverse.reload();
      await pick(reverse, '#welcome-import', portable);
      await reverse.locator('#photo canvas[data-revision="' + follow + '"]').waitFor();
      const replay = await call(reverse, 'export', { document, revision: follow, destination: 'replayed.png', format: 'png' });
      assert.equal(replay.type, 'result', JSON.stringify(replay.error));
      const nativeReplay = join(extract, 'native-replay.png');
      cli(native, 'export', { document: portable, revision: follow, destination: nativeReplay, format: 'png' });
      assert.equal(replay.files.image.digest, digest(await readFile(nativeReplay)));
      const mutation = await call(reverse, 'save', { document, revision: saved, expected_head: follow });
      assert.equal(mutation.error?.code, 'read_only_project');
    } finally { await independent.close(); }

    await page.waitForFunction(() => navigator.serviceWorker?.controller);
    setServing(false);
    await page.reload({ waitUntil: 'domcontentloaded' });
    await managed(page);
    assert.equal((await ok(page, 'describe', { document })).head, saved);
    assert.equal((await ok(page, 'render', { document, revision: saved, targets: ['receipt'] })).pixel_digest, browserRender.pixel_digest);
    await page.locator('#show-export').click();
    await page.locator('#download-export:enabled').waitFor();
    const arriving = page.waitForEvent('download');
    await page.locator('#download-export').click();
    const exported = await arriving;
    const image = join(temp, `${name}.png`);
    await exported.saveAs(image);
    const reference = join(temp, `${name}-native.png`);
    cli(native, 'export', { document: portable, revision: saved, destination: reference, format: 'png' });
    assert.equal(digest(await readFile(image)), digest(await readFile(reference)));
    await page.locator('#export-dialog').press('Escape');
    await page.locator('#show-manual-edit').click();
    const editor = page.locator('#manual-edit-dialog');
    await editor.locator('#manual-edit-stage').waitFor();
    const crop = editor.locator('#manual-edit-canvas');
    const cropBounds = await crop.boundingBox();
    await page.mouse.move(cropBounds.x + cropBounds.width / 4, cropBounds.y + cropBounds.height / 4);
    await page.mouse.down();
    await page.mouse.move(cropBounds.x + cropBounds.width * 0.75, cropBounds.y + cropBounds.height * 0.75);
    await page.mouse.up();
    assert.equal(await editor.locator('#manual-crop-enabled').isChecked(), true);
    await editor.locator('#manual-exposure').fill('0.25');
    for (const [name, value] of [['x', 8], ['y', 12], ['width', 16], ['height', 24]]) {
      await editor.locator(`#manual-crop-${name}`).fill(String(value));
    }
    await editor.locator('#manual-edit-apply').click();
    await editor.waitFor({ state: 'hidden' });
    const preview = page.locator('#comparison-photo-b canvas');
    await page.waitForFunction(prior => {
      const shown = document.querySelector('#comparison-photo-b canvas');
      return shown?.dataset.revision && shown.dataset.revision !== prior;
    }, saved);
    const cropCandidate = await preview.getAttribute('data-revision');
    const cropped = await ok(page, 'describe', { document, revision: cropCandidate });
    assert.equal(cropped.head, saved);
    assert.deepEqual(cropped.revision.recipe.operations.find(node => node.type === 'crop').params,
      { x: 8, y: 12, width: 16, height: 24 });
    await page.locator('#save-project').click();
    await page.locator('#save-project:disabled').waitFor();
    assert.equal((await ok(page, 'describe', { document })).head, cropCandidate);
    if (grantedExport) {
      await page.locator('#project-tools').click();
      await page.getByRole('button', { name: 'Browser storage' }).click();
      const storage = page.getByRole('dialog', { name: 'Browser storage' });
      await storage.getByText('Browser storage is nearly full.', { exact: false }).waitFor();
      await storage.getByRole('button', { name: 'Request persistent storage' }).click();
      await storage.getByText('Persistent storage is active.', { exact: false }).waitFor();
      const backupPromise = page.waitForEvent('download');
      await storage.getByRole('button', { name: 'Export project backup' }).click();
      const cropArchive = join(temp, `${name}-offline-crop.zip`);
      await (await backupPromise).saveAs(cropArchive);
      const cropDir = join(temp, `${name}-offline-crop`);
      execFileSync('unzip', ['-q', cropArchive, '-d', cropDir]);
      const reopened = cli(native, 'describe', { document: join(cropDir, 'portrait-6.quanta') });
      assert.equal(reopened.head, cropCandidate);
      assert.deepEqual([reopened.resolved_plan.output_grid.width, reopened.resolved_plan.output_grid.height], [16, 24]);
    }
    assert.deepEqual(errors, []);
    assertLocalRequests(network, url);
    console.log(`${name} ${browser.version()}: browser import, CPU V2 correction, compare, save, multi-tab CAS, quota rollback, CLI/MCP reopen, read-only native project replay, offline crop and export${grantedExport ? ', plus granted-folder write and native replay' : ''} passed`);
  } finally {
    setServing(true);
    await context.close();
  }
}

try {
  for (const name of browsers) {
    const browser = await launchBrowser(name);
    try { await run(browser, name); }
    finally { await browser.close(); }
  }
} finally {
  server.close();
  await rm(temp, { force: true, recursive: true });
}
