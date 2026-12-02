import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import { ProjectStorage } from '../../viewer/storage.js';
import { readReviewLink } from '../../viewer/review-link.js';

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');
const ROOT = '1'.repeat(64);
const CANDIDATE = '2'.repeat(64);
const REVIEW = 'a'.repeat(64);
const ITEM = 'b'.repeat(64);
const SECOND = 'c'.repeat(64);
const FEEDBACK = `review/feedback-${REVIEW}.json`;
const PHOTO = 'original photo bytes';
const objectPath = id => `objects/sha256/${id.slice(0, 2)}/${id.slice(2, 4)}/${id}`;
const SOURCE_PATH = objectPath(sha256(PHOTO));

function nativeManifest({ withCandidate = false, saved = ROOT } = {}) {
  const identity = { digest: sha256(PHOTO), plane: 0, interpretation: {} };
  const recipe = { source: identity, renderer_version: '2.0.0', baseline: {}, operations: [] };
  const revision = (id, parent) => ({ id, parent, recipe, recipe_digest: '3'.repeat(64) });
  const revisions = { [ROOT]: revision(ROOT, null) };
  if (withCandidate) revisions[CANDIDATE] = revision(CANDIDATE, ROOT);
  return {
    version: 3,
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

function portableFiles(manifest, storage = { mode: 'managed', byte_length: PHOTO.length }) {
  const files = {};
  const put = (type, value) => {
    const text = JSON.stringify({ type, value }).replace('"ev":0', '"ev":0.0');
    const id = sha256(text);
    files[objectPath(id)] = text;
    return id;
  };
  const source = put('source', { source: manifest.source, storage });
  const labels = {};
  const revision_index = Object.fromEntries(Object.entries(manifest.revisions).map(([id, revision]) => {
    const { recipe, label, ...fields } = revision;
    if (label != null) labels[id] = label;
    return [id, put('revision', { ...fields, recipe: put('recipe', recipe) })];
  }));
  const mask_index = Object.fromEntries(Object.entries(manifest.masks ?? {})
    .map(([id, mask]) => [id, put('mask', mask)]));
  const frame_index = Object.fromEntries(Object.entries(manifest.frames ?? {})
    .map(([id, frame]) => [id, put('frame', { frame, settings: manifest.frame_settings?.[id] })]));
  const review_index = Object.fromEntries(Object.entries(manifest.reviews ?? {})
    .map(([id, review]) => [id, put('review', review)]));
  const root = put('catalog', { source, head: manifest.head, revision_index, mask_index, frame_index,
    idempotency_index: {}, labels, review_index });
  files['manifest.json'] = JSON.stringify({ version: manifest.version, project_id: manifest.project_id,
    root, generation: 1, store_format: 1 });
  return files;
}

function imported(manifest, extras = {}, root = 'portrait.quanta', storage) {
  return Object.entries({ ...portableFiles(manifest, storage), ...extras })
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
  };
  const directory = prefix => ({
    getDirectoryHandle: async part => directory(`${prefix}${part}/`),
    getFileHandle: part => handle.getFileHandle(prefix + part),
  });
  handle.getDirectoryHandle = directory('').getDirectoryHandle;
  return { handle, files, reads };
}

test('review links require exact identities and decode the folder name as a hint', () => {
  const projectId = 'a'.repeat(64);
  const fragment = `#review?project=${projectId}&name=Portrait%20%26%20%23.quanta`;
  assert.deepEqual(readReviewLink(fragment), { projectId, name: 'Portrait & #.quanta', revision: null });
  assert.deepEqual(readReviewLink(`${fragment}&revision=${ROOT}`), {
    projectId, name: 'Portrait & #.quanta', revision: ROOT,
  });
  assert.deepEqual(readReviewLink(`${fragment}&review=${REVIEW}`), {
    projectId, name: 'Portrait & #.quanta', reviewId: REVIEW,
  });
  assert.equal(readReviewLink('#help'), null);
  for (const hash of ['#review', `${fragment}&project=${CANDIDATE}`, `${fragment}&revision=1234567`,
    `${fragment}&review=1234567`, `${fragment}&review=${REVIEW}&revision=${ROOT}`,
    `${fragment}&review=${REVIEW}&review=${REVIEW}`]) {
    assert.throws(() => readReviewLink(hash), /invalid/);
  }
});

function projectWithReview() {
  const manifest = nativeManifest({ withCandidate: true });
  const review = { id: REVIEW, title: 'Portrait review', created_at_ms: 1000, items: [
    { id: ITEM, candidate_revision: CANDIDATE, baseline_revision: ROOT },
    { id: SECOND, candidate_revision: ROOT, baseline_revision: CANDIDATE },
  ] };
  manifest.reviews = { [REVIEW]: review };
  const feedback = { version: 1, review_id: REVIEW, project_id: manifest.project_id, submitted_at_ms: 3000,
    comments: [{ item_id: ITEM, comment: 'Keep this tone.' }, { item_id: SECOND, comment: '' }] };
  return { manifest, review, feedback };
}

test('a portable snapshot exposes its ordered review items and existing feedback', async () => {
  const { manifest, review, feedback } = projectWithReview();
  const store = new ProjectStorage();
  const project = await store.importSnapshot(imported(manifest, { [FEEDBACK]: JSON.stringify(feedback) }));
  assert.deepEqual(project.manifest.reviews[REVIEW], review);
  assert.deepEqual(await project.reader.readReviewFeedback(REVIEW), feedback);
  const invalid = { ...feedback, comments: feedback.comments.toReversed() };
  const broken = await store.importSnapshot(imported(manifest, { [FEEDBACK]: JSON.stringify(invalid) }));
  await assert.rejects(broken.reader.readReviewFeedback(REVIEW), { code: 'invalid_feedback' });
});

test('live review submission requests write only at submission and preserves the existing final receipt', async () => {
  const { manifest, feedback } = projectWithReview();
  const { handle, files } = liveFolder(portableFiles(manifest));
  const permissions = [];
  handle.requestPermission = async (options) => {
    permissions.push(options.mode);
    return 'granted';
  };
  const directory = handle.getDirectoryHandle;
  handle.getDirectoryHandle = async (part, options) => {
    if (part !== 'review' || !options?.create) return directory(part);
    return {
      async getFileHandle(name, fileOptions) {
        assert.deepEqual(fileOptions, { create: true });
        const path = `review/${name}`;
        if (!files.has(path)) files.set(path, '');
        const target = await handle.getFileHandle(path);
        target.createWritable = async (writeOptions) => {
          assert.deepEqual(writeOptions, { mode: 'exclusive' });
          let pending;
          return {
            async write(value) { pending = value; },
            async close() { files.set(path, pending); },
            async abort() { pending = undefined; },
          };
        };
        return target;
      },
    };
  };
  const store = new ProjectStorage({ pickDirectory: async () => handle });
  const project = await store.openFolder();
  assert.deepEqual(permissions, []);
  assert.equal(await project.reader.readReviewFeedback(REVIEW), null);
  const oversized = { ...feedback, comments: [{ item_id: ITEM, comment: 'é'.repeat(2049) }, feedback.comments[1]] };
  await assert.rejects(store.submitReviewFeedback(project, oversized), { code: 'invalid_feedback' });
  assert.deepEqual(permissions, []);
  assert.deepEqual(await store.submitReviewFeedback(project, feedback), feedback);
  assert.deepEqual(permissions, ['readwrite']);
  const final = files.get(FEEDBACK);
  assert.deepEqual(await project.reader.readReviewFeedback(REVIEW), feedback);
  await assert.rejects(store.submitReviewFeedback(project, { ...feedback, submitted_at_ms: 5000 }), { code: 'feedback_exists' });
  assert.equal(files.get(FEEDBACK), final);
});

test('linked folders verify manifest identity before any source access and allow snapshot recovery', async () => {
  const projectId = 'a'.repeat(64);
  const manifest = { ...nativeManifest(), project_id: projectId };
  const wrong = { ...manifest, project_id: 'b'.repeat(64) };
  const { handle, reads } = liveFolder({ ...portableFiles(wrong), [SOURCE_PATH]: PHOTO });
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
  const { handle, reads } = liveFolder(portableFiles(manifest));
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
  const { handle, reads } = liveFolder(portableFiles(manifest));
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
  assert.deepEqual(JSON.parse(reimported.manifestText), reimported.manifest);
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
    [objectPath(digest)]: dependency,
    [objectPath('4'.repeat(64))]: 'corrupt',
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
  const firstFiles = portableFiles(nativeManifest());
  const changedFiles = portableFiles(nativeManifest({ withCandidate: true, saved: CANDIDATE }));
  const initial = firstFiles['manifest.json'];
  const changed = changedFiles['manifest.json'];
  const { handle, files, reads } = liveFolder({ ...firstFiles, ...changedFiles, 'manifest.json': initial });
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
  const { handle } = liveFolder(portableFiles(manifest));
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
  const bundle = await store.importSnapshot(imported(manifest, {
    [indexName]: '{broken',
    [`review/preview-${ROOT}.json`]: JSON.stringify(receipt), [`review/${digest}.png`]: png,
  }));
  assert.equal((await bundle.reader.readPreview(ROOT)).origin, 'review');
});

test('unsupported document schemas are rejected before reading objects', async () => {
  const store = new ProjectStorage();
  await assert.rejects(store.importSnapshot(imported({ ...nativeManifest(), version: 1 })), {
    code: 'unsupported_manifest',
  });
});

test('portable object corruption is rejected and recipe float spellings are retained', async () => {
  const manifest = nativeManifest();
  manifest.revisions[ROOT].recipe.operations.push({ id: 'lift', type: 'exposure', version: 1, params: { ev: 0 } });
  const store = new ProjectStorage();
  const project = await store.importSnapshot(imported(manifest));
  assert.match(project.manifestText, /"ev":0\.0/);
  const files = portableFiles(manifest);
  const { root } = JSON.parse(files['manifest.json']);
  await assert.rejects(store.importSnapshot(imported(manifest, { [objectPath(root)]: '{}' })), {
    code: 'invalid_manifest',
  });
});

test('linked originals require explicit, digest-matching selection', async () => {
  const store = new ProjectStorage();
  const project = await store.importSnapshot(imported(nativeManifest(), { [SOURCE_PATH]: PHOTO },
    'portrait.quanta', { mode: 'linked', locator: '/untrusted/original.png' }));
  assert.equal(project.source.linked, true);
  assert.equal(project.source.state, 'missing');
  await assert.rejects(store.chooseLinkedSource(file('other.png', 'other photo')), {
    code: 'source_digest_mismatch',
  });
  const attached = await store.chooseLinkedSource(file('original.png', PHOTO));
  assert.equal(attached.source.state, 'ready');
  assert.equal(attached.key, project.key);
  assert.equal(Buffer.from(await attached.reader.readSource()).toString(), PHOTO);
});

function writableDestination() {
  const files = new Map();
  const published = [];
  const seenModes = [];
  const settings = { permission: 'granted', interrupt: undefined, damage: false };
  const missing = () => { throw new DOMException('Missing file', 'NotFoundError'); };
  const dir = (prefix) => ({
    async queryPermission(options) { seenModes.push(options.mode); return settings.permission; },
    async getDirectoryHandle(name) { return dir(`${prefix}${name}/`); },
    async getFileHandle(name, options) {
      const path = `${prefix}${name}`;
      if (!files.has(path)) {
        if (!options?.create) missing();
        files.set(path, new Blob());
      }
      return {
        async getFile() { return new File([files.get(path)], name); },
        async createWritable(options) {
          assert.equal(options.mode, 'exclusive');
          let bytes;
          return {
            async write(contents) {
              bytes = contents;
              settings.interrupt?.(path);
            },
            async close() {
              const output = settings.damage && name !== 'manifest.json'
                ? new Uint8Array(bytes.size) : bytes;
              files.set(path, new Blob([output]));
              published.push(path);
            },
            async abort() {},
          };
        },
      };
    },
  });
  return {
    files, published, seenModes, settings,
    pickDirectory: async (options) => { seenModes.push(options.mode); return dir(''); },
  };
}

test('granted project export verifies content before publishing the manifest and preserves an existing project', async () => {
  const destination = writableDestination();
  const storage = new ProjectStorage({ pickDirectory: destination.pickDirectory, indexedDB: null });
  const project = await storage.importSnapshot(imported(nativeManifest(), { [SOURCE_PATH]: PHOTO }));
  await storage.exportToFolder(project.name);
  assert.equal(destination.published.at(-1), 'portrait.quanta/manifest.json');
  assert.deepEqual(new Set(destination.seenModes), new Set(['readwrite']));
  assert.equal(await destination.files.get(`portrait.quanta/${SOURCE_PATH}`).text(), PHOTO);
  const before = [...destination.files];
  await assert.rejects(storage.exportToFolder(project.name), { code: 'destination_conflict' });
  assert.deepEqual([...destination.files], before);
});

test('denied, revoked, cancelled and corrupt folder writes leave an unpublished snapshot', async () => {
  const destination = writableDestination();
  const storage = new ProjectStorage({ pickDirectory: destination.pickDirectory, indexedDB: null });
  const project = await storage.importSnapshot(imported(nativeManifest(), { [SOURCE_PATH]: PHOTO }));
  const root = `${project.name}/manifest.json`;
  destination.settings.permission = 'denied';
  await assert.rejects(storage.exportToFolder(project.name), { code: 'permission_denied' });
  assert.equal(destination.files.size, 0);
  destination.settings.permission = 'granted';
  destination.settings.interrupt = () => { destination.settings.permission = 'denied'; };
  await assert.rejects(storage.exportToFolder(project.name), { code: 'permission_denied' });
  assert.ok(!destination.files.has(root));
  destination.settings.permission = 'granted';
  const controller = new AbortController();
  destination.settings.interrupt = () => controller.abort();
  await assert.rejects(storage.exportToFolder(project.name, { signal: controller.signal }), { name: 'AbortError' });
  assert.ok(!destination.files.has(root));
  destination.settings.interrupt = undefined;
  await storage.exportToFolder(project.name);
  assert.equal(destination.published.at(-1), root);

  const corrupt = writableDestination();
  const other = new ProjectStorage({ pickDirectory: corrupt.pickDirectory, indexedDB: null });
  await other.importSnapshot(imported(nativeManifest(), { [SOURCE_PATH]: PHOTO }));
  corrupt.settings.damage = true;
  await assert.rejects(other.exportToFolder(project.name), { code: 'destination_checksum' });
  assert.ok(!corrupt.files.has(root));
});
