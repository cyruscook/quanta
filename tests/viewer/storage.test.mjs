import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import { ProjectStorage } from '../../viewer/storage.js';
import { readReviewLink } from '../../viewer/review-link.js';

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');
const ROOT = '1'.repeat(64);
const CANDIDATE = '2'.repeat(64);
const PHOTO = 'original photo bytes';
const SOURCE_PATH = `blobs/${sha256(PHOTO)}`;

function nativeManifest({ withCandidate = false, saved = ROOT } = {}) {
  const identity = { digest: sha256(PHOTO), plane: 0, interpretation: {} };
  const recipe = { source: identity, renderer_version: '2.0.0', baseline: {}, operations: [] };
  const revision = (id, parent) => ({ id, parent, recipe, recipe_digest: '3'.repeat(64) });
  const revisions = { [ROOT]: revision(ROOT, null) };
  if (withCandidate) revisions[CANDIDATE] = revision(CANDIDATE, ROOT);
  return {
    version: 2,
    project_id: 'a'.repeat(64),
    source: { identity },
    head: saved,
    revisions,
  };
}

function file(path, content) {
  const source = new File([content], path.split('/').at(-1), { lastModified: 1 });
  if (path.includes('/')) Object.defineProperty(source, 'webkitRelativePath', { value: path });
  return source;
}

function imported(manifest, extras = {}, root = 'portrait.quanta') {
  return Object.entries({ 'manifest.json': JSON.stringify(manifest), ...extras })
    .map(([name, contents]) => file(`${root}/${name}`, contents));
}

function liveFolder(init, name = 'portrait.quanta') {
  const files = new Map(Object.entries(init));
  const reads = [];
  const missing = () => { throw new DOMException('Missing file', 'NotFoundError'); };
  const handle = {
    name,
    permission: 'granted',
    async queryPermission(options) {
      assert.deepEqual(options, { mode: 'read' });
      return this.permission;
    },
    async requestPermission(options) {
      assert.deepEqual(options, { mode: 'read' });
      return this.permission = 'granted';
    },
    async getFileHandle(path) {
      reads.push(path);
      if (!files.has(path)) missing();
      return {
        async getFile() {
          const value = files.get(path);
          return file(path, typeof value === 'function' ? value() : value);
        },
      };
    },
    async getDirectoryHandle(name) {
      if (name !== 'blobs') missing();
      return { getFileHandle: (id) => handle.getFileHandle(`blobs/${id}`) };
    },
  };
  return { handle, files, reads };
}

test('review links require exact identities and decode the folder name as a hint', () => {
  const projectId = 'a'.repeat(64);
  const fragment = `#review?project=${projectId}&name=Portrait%20%26%20%23.quanta`;
  assert.deepEqual(readReviewLink(fragment), { projectId, name: 'Portrait & #.quanta', revision: null });
  assert.deepEqual(readReviewLink(`${fragment}&revision=${ROOT}`), {
    projectId, name: 'Portrait & #.quanta', revision: ROOT,
  });
  assert.equal(readReviewLink('#help'), null);
  for (const hash of ['#review', `${fragment}&project=${CANDIDATE}`, `${fragment}&revision=1234567`]) {
    assert.throws(() => readReviewLink(hash), /invalid/);
  }
});

test('linked folders verify manifest identity before any source access and allow snapshot recovery', async () => {
  const projectId = 'a'.repeat(64);
  const manifest = { ...nativeManifest(), project_id: projectId };
  const wrong = { ...manifest, project_id: 'b'.repeat(64) };
  const { handle, reads } = liveFolder({ 'manifest.json': JSON.stringify(wrong), [SOURCE_PATH]: PHOTO });
  const store = new ProjectStorage({ pickDirectory: async () => handle });
  store.setReviewTarget({ projectId, name: handle.name });
  await assert.rejects(store.openFolder(), { code: 'project_mismatch' });
  assert.deepEqual(reads, ['manifest.json']);
  assert.equal(store.project, null);
  await assert.rejects(store.importSnapshot(imported(wrong)), { code: 'project_mismatch' });
  const snapshot = await store.importSnapshot(imported(manifest, { [SOURCE_PATH]: PHOTO }, 'renamed.quanta'));
  assert.equal(snapshot.source.state, 'ready');
  assert.equal(snapshot.manifest.project_id, projectId);
});

