import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { browserResult, browsers, callBrowser, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest, objectPath } from './projects.mjs';

const [site, binary, project, mcp = join(dirname(binary), 'quanta-mcp')] = process.argv.slice(2).map((path) => resolve(path));
const { head, revisions } = cli(binary, 'describe', { document: project });
const revision = revisions[head];
const [node] = revision.recipe.operations;
const patch = await readFile(join(project, objectPath(node.params.patch)));
assert.equal(digest(patch), node.params.patch);
const native = (id) => cli(binary, 'render', { document: project, revision: id, targets: ['receipt'] }).pixel_digest;
const baselineDigest = native(revision.parent);
const candidateDigest = native(head);
assert.notEqual(baselineDigest, candidateDigest);
process.env.QUANTA_DISABLE_INFERENCE = '1';
assert.equal((await callMcp(mcp, 'render', { document: project, revision: head, targets: ['receipt'] })).pixel_digest, candidateDigest);

const { server, url } = await serveViewer(site);
const directory = await mkdtemp(join(tmpdir(), 'quanta-repair-viewer-'));
try {
  for (const name of browsers) {
    const browser = await launchBrowser(name);
    try {
      const context = await browser.newContext();
      const page = await context.newPage();
      await page.goto(url);
      await pickFiles(page, '#welcome-import', project);
      await page.locator(`#photo canvas[data-revision="${head}"]`).waitFor();
      await page.locator('#edit-copy').click();
      await waitManaged(page);
      await page.waitForFunction(() => navigator.serviceWorker?.controller);
      await context.setOffline(true);
      const document = await page.evaluate(() => window.quanta.project());
      const replay = async (id) => (await browserResult(page, 'render', { document, revision: id, targets: ['receipt'] })).pixel_digest;
      assert.equal(await replay(head), candidateDigest);
      const alternate = await browserResult(page, 'apply', { document, base_revision: head, edits: [
        { action: 'set', node_id: node.id, params: { strength: 0 } },
      ] });
      assert.equal(await replay(alternate.revision.id), baselineDigest);
      const stale = await callBrowser(page, 'apply', { document, base_revision: head, edits: [
        { action: 'insert', node: { id: 'earlier', type: 'exposure', version: 1, params: { ev: 1 } } },
      ] });
      assert.equal(stale.error?.code, 'stale_repair_patch');
      const browserExport = await callBrowser(page, 'export', { document, revision: head, destination: 'repaired.png', format: 'png' });
      assert.equal(browserExport.type, 'result', JSON.stringify(browserExport.error));
      const nativeExport = join(directory, `${name}-native.png`);
      cli(binary, 'export', { document: project, revision: head, destination: nativeExport, format: 'png' });
      assert.equal(browserExport.files.image.digest, digest(await readFile(nativeExport)));
      const archive = page.waitForEvent('download');
      await page.locator('#download-project').click();
      const zip = join(directory, `${name}-repair.zip`);
      await (await archive).saveAs(zip);
      const unpacked = join(directory, name);
      execFileSync('unzip', ['-q', zip, '-d', unpacked]);
      const restored = join(unpacked, 'repair-fixture.quanta');
      assert.equal(digest(await readFile(join(restored, objectPath(node.params.patch)))), node.params.patch);
      assert.equal(cli(binary, 'render', { document: restored, revision: head, targets: ['receipt'] }).pixel_digest, candidateDigest);
      console.log(JSON.stringify({ browser: `${name} ${browser.version()}`, retainedPatch: node.params.patch, pixelDigest: candidateDigest, result: 'pass' }));
    } finally { await browser.close(); }
  }
} finally {
  server.close();
  await rm(directory, { recursive: true, force: true });
}
