import assert from 'node:assert/strict';
import { copyFile, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import test from 'node:test';

const bindings = `
export const stats = { opens: 0, manifests: 0, frees: 0 };
const digests = new Set();
export default async () => ({ memory: { buffer: new ArrayBuffer(65536) } });
export class ViewerRenderer {
  constructor(source, bytes) {
    if (!JSON.parse(source).identity || bytes[0] !== 1) throw Error('Invalid input');
    stats.opens += 1;
  }
  setManifest(raw) {
    if (!raw.includes('1.0')) throw Error('Original numeric spelling is required');
    stats.manifests += 1;
  }
  addBlob(id, bytes) { if (bytes[0] === 2) digests.add(id); }
  setDisplayResidentBytes() {}
  residency() { return JSON.stringify({ raster_count: digests.size }); }
  render(request) {
    const { revision } = JSON.parse(request);
    if (revision === 'missing' && digests.size < 2) {
      const missing = ['a', 'b'].map(part => ({ digest: part.repeat(64), expected_bytes: 1 }));
      throw Error(JSON.stringify({ code: 'missing_dependency', message: 'Requires mask', details: { missing } }));
    }
    return {
      receipt: JSON.stringify({ frame: { revision, width: revision === 'bad-grid' ? 4097 : 2, height: 1 } }),
      takePixels: () => new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]),
      free() { stats.frees += 1; },
    };
  }
  exportImage(request) {
    const { revision } = JSON.parse(request);
    return {
      receipt: JSON.stringify({ frame: { revision, width: 6000, height: 4000 } }),
      takeBytes: () => new Uint8Array(revision === 'empty' ? [] : [137, 80, 78, 71]),
      free() { stats.frees += 1; },
    };
  }
}
export function decodePreview(bytes, width, height) {
  if (width !== 1 || height !== 1) throw Error('Unexpected preview grid');
  return new Uint8Array([bytes[0], 10, 20, 30]);
}
export function exportDimensions(raw, revision) {
  if (!raw.includes('1.0')) throw Error('Original numeric spelling is required');
  return JSON.stringify({ width: revision === 'bad-grid' ? 0 : 6000, height: 4000 });
}
`;

async function workerFixture(t, { wasm = true } = {}) {
  const temp = await mkdtemp(join(tmpdir(), 'quanta-viewer-worker-'));
  t.after(() => rm(temp, { recursive: true, force: true }));
  const original = globalThis.self;
  t.after(() => { globalThis.self = original; });
  await writeFile(join(temp, 'package.json'), '{"type":"module"}\n');
  const entry = join(temp, 'worker.js');
  await copyFile(new URL('../../viewer/worker.js', import.meta.url), entry);
  let stats;
  if (wasm) {
    await mkdir(join(temp, 'wasm'));
    const module = join(temp, 'wasm', 'quanta_wasm.js');
    await writeFile(module, bindings);
    ({ stats } = await import(pathToFileURL(module)));
  }
  let response;
  let nextId = 0;
  const self = { postMessage: (data, transfer) => { response = { data, transfer }; } };
  globalThis.self = self;
  await import(pathToFileURL(entry));
  return {
    stats,
    async send(type, payload) {
      const id = ++nextId;
      await self.onmessage({ data: { id, type, payload } });
      assert.equal(response?.data.id, id);
      return response;
    },
  };
}

test('render worker transports native receipts, dependency errors, and owned RGBA bytes', async (t) => {
  const worker = await workerFixture(t);
  await worker.send('open', { sourceJson: '{"identity":{}}', sourceBytes: new Uint8Array([1]).buffer });
  await worker.send('manifest', { manifestText: '{"a":1.0}' });
  const requestJson = '{"revision":"missing"}';
  const missing = await worker.send('render', { requestJson });
  const digests = ['a'.repeat(64), 'b'.repeat(64)];
  assert.deepEqual(missing.data.error,
    { code: 'missing_dependency', message: 'Requires mask', details: {
      missing: digests.map(digest => ({ digest, expected_bytes: 1 })),
    } });
  const assets = digests.map(digest => ({ digest, blobBytes: new Uint8Array([2]).buffer }));
  assert.equal((await worker.send('blobs', { assets: [assets[0], assets[0]] })).data.error.code, 'invalid_digest');
  await worker.send('blobs', { assets });
  const frame = await worker.send('render', { requestJson });
  const { pixels, receipt, timings } = frame.data.result;
  assert.ok(pixels instanceof Uint8ClampedArray);
  assert.deepEqual([...pixels], [1, 2, 3, 4, 5, 6, 7, 8]);
  assert.strictEqual(frame.transfer[0], pixels.buffer);
  assert.equal(receipt.frame.revision, 'missing');
  assert.equal(timings.wasmMemoryBytes, 65536);
  assert.equal(timings.residency.raster_count, 2);
  assert.ok(timings.renderMs >= 0 && timings.decodeMs >= 0);

  const invalid = await worker.send('render', { requestJson: '{"revision":"bad-grid"}' });
  assert.equal(invalid.data.error.code, 'invalid_frame');
  assert.deepEqual(worker.stats, { opens: 1, manifests: 1, frees: 2 });
});

test('native fallback decode validates the grid and transfers straight alpha samples', async (t) => {
  const worker = await workerFixture(t);
  const previewBytes = new Uint8Array([1]).buffer;
  const invalid = await worker.send('preview', { previewBytes, width: 4000, height: 4000 });
  assert.equal(invalid.data.error.code, 'invalid_preview');
  const preview = await worker.send('preview', { previewBytes, width: 1, height: 1 });
  assert.deepEqual([...preview.data.result.pixels], [1, 10, 20, 30]);
  assert.strictEqual(preview.transfer[0], preview.data.result.pixels.buffer);
  assert.equal(worker.stats.opens, 0);
});

test('the worker transfers encoded full-image bytes independently of preview grid limits', async (t) => {
  const worker = await workerFixture(t);
  await worker.send('open', { sourceJson: '{"identity":{}}', sourceBytes: new Uint8Array([1]).buffer });
  const exported = await worker.send('export', { requestJson: '{"revision":"selected"}' });
  assert.deepEqual(exported.data.result.receipt.frame, { revision: 'selected', width: 6000, height: 4000 });
  assert.deepEqual([...exported.data.result.bytes], [137, 80, 78, 71]);
  assert.strictEqual(exported.transfer[0], exported.data.result.bytes.buffer);
  const invalid = await worker.send('export', { requestJson: '{"revision":"empty"}' });
  assert.equal(invalid.data.error.code, 'invalid_export');
  assert.deepEqual(worker.stats, { opens: 1, manifests: 0, frees: 2 });
});

test('the worker reports native dimensions from the original manifest without opening the source', async (t) => {
  const worker = await workerFixture(t);
  const manifestText = '{"a":1.0}';
  const dimensions = await worker.send('exportDimensions', { manifestText, revision: 'selected' });
  assert.deepEqual(dimensions.data.result, { width: 6000, height: 4000 });
  assert.deepEqual(dimensions.transfer, []);
  const invalid = await worker.send('exportDimensions', { manifestText, revision: 'bad-grid' });
  assert.equal(invalid.data.error.code, 'invalid_export_dimensions');
  assert.deepEqual(worker.stats, { opens: 0, manifests: 0, frees: 0 });
});

test('worker reports a missing WASM asset and rejects an invalid indexed PNG', async (t) => {
  const worker = await workerFixture(t, { wasm: false });
  const sourceBytes = new Uint8Array([1]).buffer;
  const source = await worker.send('open', { sourceJson: '{}', sourceBytes });
  assert.equal(source.data.error.code, 'wasm_unavailable');
  const native = await worker.send('preview', { previewBytes: sourceBytes, width: 1, height: 1 });
  assert.equal(native.data.error.code, 'invalid_preview');
});
