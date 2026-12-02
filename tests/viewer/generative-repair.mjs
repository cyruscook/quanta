import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { browserResult, browsers, callBrowser, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest, objectPath } from './projects.mjs';

const [site, binary, fixtures, pack, mcp = join(dirname(binary), 'quanta-mcp')] = process.argv.slice(2).map((path) => resolve(path));
const native = JSON.parse(await readFile(join(fixtures, 'hybrid-native.json'), 'utf8'));
const { server, url, setServing } = await serveViewer(site);
const temp = await mkdtemp(join(tmpdir(), 'quanta-generative-repair-'));

try {
  for (const name of browsers) {
    const browser = await launchBrowser(name);
    try {
      const context = await browser.newContext();
      const evidence = [];
      for (const test of ['jetty_scratch', 'knit_scratch']) {
        const fixture = native[test];
        const page = await context.newPage();
        setServing(true);
        await page.goto(url);
        await page.waitForFunction(() => navigator.serviceWorker?.controller);
        if (test === 'jetty_scratch') {
          await pickFiles(page, '#welcome-model', [join(pack, 'manifest.json'), join(pack, 'repair.onnx')]);
          await page.locator('#toast').filter({ hasText: 'Installed quanta-migan-places2' }).waitFor();
        }
        await pickFiles(page, '#welcome-import', fixture.request.document);
        await page.locator(`#photo canvas[data-revision="${fixture.request.revision}"]`).waitFor();
        await page.locator('#edit-copy').click();
        await waitManaged(page);
        setServing(false);
        const document = await page.evaluate(() => window.quanta.project());
        const request = { ...fixture.request, document, id: 'browser_repair', idempotency_key: 'browser-repair-fixture' };
        const start = performance.now();
        const candidate = await browserResult(page, 'generative-repair', request);
        const firstMs = performance.now() - start;
        assert.equal(candidate.receipt.provenance.model, fixture.receipt.provenance.model);
        assert.equal(candidate.receipt.provenance.model_input_sha256, fixture.receipt.provenance.model_input_sha256);
        const warmStart = performance.now();
        const warm = await browserResult(page, 'generative-repair', { ...request, id: 'browser_repair_warm', idempotency_key: 'browser-repair-warm' });
        const warmMs = performance.now() - warmStart;
        assert.equal(warm.receipt.patch_sha256, candidate.receipt.patch_sha256);
        const retry = await browserResult(page, 'generative-repair', request);
        assert.deepEqual(retry, candidate);
        const nativeReply = await callMcp(mcp, 'generative_repair', { ...fixture.request, id: 'mcp_repair', idempotency_key: 'mcp-repair-fixture' });
        assert.equal(nativeReply.receipt.patch_sha256, fixture.receipt.patch_sha256);
        const { revision } = candidate;
        await browserResult(page, 'save', { document, revision: revision.id, expected_head: fixture.request.revision });
        const result = await browserResult(page, 'render', { document, revision: revision.id, targets: ['receipt'] });
        const arriving = page.waitForEvent('download');
        await page.locator('#download-project').click();
        const zip = join(temp, `${name}-${test}.zip`);
        await (await arriving).saveAs(zip);
        const directory = join(temp, `${name}-${test}`);
        execFileSync('unzip', ['-q', zip, '-d', directory]);
        const restored = join(directory, basename(fixture.request.document));
        const patch = await readFile(join(restored, objectPath(candidate.receipt.patch_sha256)));
        assert.equal(digest(patch), candidate.receipt.patch_sha256);
        const nativeBytes = await readFile(join(fixture.request.document, objectPath(fixture.receipt.patch_sha256)));
        assert.deepEqual(patch.subarray(0, 80), nativeBytes.subarray(0, 80));
        let freshMaxAbs = 0;
        for (let offset = 80; offset < patch.length; offset += 4) {
          freshMaxAbs = Math.max(freshMaxAbs, Math.abs(patch.readFloatLE(offset) - nativeBytes.readFloatLE(offset)));
        }
        assert.ok(freshMaxAbs <= 0.001);
        const render = { document: restored, revision: revision.id, targets: ['receipt'] };
        const disabled = { ...process.env, QUANTA_DISABLE_INFERENCE: '1' };
        assert.equal((await callMcp(mcp, 'render', render, disabled)).pixel_digest, result.pixel_digest);
        assert.equal(cli(binary, 'render', render).pixel_digest, result.pixel_digest);
        evidence.push({ fixture: test, model: candidate.receipt.provenance.model, firstMs, warmMs, freshMaxAbs,
          patch: candidate.receipt.patch_sha256, pixelDigest: result.pixel_digest });
        await page.close();
      }
      console.log(JSON.stringify({ browser: `${name} ${browser.version()}`, evidence, result: 'pass' }));
    } finally { setServing(true); await browser.close(); }
  }
} finally {
  server.close();
  await rm(temp, { recursive: true, force: true });
}
