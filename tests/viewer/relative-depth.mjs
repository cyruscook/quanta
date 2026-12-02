import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { browserResult as ok, browsers, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest } from './projects.mjs';

const [site, native, mcp, stage, source, metadata, grid] = process.argv.slice(2).map(path => resolve(path));
assert(grid, 'Pass the viewer, CLI, MCP, depth staging example, source, depth descriptor, and grid.');
const env = { ...process.env, QUANTA_DISABLE_INFERENCE: '1' };
process.env.QUANTA_DISABLE_INFERENCE = '1';
const temporary = await mkdtemp(join(tmpdir(), 'quanta-depth-replay-'));
const reference = join(temporary, 'depth.quanta');
const entered = cli(native, 'open', { document: reference, source });
const { head } = entered;
const { frame } = cli(native, 'render', { document: reference, revision: head, targets: ['receipt'] });
const map = execFileSync(stage, [reference, frame.id, metadata, grid], { env, encoding: 'utf8' }).trim();
assert.match(map, /^[a-f0-9]{64}$/u);
const near = { type: 'relative_depth_range', digest: map, min: 0.70, max: 1.0, feather: 0.1 };
const far = { type: 'relative_depth_range', digest: map, min: 0.0, max: 0.3, feather: 0.05 };
const nearMask = cli(native, 'mask', { document: reference, frame: frame.id, geometry: near }).mask;
const first = cli(native, 'apply', {
  document: reference, base_revision: head,
  edits: [{ action: 'insert', node: { id: 'lift', type: 'exposure', version: 1, params: { ev: 0.75 }, mask: nearMask.id } }],
}).revision.id;
cli(native, 'save', { document: reference, expected_head: head, revision: first });
const originalDigest = cli(native, 'render', { document: reference, revision: first, targets: ['receipt'] }).pixel_digest;
const { server, url, setServing } = await serveViewer(site);

try {
  for (const engine of browsers) {
    const browser = await launchBrowser(engine);
    try {
      const context = await browser.newContext();
      const page = await context.newPage();
      await page.goto(url);
      await pickFiles(page, '#welcome-import', reference);
      await page.locator(`#photo canvas[data-revision="${first}"]`).waitFor();
      await page.locator('#edit-copy').click();
      await waitManaged(page);
      const document = await page.evaluate(() => window.quanta.project());
      assert.equal((await ok(page, 'render', { document, revision: first, targets: ['receipt'] })).pixel_digest, originalDigest);
      await page.waitForFunction(() => navigator.serviceWorker?.controller);
      if (engine === 'webkit') setServing(false);
      else await context.setOffline(true);
      await page.reload({ waitUntil: 'domcontentloaded' });
      await waitManaged(page);
      const chosen = (await ok(page, 'mask', { document, frame: frame.id, geometry: far })).mask;
      assert.equal(chosen.kind.digest, map);
      assert.notEqual(chosen.id, nearMask.id);
      const edited = (await ok(page, 'apply', {
        document, base_revision: first,
        edits: [{ action: 'set_mask', node_id: 'lift', mask: chosen.id }],
      })).revision.id;
      await ok(page, 'save', { document, expected_head: first, revision: edited });
      const accepted = await ok(page, 'render', { document, revision: edited, targets: ['receipt'] });
      assert.notEqual(accepted.pixel_digest, originalDigest);
      const arrival = page.waitForEvent('download');
      await page.locator('#download-project').click();
      const archive = join(temporary, `${engine}.zip`);
      await (await arrival).saveAs(archive);
      const directory = join(temporary, engine);
      execFileSync('unzip', ['-q', archive, '-d', directory]);
      const restored = join(directory, 'depth.quanta');
      const result = cli(native, 'verify', { document: restored });
      assert.equal(result.source_verified, true);
      const stored = join(restored, 'objects', 'sha256', map.slice(0, 2), map.slice(2, 4), map);
      assert.equal(digest(await readFile(stored)), map);
      const nativeRender = cli(native, 'render', { document: restored, revision: edited, targets: ['receipt'] });
      assert.equal(nativeRender.pixel_digest, accepted.pixel_digest);
      const mcpRender = await callMcp(mcp, 'render', { document: restored, revision: edited, targets: ['receipt'] }, env);
      assert.equal(mcpRender.pixel_digest, accepted.pixel_digest);
      console.log(JSON.stringify({ engine, version: browser.version(), map, originalDigest, edited: accepted.pixel_digest }));
      await context.close();
    } finally {
      if (engine === 'webkit') setServing(true);
      await browser.close();
    }
  }
} finally {
  server.close();
  await rm(temporary, { recursive: true, force: true });
}
