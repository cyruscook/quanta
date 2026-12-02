import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { browserResult as result, browsers, callBrowser, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest, objectPath } from './projects.mjs';

const [site, native, mcp, pack, source] = process.argv.slice(2).map(path => resolve(path));
assert(source, 'Pass the built viewer, CLI, MCP, model pack directory, and source path.');
const model = 'quanta-depth-anything-v2-small-fp32';
const temporary = await mkdtemp(join(tmpdir(), 'quanta-depth-model-'));
const { server, url, setServing } = await serveViewer(site);

async function test(browser, engine) {
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await page.goto(url);
    await page.waitForFunction(() => navigator.serviceWorker?.controller);
    setServing(false);
    await pickFiles(page, '#welcome-model', [join(pack, 'manifest.json'), join(pack, 'depth-anything-fp32.onnx')]);
    await page.locator('#toast').filter({ hasText: `Installed ${model}` }).waitFor();
    await page.reload({ waitUntil: 'domcontentloaded' });
    await pickFiles(page, '#welcome-new', source);
    await waitManaged(page);
    const document = await page.evaluate(() => window.quanta.project());
    const { head } = await result(page, 'describe', { document });
    const initial = await result(page, 'render', { document, revision: head, targets: ['receipt'] });
    const frame = initial.frame.id;
    const browserRequest = { document, revision: head, frame, model, idempotency_key: 'browser-depth' };
    const then = performance.now();
    const { inference } = await result(page, 'depth', browserRequest);
    const browserMs = performance.now() - then;
    assert.equal(inference.runtime, 'onnxruntime-web-wasm-1.23.2');
    assert.equal(inference.frame, frame);
    assert.equal((await result(page, 'describe', { document })).head, head);
    const mask = (await result(page, 'mask', {
      document, frame, geometry: { type: 'relative_depth_range', digest: inference.depth_map, min: 0.68, max: 1, feather: 0.1 },
    })).mask;
    const candidate = (await result(page, 'apply', {
      document, base_revision: head,
      edits: [{ action: 'insert', node: { id: 'depth-lift', type: 'exposure', version: 1, mask: mask.id, params: { ev: 0.5 } } }],
    })).revision.id;
    await result(page, 'save', { document, revision: candidate, expected_head: head });
    const after = await result(page, 'render', { document, revision: candidate, targets: ['receipt'] });
    assert.notEqual(after.pixel_digest, initial.pixel_digest);
    const arriving = page.waitForEvent('download');
    await page.locator('#download-project').click();
    const directory = join(temporary, engine);
    const archive = join(temporary, `${engine}.zip`);
    await (await arriving).saveAs(archive);
    execFileSync('unzip', ['-q', archive, '-d', directory]);
    const documentPath = join(directory, 'Motorcycle.quanta');
    const browserMap = await readFile(join(documentPath, objectPath(inference.depth_map)));
    assert.equal(digest(browserMap), inference.depth_map);
    const nativeRequest = { ...browserRequest, document: documentPath, idempotency_key: 'cli-depth' };
    const { inference: nativeMapReceipt } = cli(native, 'depth', nativeRequest);
    const { inference: mcpMapReceipt } = await callMcp(mcp, 'depth', { ...nativeRequest, idempotency_key: 'mcp-depth' });
    assert.equal(nativeMapReceipt.model_input_sha256, inference.model_input_sha256);
    assert.equal(nativeMapReceipt.depth_map, mcpMapReceipt.depth_map);
    const nativeMap = await readFile(join(documentPath, objectPath(nativeMapReceipt.depth_map)));
    assert.equal(nativeMap.length, browserMap.length);
    let max = 0;
    for (let offset = 224; offset < browserMap.length; offset += 2) {
      max = Math.max(max, Math.abs(browserMap.readUInt16LE(offset) - nativeMap.readUInt16LE(offset)));
    }
    assert.ok(max / 65535 <= 0.002, `Fresh native/WASM depth differs by ${max} UNORM16 codes`);
    const saved = { document: documentPath, revision: candidate, targets: ['receipt'] };
    process.env.QUANTA_DISABLE_INFERENCE = '1';
    try {
      assert.equal(cli(native, 'render', saved).pixel_digest, after.pixel_digest);
      assert.equal((await callMcp(mcp, 'render', saved)).pixel_digest, after.pixel_digest);
      const retained = cli(native, 'depth', { ...browserRequest, document: documentPath });
      assert.equal(retained.inference.depth_map, inference.depth_map);
    } finally {
      delete process.env.QUANTA_DISABLE_INFERENCE;
    }
    await page.evaluate(() => new Promise((resolveDeletion, reject) => {
      const deletion = indexedDB.deleteDatabase('quanta-models');
      deletion.onsuccess = resolveDeletion;
      deletion.onerror = () => reject(deletion.error);
    }));
    await page.reload({ waitUntil: 'domcontentloaded' });
    await waitManaged(page);
    assert.equal((await result(page, 'render', { document, revision: candidate, targets: ['receipt'] })).pixel_digest, after.pixel_digest);
    assert.equal((await result(page, 'depth', browserRequest)).inference.depth_map, inference.depth_map);
    const missing = await callBrowser(page, 'depth', { ...browserRequest, idempotency_key: 'missing-depth' });
    assert.equal(missing.error.code, 'model_unavailable');
    console.log(JSON.stringify({ engine, version: browser.version(), browserMs, grid: inference.size, maxUnormError: max, imageDigest: after.pixel_digest }));
  } finally {
    setServing(true);
    await context.close();
  }
}

try {
  for (const engine of browsers) {
    const browser = await launchBrowser(engine);
    try { await test(browser, engine); }
    finally { await browser.close(); }
  }
} finally {
  server.close();
  await rm(temporary, { recursive: true, force: true });
}