test('a folder picker from a previous review target cannot replace the current project', async () => {
  const projectId = 'a'.repeat(64);
  const manifest = { ...nativeManifest(), project_id: projectId };
  const { handle, reads } = liveFolder({ 'manifest.json': JSON.stringify(manifest) });
  const picker = Promise.withResolvers();
  const store = new ProjectStorage({ pickDirectory: () => picker.promise });
  store.setReviewTarget({ projectId: 'b'.repeat(64), name: handle.name });
  const pending = store.openFolder();
  store.setReviewTarget({ projectId, name: handle.name });
  const current = await store.importSnapshot(imported(manifest));
  picker.resolve(handle);
  assert.equal(await pending, current);
  assert.deepEqual(reads, []);
  assert.equal(store.status.state, 'ready');
});

test('linked recent folders can reconnect after a permission prompt', async () => {
  const projectId = 'a'.repeat(64);
  const manifest = { ...nativeManifest(), project_id: projectId };
  const { handle, reads } = liveFolder({ 'manifest.json': JSON.stringify(manifest) });
  handle.permission = 'prompt';
  const indexedDB = {
    open() {
      const transaction = () => {
        const tx = {
          objectStore: () => ({
            get(key) {
              assert.equal(key, `project-${projectId}`);
              queueMicrotask(() => tx.oncomplete());
              return { result: handle };
            },
            put() {
              queueMicrotask(() => tx.oncomplete());
              return {};
            },
          }),
        };
        return tx;
      };
      const request = { result: { transaction, close() {} } };
      queueMicrotask(() => request.onsuccess());
      return request;
    },
  };
  const store = new ProjectStorage({ indexedDB, pickDirectory: () => assert.fail('should reuse the remembered handle') });
  store.setReviewTarget({ projectId, name: handle.name });
  await assert.rejects(store.restoreFolder(), { code: 'permission_denied' });
  assert.deepEqual(reads, []);
  assert.equal(store.status.state, 'permission');
  const connected = await store.reconnect();
  assert.equal(connected.manifest.project_id, projectId);
  assert.equal(store.status.state, 'ready');
});

test('snapshot reimport verifies embedded bytes, retains project identity, and reports new candidates', async () => {
  const store = new ProjectStorage();
  const first = await store.importSnapshot(imported(nativeManifest()));
  assert.equal(first.mode, 'snapshot');
  assert.equal(first.source.state, 'missing');
  await assert.rejects(first.reader.readSource(), { code: 'source_unavailable' });
  const corrupt = await store.importSnapshot(imported(nativeManifest(), { [SOURCE_PATH]: 'other photo' }));
  assert.equal(corrupt.source.state, 'mismatch');
  await assert.rejects(corrupt.reader.readSource(), { code: 'source_digest_mismatch' });
  const latest = nativeManifest({ withCandidate: true, saved: CANDIDATE });
  const reimported = await store.importSnapshot(imported(latest, { [SOURCE_PATH]: PHOTO }));
  assert.equal(reimported.key, first.key);
  assert.equal(reimported.source.state, 'ready');
  assert.deepEqual(reimported.addedRevisionIds, [CANDIDATE]);
  assert.equal(reimported.previousHead, ROOT);
  assert.equal(reimported.manifest.head, CANDIDATE);
  assert.equal(reimported.manifestText, JSON.stringify(latest));
  assert.equal(Buffer.from(await reimported.reader.readSource()).toString(), PHOTO);
  const other = await store.importSnapshot(imported(latest, {}, 'copy.quanta'));
  assert.notEqual(other.key, first.key);
  assert.equal(other.source.state, 'missing');
});

test('portable folders contain the embedded source and content-addressed dependencies', async () => {
  const store = new ProjectStorage();
  const dependency = 'retained mask bytes';
  const digest = sha256(dependency);
  const snapshot = await store.importSnapshot(imported(nativeManifest(), {
    [SOURCE_PATH]: PHOTO,
    [`blobs/${digest}`]: dependency,
    [`blobs/${'4'.repeat(64)}`]: 'corrupt',
  }));
  assert.equal(snapshot.source.state, 'ready');
  assert.equal(Buffer.from(await snapshot.reader.readSource()).toString(), PHOTO);
  assert.equal(Buffer.from(await snapshot.reader.readBlob(digest)).toString(), dependency);
  await assert.rejects(snapshot.reader.readBlob('4'.repeat(64)), { code: 'blob_digest_mismatch' });
  await assert.rejects(snapshot.reader.readBlob('5'.repeat(64)), { code: 'blob_missing' });
  await assert.rejects(snapshot.reader.readBlob('../manifest.json'), { code: 'invalid_digest' });
});

test('oversized originals preserve history without reading source bytes', async () => {
  const store = new ProjectStorage();
  const oversized = {
    name: sha256(PHOTO),
    size: 128 * 1024 * 1024 + 1,
    webkitRelativePath: `portrait.quanta/${SOURCE_PATH}`,
    arrayBuffer() { assert.fail('oversized original should not be read'); },
  };
  const project = await store.importSnapshot([...imported(nativeManifest()), oversized]);
  assert.equal(project.manifest.head, ROOT);
  assert.equal(project.source.error.code, 'source_size_limit');
  await assert.rejects(project.reader.readSource(), { code: 'source_size_limit' });
});

