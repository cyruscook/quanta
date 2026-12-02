import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { browserResult, browsers, callBrowser, callMcp, launchBrowser, pickFiles, serveViewer, waitManaged } from './local-browser.mjs';
import { cli, digest, objectPath } from './projects.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const [site, binary] = process.argv.slice(2).map(value => resolve(value));
const mcp = resolve(process.argv[4] ?? join(dirname(binary), 'quanta-mcp'));
const pack = resolve(process.env.QUANTA_TEST_DENOISE_PACK_DIR ?? join(root, 'packaging/model-packs/quanta-ffdnet-color'));
const source = join(root, 'tests/fixtures/orientation/portrait-6.jpg');
const { server, url, setServing } = await serveViewer(site);
const temp = await mkdtemp(join(tmpdir(), 'quanta-ffdnet-'));

try {
  for (const engine of browsers) {
    const browser = await launchBrowser(engine);
    try {
      const directory = join(temp, engine);
      await mkdir(directory);
      const context = await browser.newContext();
      try {
        const page = await context.newPage();
        await page.goto(url);
        await page.waitForFunction(() => navigator.serviceWorker?.controller);
        setServing(false);
        await pickFiles(page, '#welcome-model', [join(pack, 'manifest.json'), join(pack, 'ffdnet.onnx')]);
        await page.locator('#toast').filter({ hasText: 'Installed quanta-ffdnet-color' }).waitFor();
        await pickFiles(page, '#welcome-new', source);
        await waitManaged(page);

        const document = await page.evaluate(() => window.quanta.project());
        const baseline = await browserResult(page, 'describe', { document });
        await page.locator('#show-denoise').click();
        await page.locator('#denoise-strength').fill('0.45');
        await page.locator('#denoise-submit').click();
        await page.locator('#denoise-dialog').waitFor({ state: 'hidden', timeout: 90_000 });
        await page.locator('#comparison-photo-b canvas[data-revision]').waitFor();
        const revision = await page.locator('#comparison-photo-b canvas').getAttribute('data-revision');
        const proposed = await browserResult(page, 'describe', { document, revision });
        assert.equal(proposed.head, baseline.head);
        const [node] = proposed.revision.recipe.operations;
        assert.equal(node.type, 'learned_denoise');
        assert.equal(node.params.strength, 0.45);
        const receipt = Object.values(proposed.inferences).find(({ metadata }) => metadata.candidate === revision).metadata;
        assert.equal(receipt.graph_sha256, '5ca116bff02f57a029861e70b5bf766088e3af4b5fd69f91abe24606c74c542f');
        assert.deepEqual(receipt.patches, node.params.patches);

        const stale = await callBrowser(page, 'apply', {
          document, base_revision: revision, edits: [{ action: 'insert', node: {
            id: 'different-upstream', type: 'exposure', version: 1, params: { ev: 0.5 },
          } }],
        });
        assert.equal(stale.error.code, 'stale_denoise_result');

        const settings = { long_edge: 48, targets: ['receipt'] };
        const original = await browserResult(page, 'render', { document, revision: baseline.head, ...settings });
        const applied = await browserResult(page, 'render', { document, revision, ...settings });
        assert.notEqual(applied.pixel_digest, original.pixel_digest);
        const zero = await browserResult(page, 'apply', {
          document, base_revision: revision,
          edits: [{ action: 'set', node_id: node.id, params: { strength: 0 } }],
        });
        const inactive = await browserResult(page, 'render', { document, revision: zero.revision.id, ...settings });
        assert.equal(inactive.pixel_digest, original.pixel_digest);

        await page.locator('#save-project').click();
        await page.locator('#save-project:disabled').waitFor();
        const arriving = page.waitForEvent('download');
        await page.locator('#download-project').click();
        const zip = join(directory, 'saved.zip');
        await (await arriving).saveAs(zip);
        execFileSync('unzip', ['-q', zip, '-d', directory]);
        const portable = join(directory, 'portrait-6.quanta');
        for (const id of receipt.patches) assert.equal(digest(await readFile(join(portable, objectPath(id)))), id);

        if (process.env.QUANTA_MODEL_PACKS_DIR && process.env.QUANTA_ONNXRUNTIME_LIBRARY) {
          const request = { document: portable, revision: baseline.head, id: 'native-denoise', sigma: 12, strength: 0.45 };
          const native = cli(binary, 'learned-denoise', request);
          const mcpResult = await callMcp(mcp, 'learned_denoise', { ...request, id: 'mcp-denoise' });
          assert.deepEqual(native.inference.patches, mcpResult.inference.patches);
        }

        process.env.QUANTA_DISABLE_INFERENCE = '1';
        try {
          assert.equal(cli(binary, 'open', { document: portable }).head, revision);
          assert.equal(cli(binary, 'render', { document: portable, revision, ...settings }).pixel_digest, applied.pixel_digest);
          assert.equal((await callMcp(mcp, 'render', { document: portable, revision, ...settings })).pixel_digest, applied.pixel_digest);
        } finally { delete process.env.QUANTA_DISABLE_INFERENCE; }

        await page.evaluate(() => new Promise((resolve, reject) => {
          const request = indexedDB.deleteDatabase('quanta-models');
          request.onsuccess = resolve;
          request.onerror = () => reject(request.error);
        }));
        await page.reload({ waitUntil: 'domcontentloaded' });
        await waitManaged(page);
        assert.equal((await callBrowser(page, 'learned-denoise', {
          document, revision, id: 'missing-pack', sigma: 12,
        })).error.code, 'model_unavailable');
        const replayed = await browserResult(page, 'render', { document, revision, ...settings });
        assert.equal(replayed.pixel_digest, applied.pixel_digest);
        console.log(JSON.stringify({ engine, revision, graph: receipt.graph_sha256,
          patches: receipt.patches, replay_pixel_digest: replayed.pixel_digest }));
      } finally { setServing(true); await context.close(); }
    } finally { await browser.close(); }
  }
} finally {
  await new Promise(resolve => server.close(resolve));
  await rm(temp, { recursive: true, force: true });
}
