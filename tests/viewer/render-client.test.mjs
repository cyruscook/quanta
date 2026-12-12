import assert from 'node:assert/strict';
import { once } from 'node:events';
import test from 'node:test';

import { createAuthoring } from '../../viewer/author.js';
import { drawFrame, RenderClient } from '../../viewer/render-client.js';

const [A, B, C, D, BLOB, MASK] = ['a', 'b', 'c', 'd', 'e', 'f'].map((letter) => letter.repeat(64));
const RGBA = [25, 50, 75, 255];
const NATIVE_FRAME = { id: A, revision: A, width: 1, height: 1 };
const RENDERER = '2.0.0';

function fakeWorker(t, { failRender, needBlob = false, batch = false } = {}) {
  const original = globalThis.Worker;
  const calls = [];
  let count = 0;
  globalThis.Worker = class extends EventTarget {
    #terminated = false;
    #hasBlob = false;

    constructor() {
      super();
      count += 1;
    }

    postMessage({ id, type, payload }, transfer) {
      const input = structuredClone(payload, { transfer });
      queueMicrotask(() => {
        if (this.#terminated) return;
        const response = { id };
        if (type === 'render') {
          const { revision, settings } = JSON.parse(input.requestJson);
          calls.push(revision);
          if (failRender) {
            response.error = failRender;
          } else if (needBlob && revision === B && !this.#hasBlob) {
            const details = batch
              ? { missing: [BLOB, MASK].map(digest => ({ digest, expected_bytes: 1 })) }
              : { digest: BLOB };
            response.error = { code: 'missing_dependency', message: 'Requires mask', details };
          } else {
            response.result = {
              width: 1, height: 1, pixels: new Uint8ClampedArray(RGBA),
              receipt: {
                frame: { revision },
                settings: { renderer_version: RENDERER, profile: 'srgb', overlay: settings.overlay ?? null,
                  coverage: settings.coverage ?? null },
              },
            };
          }
        } else if (type === 'exportDimensions') {
          calls.push({ type, ...input });
          response.result = { width: 8192, height: 600 };
        } else if (type === 'export') {
          const request = JSON.parse(input.requestJson);
          calls.push(request);
          if (needBlob && request.revision === B && !this.#hasBlob) {
            response.error = { code: 'missing_dependency', message: 'Requires mask', details: { digest: BLOB } };
          } else {
            response.result = {
              bytes: new Uint8Array([1, 2, 3]), wasmMemoryBytes: 600 * 1024 * 1024,
              receipt: {
                frame: { revision: request.revision, width: 8192, height: 600 },
                settings: { renderer_version: RENDERER, profile: request.profile, overlay: null, coverage: null,
                  full_width: 8192, full_height: 600, region: { x: 0, y: 0 } },
              },
            };
          }
        } else {
          calls.push(type);
          if (type === 'blob' || type === 'blobs') this.#hasBlob = true;
          if (type === 'preview') response.result = { pixels: new Uint8ClampedArray(RGBA) };
        }
        this.dispatchEvent(new MessageEvent('message', { data: response }));
      });
    }

    terminate() { this.#terminated = true; }
  };
  t.after(() => { globalThis.Worker = original; });
  return { calls, count: () => count };
}

function projectFixture({ state = 'ready', readSource, readBlob, readPreview } = {}) {
  const revision = { recipe: { renderer_version: RENDERER } };
  return {
    key: 'test-project', source: { state }, manifestText: '{}',
    manifest: {
      source: { identity: { digest: BLOB } },
      revisions: { [A]: revision, [B]: revision, [C]: revision, [D]: revision },
      frames: { [A]: NATIVE_FRAME },
    },
    reader: {
      readSource: readSource ?? (async () => new ArrayBuffer(2)),
      readBlob: readBlob ?? (async () => new ArrayBuffer(1)),
      readPreview: readPreview ?? (async () => ({
        bytes: new ArrayBuffer(2),
        receipt: { width: 1, height: 1, renderer_version: RENDERER, revision: A, frame: A, profile: 'srgb-v1' },
      })),
    },
  };
}

test('display jobs overtake queued thumbnails and render dependencies on demand', async (t) => {
  const worker = fakeWorker(t, { needBlob: true });
  const client = new RenderClient();
  t.after(() => client.dispose());
  let blobReads = 0;
  const project = projectFixture({ readBlob: async (id) => {
    assert.equal(id, BLOB);
    blobReads += 1;
    return new ArrayBuffer(1);
  } });
  client.setProject(project);

  const aborted = new AbortController();
  const first = client.render(A, {}, { priority: 'thumbnail' });
  const second = client.render(B, {}, { priority: 'thumbnail' });
  const skipped = assert.rejects(client.render(C, {}, { signal: aborted.signal }), { name: 'AbortError' });
  const display = client.render(D);
  const duplicate = client.render(D);
  aborted.abort();

  const [firstFrame, blobFrame, displayFrame, duplicateFrame] = await Promise.all([first, second, display, duplicate]);
  await skipped;
  assert.strictEqual(displayFrame, duplicateFrame);
  assert.equal(firstFrame.source, 'wasm');
  assert.equal(blobFrame.receipt.frame.revision, B);
  assert.equal(blobReads, 1);
  assert.deepEqual(worker.calls, ['open', 'manifest', A, D, B, 'blob', B]);

  client.setProject({
    ...project, manifestText: '{"head":"updated"}',
    manifest: { ...project.manifest, revisions: { ...project.manifest.revisions, [MASK]: project.manifest.revisions[A] } },
  });
  assert.strictEqual(await client.render(A), firstFrame);
  await client.render(MASK);
  assert.deepEqual(worker.calls.slice(-2), ['manifest', MASK]);
  assert.equal(worker.count(), 1);
});

test('multiple missing raster dependencies transfer together and resume rendering once', async (t) => {
  const worker = fakeWorker(t, { needBlob: true, batch: true });
  const client = new RenderClient();
  t.after(() => client.dispose());
  const buffers = new Map([[BLOB, new ArrayBuffer(1)], [MASK, new ArrayBuffer(1)]]);
  client.setProject(projectFixture({ readBlob: async id => buffers.get(id) }));
  const preview = await client.render(B);
  assert.equal(preview.source, 'wasm');
  assert.deepEqual(worker.calls, ['open', 'manifest', B, 'blobs', B]);
  assert.deepEqual([...buffers.values()].map(bytes => bytes.byteLength), [0, 0]);
});

test('editing a revision label keeps compatible WASM frames', async (t) => {
  const worker = fakeWorker(t);
  const client = new RenderClient();
  t.after(() => client.dispose());
  const project = projectFixture();
  client.setProject(project);
  const first = await client.render(A);

  const manifest = {
    ...project.manifest,
    revisions: {
      ...project.manifest.revisions,
      [A]: { ...project.manifest.revisions[A], label: 'Warm highlights' },
    },
  };
  client.setProject({ ...project, manifest, manifestText: JSON.stringify(manifest) });
  assert.strictEqual(await client.render(A), first);
  assert.equal(worker.count(), 1);
});

test('a late source read from a closed project cannot replace the new worker source', async (t) => {
  const worker = fakeWorker(t);
  const client = new RenderClient();
  t.after(() => client.dispose());
  const original = Promise.withResolvers();
  client.setProject(projectFixture({ readSource: () => original.promise }));
  const first = assert.rejects(client.render(A), { name: 'AbortError' });
  const queued = assert.rejects(client.render(B), { name: 'AbortError' });
  client.setProject({ ...projectFixture(), key: 'another-project' });
  const current = client.render(C);
  original.resolve(new ArrayBuffer(3));
  await Promise.all([first, queued, current]);
  assert.deepEqual(worker.calls, ['open', 'manifest', C]);
});

test('a verified native preview retains its own geometry and cannot substitute for a mask', async (t) => {
  const worker = fakeWorker(t);
  const client = new RenderClient();
  t.after(() => client.dispose());
  client.setProject(projectFixture({ state: 'missing' }));

  const frame = await client.render(A, { long_edge: 32 });
  assert.equal(frame.source, 'native');
  assert.equal(frame.reduced, true);
  assert.equal(frame.fallbackReason.code, 'source_missing');
  assert.strictEqual(frame.receipt.frame, NATIVE_FRAME);
  assert.deepEqual([...frame.pixels], RGBA);
  await assert.rejects(client.render(A, { coverage: MASK }), { code: 'source_missing' });
  assert.deepEqual(worker.calls, ['preview']);
});

test('an unusable native preview leaves the original capability error visible', async (t) => {
  fakeWorker(t, { failRender: { code: 'renderer_unavailable', message: 'Renderer 1.2.3 is required' } });
  const client = new RenderClient();
  t.after(() => client.dispose());
  const unreadable = Object.assign(new Error('Digest mismatch'), { code: 'preview_digest_mismatch' });
  client.setProject(projectFixture({ readPreview: async () => { throw unreadable; } }));
  await assert.rejects(client.render(A), {
    code: 'renderer_unavailable', message: 'Renderer 1.2.3 is required',
    details: { preview_code: 'preview_digest_mismatch', preview_message: 'Digest mismatch' },
  });
});

test('a linked review uses a fitting verified preview before opening the source', async (t) => {
  const worker = fakeWorker(t);
  const client = new RenderClient();
  t.after(() => client.dispose());
  const project = projectFixture();
  const readPreview = project.reader.readPreview;
  const requested = [];
  project.reader.readPreview = async (revision, options) => {
    requested.push(options.minimumLongEdge);
    return readPreview(revision);
  };
  client.setProject(project);

  const reviewing = { preferNativePreview: true };
  const native = await client.render(A, { long_edge: 1 }, reviewing);
  assert.equal(native.source, 'native');
  assert.equal(native.fallbackReason, undefined);
  assert.deepEqual(worker.calls, ['preview']);

  const larger = await client.render(A, { long_edge: 32 }, reviewing);
  const browsing = await client.render(A, { long_edge: 1 });
  const actual = await client.exportImage(A, { profile: 'srgb', encoding: { format: 'png' } });
  assert.equal(larger.source, 'wasm');
  assert.equal(browsing.source, 'wasm');
  assert.equal(actual.receipt.frame.width, 8192);
  assert.deepEqual(requested, [1, 32]);
  assert.deepEqual(worker.calls.slice(1, 5), ['open', 'manifest', A, A]);
});

test('export uses the requested output options and dependencies without the display cache', async (t) => {
  const worker = fakeWorker(t, { needBlob: true });
  const client = new RenderClient();
  t.after(() => client.dispose());
  const project = projectFixture();
  client.setProject(project);
  const preview = await client.render(B, { width: 1000 });
  const options = { profile: 'linear_srgb', encoding: { format: 'tiff', bit_depth: 16 } };
  const output = await client.exportImage(B, options);
  assert.equal(output.receipt.frame.width, 8192);
  assert.deepEqual([...output.bytes], [1, 2, 3]);
  assert.deepEqual(worker.calls.at(-1), { revision: B, ...options });
  assert.strictEqual(await client.render(B, { width: 1000 }), preview);

  // Reclaim large WASM memory and retry the dependency flow on the next worker.
  await client.exportImage(B, options);
  assert.equal(worker.count(), 2);
  assert.deepEqual(worker.calls.slice(-5), ['open', 'manifest', { revision: B, ...options }, 'blob', { revision: B, ...options }]);

  client.setProject(projectFixture({ state: 'missing' }));
  await assert.rejects(client.exportImage(A, options), { code: 'source_missing' });
  assert.equal(worker.calls.includes('preview'), false);
});

test('export dimensions are requested for the retained revision without reading its source or dependencies', async (t) => {
  const worker = fakeWorker(t);
  const client = new RenderClient();
  t.after(() => client.dispose());
  const project = projectFixture({ state: 'missing' });
  client.setProject(project);

  const controller = new AbortController();
  controller.abort();
  await assert.rejects(client.exportDimensions(A, { signal: controller.signal }), { name: 'AbortError' });
  await assert.rejects(client.exportDimensions(MASK), { code: 'revision_not_found' });
  assert.deepEqual(await client.exportDimensions(B), { width: 8192, height: 600 });
  assert.deepEqual(worker.calls, [{ type: 'exportDimensions', manifestText: project.manifestText, revision: B }]);
});

test('cancelling an export awaiting a dependency releases the preview queue immediately', async (t) => {
  const worker = fakeWorker(t, { needBlob: true });
  const client = new RenderClient();
  t.after(() => client.dispose());
  const started = Promise.withResolvers();
  const dependency = Promise.withResolvers();
  client.setProject(projectFixture({ readBlob: () => {
    started.resolve();
    return dependency.promise;
  } }));

  const controller = new AbortController();
  const options = { profile: 'srgb', encoding: { format: 'png', bit_depth: 8 } };
  const cancelled = assert.rejects(client.exportImage(B, options, { signal: controller.signal }), { name: 'AbortError' });
  await started.promise;
  const display = client.render(C);
  controller.abort();
  await cancelled;
  assert.equal((await display).receipt.frame.revision, C);
  dependency.resolve(new ArrayBuffer(1));
  await client.render(D);
  assert.deepEqual(worker.calls, ['open', 'manifest', { revision: B, ...options }, C, D]);
  assert.equal(worker.count(), 1);
});

test('canvas presentation requests and verifies sRGB pixels', (t) => {
  const original = globalThis.ImageData;
  const pixels = new Uint8ClampedArray(RGBA);
  const frame = { pixels, width: 1, height: 1 };
  globalThis.ImageData = class {
    constructor(data, width, height, { colorSpace }) {
      assert.strictEqual(data, pixels);
      assert.deepEqual([width, height, colorSpace], [1, 1, 'srgb']);
      this.colorSpace = colorSpace;
    }
  };
  t.after(() => { globalThis.ImageData = original; });
  let drawn = false;
  const canvas = {
    getContext(type, options) {
      assert.deepEqual([type, options], ['2d', { alpha: true, colorSpace: 'srgb' }]);
      return { getContextAttributes: () => ({ colorSpace: 'srgb' }), putImageData: () => { drawn = true; } };
    },
  };
  drawFrame(canvas, frame);
  assert.equal(drawn, true);
  assert.throws(() => drawFrame({ getContext: () => ({ getContextAttributes: () => ({ colorSpace: 'display-p3' }) }) }, frame),
    { code: 'color_space_unavailable' });
});

test('switching projects while loading a grade LUT never sends the old command to the new worker', async (t) => {
  const worker = fakeWorker(t);
  const client = new RenderClient();
  t.after(() => client.dispose());
  const lut = Promise.withResolvers();
  const project = projectFixture({ readBlob: () => lut.promise });
  project.publication = { gradeLuts: [BLOB] };
  client.setProject(project);
  const command = assert.rejects(client.browserCommand('render', { revision: A }, { project }), { name: 'AbortError' });
  client.setProject({ ...projectFixture(), key: 'another-project' });
  lut.resolve(new ArrayBuffer(1));
  await command;
  await client.render(B);
  assert.deepEqual(worker.calls, ['open', 'manifest', B]);
});

test('a command port can cancel a pending grade LUT read and keep editing', { timeout: 3000 }, async (t) => {
  const worker = fakeWorker(t);
  const renderer = new RenderClient();
  const started = Promise.withResolvers();
  const lut = Promise.withResolvers();
  const project = projectFixture({ readBlob: () => { started.resolve(); return lut.promise; } });
  project.manifest.project_id = C;
  project.mode = 'managed';
  project.publication = { gradeLuts: [BLOB] };
  renderer.setProject(project);
  const storage = { project, refresh: async () => project };
  const port = createAuthoring({ storage, renderer, enabled: () => true }).connect();
  t.after(() => { port.close(); renderer.dispose(); });
  port.postMessage({ id: 1, version: 3, command: 'render', request: { document: C, revision: A } });
  const [progress] = await once(port, 'message');
  assert.equal(progress.type, 'progress');
  await started.promise;
  port.postMessage({ id: 1, type: 'cancel' });
  const [reply] = await once(port, 'message');
  assert.equal(reply.type, 'error');
  assert.equal(reply.error.code, 'cancelled');
  await renderer.render(B);
  lut.resolve(new ArrayBuffer(1));
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(worker.calls, ['open', 'manifest', B]);
});
