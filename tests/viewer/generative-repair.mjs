import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { assertLocalRequests, browserResult, browsers, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest, objectPath } from './projects.mjs';

const [site, binary, fixtures, pack, mcp = join(dirname(binary), 'quanta-mcp')] = process.argv.slice(2).map((path) => resolve(path));
const native = JSON.parse(await readFile(join(fixtures, 'hybrid-native.json'), 'utf8'));
const { server, url, setServing } = await serveViewer(site);
const temp = await mkdtemp(join(tmpdir(), 'quanta-generative-repair-'));

async function repairInUi(page, document, parent, mask, target, alternative) {
  await page.locator('#show-generative-repair').click();
  await page.locator('#generative-repair-mask').selectOption(mask);
  const canvas = page.locator('#generative-repair-canvas');
  await canvas.waitFor();
  const submit = page.locator('#generative-repair-submit');
  await page.locator('#repair-width').fill('209');
  assert.equal(await submit.isDisabled(), true);
  await page.locator('#repair-width').fill(String(target.width));
  await page.locator('#repair-height').fill(String(target.height));
  const bounds = await canvas.boundingBox();
  await canvas.click({ position: { x: bounds.width / 2, y: bounds.height / 2 } });
  await page.locator('#repair-x').fill(String(target.x));
  await page.locator('#repair-y').fill(String(target.y));
  await submit.click();
  await page.locator('#generative-repair-dialog').waitFor({ state: 'hidden', timeout: 120_000 }).catch(async (error) => {
    throw new Error(`Repair UI failed. ${await page.locator('#generative-repair-status').textContent()}`, { cause: error });
  });
  await page.locator(`#comparison-photo-a canvas[data-revision="${parent}"]`).waitFor();
  const candidate = page.locator('#comparison-photo-b canvas');
  await candidate.waitFor();
  const revision = await candidate.getAttribute('data-revision');
  assert.notEqual(revision, alternative);
  const details = await browserResult(page, 'describe', { document, revision });
  assert.equal(details.head, parent, 'Creating a repair must leave the saved head unchanged');
  const receipt = Object.values(details.inferences).find(({ metadata }) => metadata.candidate === revision).metadata;
  const provenance = page.getByText(/^Repair provenance · repair_/u);
  if (!(await provenance.isVisible())) await page.locator('#toggle-inspector').click();
  await provenance.click();
  await page.getByText(receipt.provenance.graph_sha256, { exact: true }).waitFor();
  await page.locator('#baseline').selectOption(alternative);
  await page.locator(`#comparison-photo-a canvas[data-revision="${alternative}"]`).waitFor();
  await page.locator('#compare-parent').click();
  await page.locator(`#comparison-photo-a canvas[data-revision="${parent}"]`).waitFor();
  await page.locator('#save-project').click();
  await page.locator('#save-project:disabled').waitFor();
  assert.equal((await browserResult(page, 'describe', { document })).head, revision);
  return { revision, receipt };
}

try {
  for (const name of browsers) {
    const browser = await launchBrowser(name);
    try {
      const context = await browser.newContext();
      const requests = [];
      context.on('request', (request) => requests.push([request.method(), request.url(), request.postData()]));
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
          await pickFiles(page, '#welcome-import', fixture.request.document);
        } else {
          await waitManaged(page);
          await pickFiles(page, '#import-snapshot', fixture.request.document);
        }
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
        let { mask, target } = request;
        if (test === 'knit_scratch') {
          const { frame } = await browserResult(page, 'render', { document, revision: request.revision, region: target, targets: ['receipt'] });
          const { mask_ids } = await browserResult(page, 'segment', {
            document, model: 'cpu-point-v2', revision: request.revision, frame: frame.id,
            idempotency_key: 'repair-raster-mask', positive_points: [[5, 45]],
          });
          [mask] = mask_ids;
          target = { x: 0, y: 0, width: frame.width, height: frame.height };
        }
        const saved = await repairInUi(page, document, request.revision, mask, target, candidate.revision.id);
        if (test === 'jetty_scratch') assert.equal(saved.receipt.patch_sha256, candidate.receipt.patch_sha256);
        const result = await browserResult(page, 'render', { document, revision: saved.revision, targets: ['receipt'] });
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
        const render = { document: restored, revision: saved.revision, targets: ['receipt'] };
        const disabled = { ...process.env, QUANTA_DISABLE_INFERENCE: '1' };
        assert.equal(cli(binary, 'open', { document: restored }, disabled).head, saved.revision);
        assert.equal(digest(await readFile(join(restored, objectPath(saved.receipt.patch_sha256)))), saved.receipt.patch_sha256);
        assert.equal((await callMcp(mcp, 'render', render, disabled)).pixel_digest, result.pixel_digest);
        assert.equal(cli(binary, 'render', render, disabled).pixel_digest, result.pixel_digest);
        evidence.push({ fixture: test, model: candidate.receipt.provenance.model, firstMs, warmMs, freshMaxAbs,
          patch: candidate.receipt.patch_sha256, uiModel: saved.receipt.provenance.model,
          uiPatch: saved.receipt.patch_sha256, pixelDigest: result.pixel_digest });
        await page.close();
      }
      assertLocalRequests(requests, url, name);
      console.log(JSON.stringify({ browser: `${name} ${browser.version()}`, evidence, result: 'pass' }));
    } finally { setServing(true); await browser.close(); }
  }
} finally {
  server.close();
  await rm(temp, { recursive: true, force: true });
}