test('live refresh rereads replaced manifests and retains history after interruption or revoked permission', async () => {
  const initial = JSON.stringify(nativeManifest());
  const changed = JSON.stringify(nativeManifest({ withCandidate: true, saved: CANDIDATE }));
  const { handle, files, reads } = liveFolder({ 'manifest.json': initial });
  const store = new ProjectStorage({ pickDirectory: async (options) => {
    assert.deepEqual(options, { mode: 'read' });
    return handle;
  } });
  const first = await store.openFolder();
  assert.equal(first.source.state, 'missing');
  assert.ok(reads.includes(SOURCE_PATH));

  let readCount = 0;
  files.set('manifest.json', () => ++readCount === 1 ? initial : changed);
  const updated = await store.refresh();
  assert.ok(readCount >= 4, 'manifest was reopened after detecting the change');
  assert.equal(updated.key, first.key);
  assert.deepEqual(updated.addedRevisionIds, [CANDIDATE]);
  assert.equal(updated.manifest.head, CANDIDATE);

  files.set('manifest.json', '{');
  await assert.rejects(store.refresh(), { code: 'invalid_manifest' });
  assert.equal(store.status.state, 'stale');
  assert.equal(store.project, updated);
  assert.equal(store.status.lastRead, updated.lastRead);

  files.set('manifest.json', changed);
  handle.permission = 'prompt';
  await assert.rejects(store.refresh(), { code: 'permission_denied' });
  assert.equal(store.status.state, 'permission');
  assert.equal(store.project, updated);
  const reconnected = await store.reconnect();
  assert.equal(store.status.state, 'ready');
  assert.equal(reconnected.key, first.key);
  assert.equal(reconnected.manifest.head, CANDIDATE);
});

test('snapshot replacement wins against an in-flight live refresh', async () => {
  const manifest = nativeManifest();
  const { handle } = liveFolder({ 'manifest.json': JSON.stringify(manifest) });
  const store = new ProjectStorage({ pickDirectory: async () => handle });
  await store.openFolder();
  let permit;
  handle.queryPermission = () => new Promise((resolve) => { permit = resolve; });
  const refresh = store.refresh();
  await Promise.resolve();
  const portable = await store.importSnapshot(imported(manifest));
  permit('granted');
  await refresh;
  assert.equal(store.project, portable);
  assert.equal(store.project.mode, 'snapshot');
});

test('native preview requires matching full frame, source and PNG digest', async () => {
  const manifest = nativeManifest();
  const frame = '6'.repeat(64);
  const fingerprint = '7'.repeat(64);
  const region = { x: 0, y: 0, width: 1, height: 1 };
  manifest.frames = { [frame]: {
    id: frame, revision: ROOT, source_fingerprint: fingerprint, width: 1, height: 1,
    full_width: 1, full_height: 1, region,
  } };
  manifest.frame_settings = { [frame]: { profile: 'srgb', region: null } };
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=', 'base64');
  const digest = sha256(png);
  const receipt = {
    version: 1, revision: ROOT, renderer_version: manifest.revisions[ROOT].recipe.renderer_version,
    source_digest: manifest.source.identity.digest, source_fingerprint: fingerprint,
    width: 1, height: 1, profile: 'srgb-v1', digest, frame,
  };
  const indexName = `cache/preview-${ROOT}.json`;
  const pngName = `cache/${digest}.png`;
  const store = new ProjectStorage();
  const load = async (meta = receipt, bytes = png) => store.importSnapshot(imported(manifest, {
    [indexName]: JSON.stringify(meta), [pngName]: bytes,
  }));
  const { reader } = await load();
  const preview = await reader.readPreview(ROOT);
  assert.deepEqual(preview.receipt, receipt);
  assert.deepEqual(Buffer.from(preview.bytes), png);
  const badSource = await load({ ...receipt, source_digest: '8'.repeat(64) });
  await assert.rejects(badSource.reader.readPreview(ROOT), { code: 'invalid_preview' });
  const edited = await load(receipt, 'different pixels');
  await assert.rejects(edited.reader.readPreview(ROOT), { code: 'preview_digest_mismatch' });
});

test('external-source manifests are rejected before reading assets', async () => {
  const store = new ProjectStorage();
  await assert.rejects(store.importSnapshot(imported({ ...nativeManifest(), version: 1 })), {
    code: 'unsupported_manifest',
  });
});
