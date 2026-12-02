import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, extname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { chromium, firefox, webkit } from 'playwright';
import { cli, digest } from './projects.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const site = resolve(process.argv[2]);
const native = resolve(process.argv[3]);
const mcp = resolve(process.argv[4] ?? join(dirname(native), 'quanta-mcp'));
const source = join(root, 'tests/fixtures/orientation/portrait-6.jpg');
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.wasm': 'application/wasm' };
const engines = {
  chromium: [chromium, process.env.QUANTA_CHROMIUM_EXECUTABLE],
  chrome: [chromium, process.env.QUANTA_CHROME_EXECUTABLE, 'chrome'],
  edge: [chromium, process.env.QUANTA_EDGE_EXECUTABLE, 'msedge'],
  firefox: [firefox], webkit: [webkit],
};
const browsers = (process.env.QUANTA_VIEWER_BROWSERS ?? 'chromium,firefox,webkit').split(',');
const server = createServer(async (request, response) => {
  try {
    const url = new URL(request.url, 'http://localhost');
    const stem = /^\/quanta\/(|[\w.-]+|wasm\/[\w.-]+)$/u.exec(url.pathname)?.[1];
    if (request.method !== 'GET' || stem === undefined
        || url.search && !/^\?(?:probe|build=[a-f0-9]{40})$/u.test(url.search)) {
      response.writeHead(400).end();
      return;
    }
    const file = join(site, stem || 'index.html');
    const bytes = await readFile(file);
    response.writeHead(200, { 'Content-Type': types[extname(file)] ?? 'application/octet-stream' }).end(bytes);
  } catch {
    response.writeHead(404).end();
  }
}).listen(0, '127.0.0.1');
await once(server, 'listening');
const url = `http://127.0.0.1:${server.address().port}/quanta/`;
const temp = await mkdtemp(join(tmpdir(), 'quanta-browser-author-'));

async function call(page, command, request) {
  return page.evaluate(({ command, request }) => {
    const port = window.quanta.connect();
    return new Promise((resolve) => {
      port.onmessage = async ({ data }) => {
        if (data.type === 'progress') return;
        for (const [key, file] of Object.entries(data.files ?? {})) {
          const bytes = new Uint8Array(await crypto.subtle.digest('SHA-256', await file.arrayBuffer()));
          data.files[key] = { size: file.size, digest: [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('') };
        }
        port.postMessage({ id: 'close', type: 'close' });
        port.close();
        resolve(data);
      };
      port.postMessage({ id: 'test', version: 3, command, request });
    });
  }, { command, request });
}

async function ok(page, command, request) {
  const reply = await call(page, command, request);
  assert.equal(reply.type, 'result', JSON.stringify(reply.error));
  return reply.result;
}

async function pick(page, selector, path) {
  const chosen = page.waitForEvent('filechooser');
  await page.locator(selector).click();
  await (await chosen).setFiles(path);
}

async function managed(page) {
  await page.waitForFunction(() => document.querySelector('#project-mode').textContent === 'Browser project');
}

async function mcpReplay(document, revision) {
  const child = spawn(mcp, [], { env: { ...process.env, QUANTA_DISABLE_INFERENCE: '1' }, stdio: ['pipe', 'pipe', 'pipe'] });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const send = (message) => child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
  const next = async () => JSON.parse((await lines.next()).value);
  try {
    send({ id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {},
      clientInfo: { name: 'browser-authoring', version: '1' } } });
    assert.equal((await next()).result.serverInfo.name, 'quanta-mcp');
    send({ method: 'notifications/initialized' });
    send({ id: 2, method: 'tools/list' });
    const tools = (await next()).result.tools;
    assert.ok(tools.some(({ name }) => name === 'quanta_render'));
    send({ id: 3, method: 'tools/call', params: { name: 'quanta_render', arguments: { document, revision, targets: ['receipt'] } } });
    const result = (await next()).result.structuredContent;
    assert.equal(result.revision, revision);
    return result;
  } finally {
    child.kill();
  }
}

async function run(browser, name) {
  const context = await browser.newContext({ viewport: { width: 1360, height: 870 } });
  const errors = [];
  const network = [];
  context.on('page', page => page.on('pageerror', error => errors.push(error.message)));
  context.on('request', request => network.push([request.method(), request.url(), request.postData()]));
  try {
    const page = await context.newPage();
    await page.goto(url);
    await pick(page, '#welcome-new', source);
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
    const bounds = await canvas.boundingBox();
    await canvas.click({ position: { x: bounds.width * 0.25, y: bounds.height * 0.25 } });
    await page.locator('#selection-preview').click();
    await page.waitForFunction(() => document.querySelector('#selection-status').textContent.startsWith('Mask ready.'));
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
    process.env.QUANTA_DISABLE_INFERENCE = '1';
    try {
      const info = cli(native, 'open', { document: portable });
      assert.equal(info.head, saved);
      assert.equal(info.models.length, 0);
      assert.equal(info.inferences[correction.metadata.idempotency_key].metadata.raster_digest, correction.metadata.raster_digest);
      assert.equal(cli(native, 'render', { document: portable, revision: saved, targets: ['receipt'] }).pixel_digest, browserRender.pixel_digest);
      assert.equal((await mcpReplay(portable, saved)).pixel_digest, browserRender.pixel_digest);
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
      await reverse.locator('#edit-copy').click();
      await managed(reverse);
      const result = await ok(reverse, 'render', { document, revision: follow, targets: ['receipt'] });
      assert.equal(result.pixel_digest, cli(native, 'render', { document: portable, revision: follow, targets: ['receipt'] }).pixel_digest);
    } finally { await independent.close(); }

    await page.waitForFunction(() => navigator.serviceWorker?.controller);
    await context.setOffline(true);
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
    assert.deepEqual(errors, []);
    for (const [method, destination, body] of network) {
      assert.equal(method, 'GET');
      assert.equal(body, null);
      assert.ok(destination.startsWith(url) || destination.startsWith('blob:') || destination.startsWith('data:'));
    }
    console.log(`${name} ${browser.version()}: browser import, CPU V2 correction, compare, save, multi-tab CAS, quota rollback, CLI/MCP reopen, reverse edit and offline export passed`);
  } finally {
    await context.close();
  }
}

try {
  for (const name of browsers) {
    const [engine, executablePath, channel] = engines[name];
    const browser = await engine.launch({ executablePath, channel: executablePath ? undefined : channel });
    try { await run(browser, name); }
    finally { await browser.close(); }
  }
} finally {
  server.close();
  await rm(temp, { force: true, recursive: true });
}
