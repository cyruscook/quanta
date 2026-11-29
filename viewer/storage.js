const MANIFEST = 'manifest.json';
const READ = { mode: 'read' };
const HASH = /^[0-9a-f]{64}$/;
const DATABASE = 'quanta-review';
const STORE = 'folder';
const FOLDER_KEY = 'last-opened';
const MAX_MANIFEST_BYTES = 16 * 1024 * 1024;
const MAX_SOURCE_BYTES = 128 * 1024 * 1024;
const MAX_ASSET_BYTES = 24_000_000;
const MAX_PREVIEW_RECEIPT_BYTES = 4096;
const MAX_PREVIEW_EDGE = 4096;
const MAX_PREVIEW_PIXELS = 4_000_000;
let nextProjectKey = 0;

export class ProjectAccessError extends Error {
  constructor(code, message, options) {
    super(message, options);
    this.name = 'ProjectAccessError';
    this.code = code;
  }
}

function object(value) {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value));
}

function digest(value) {
  return typeof value === 'string' && HASH.test(value);
}

function fail(code, message, cause) {
  throw new ProjectAccessError(code, message, cause ? { cause } : undefined);
}

function requireManifest(valid, detail) {
  if (!valid) fail('invalid_manifest', `Invalid project manifest. ${detail}`);
}

function equalValue(a, b) {
  if (a === b) return true;
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((value, index) => equalValue(value, b[index]));
  }
  if (!object(a) || !object(b)) return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((key) => (
    Object.hasOwn(b, key) && equalValue(a[key], b[key])
  ));
}

function validateLineage(revisions) {
  const visited = new Set();
  for (const start of Object.keys(revisions)) {
    const ancestors = new Set();
    let id = start;
    while (id && !visited.has(id)) {
      requireManifest(!ancestors.has(id), 'Revision lineage has a cycle.');
      ancestors.add(id);
      id = revisions[id].parent;
    }
    for (const id of ancestors) visited.add(id);
  }
}

export function validateManifest(value) {
  requireManifest(object(value) && Number.isSafeInteger(value.version), 'Missing version.');
  if (value.version !== 1) {
    fail('unsupported_manifest', `Project manifest version ${value.version} is unavailable.`);
  }
  const { source, revisions, head } = value;
  requireManifest(value.project_id == null || digest(value.project_id), 'Invalid project ID.');
  requireManifest(object(source) && typeof source.locator === 'string', 'Missing source locator.');
  requireManifest(object(source.identity) && digest(source.identity.digest)
    && Number.isSafeInteger(source.identity.plane) && source.identity.plane >= 0
    && object(source.identity.interpretation), 'Missing or invalid source identity.');
  requireManifest(object(revisions) && digest(head) && Object.hasOwn(revisions, head), 'Saved revision is missing.');
  for (const [id, revision] of Object.entries(revisions)) {
    requireManifest(digest(id) && object(revision) && revision.id === id
      && digest(revision.recipe_digest), 'Invalid revision identity.');
    const { parent, recipe } = revision;
    requireManifest(revision.label == null || typeof revision.label === 'string', `Invalid label for revision ${id}.`);
    requireManifest(parent == null || (digest(parent) && Object.hasOwn(revisions, parent)), `Revision ${id} has a missing parent.`);
    requireManifest(object(recipe) && equalValue(recipe.source, source.identity)
      && object(recipe.baseline) && typeof recipe.renderer_version === 'string'
      && Array.isArray(recipe.operations), `Invalid recipe for revision ${id}.`);
    requireManifest(recipe.dependencies === undefined || (Array.isArray(recipe.dependencies)
      && recipe.dependencies.every(digest)), `Invalid dependency digest for revision ${id}.`);
    for (const operation of recipe.operations) {
      requireManifest(object(operation) && typeof operation.id === 'string'
        && typeof operation.type === 'string' && Number.isSafeInteger(operation.version)
        && (operation.params === undefined || object(operation.params))
        && (operation.mask == null || digest(operation.mask)), `Invalid operation for revision ${id}.`);
    }
  }
  validateLineage(revisions);
  const masks = value.masks ?? {};
  const frames = value.frames ?? {};
  requireManifest(object(masks) && object(frames), 'Invalid mask or frame index.');
  for (const [id, mask] of Object.entries(masks)) {
    requireManifest(digest(id) && object(mask) && mask.id === id && object(mask.kind)
      && typeof mask.kind.type === 'string', 'Invalid mask entry.');
    if (mask.kind.type === 'raster') {
      requireManifest(digest(mask.kind.digest), `Invalid raster mask digest for ${id}.`);
    }
  }
  const frameSettings = value.frame_settings ?? {};
  requireManifest(object(frameSettings), 'Invalid frame settings index.');
  return { ...value, masks, frames, frame_settings: frameSettings };
}

function parseJson(text, code, label) {
  try {
    return JSON.parse(text);
  } catch (cause) {
    fail(code, `${label} is unreadable.`, cause);
  }
}

async function sha256(bytes) {
  const checksum = await globalThis.crypto.subtle.digest('SHA-256', bytes);
  return Array.from(new Uint8Array(checksum), (part) => part.toString(16).padStart(2, '0')).join('');
}

async function verifyFile(file, expected, code, message) {
  const bytes = await file.arrayBuffer();
  if (await sha256(bytes) !== expected) fail(code, message);
  return bytes;
}

function checkSize(file, limit, code, message) {
  if (file.size > limit) fail(code, message);
}

function checkSourceSize(file) {
  checkSize(file, MAX_SOURCE_BYTES, 'source_size_limit', 'The original photograph exceeds the 128 MiB browser limit.');
}

function accessError(error, code, message) {
  if (error instanceof ProjectAccessError) return error;
  if (error?.name === 'NotAllowedError' || error?.name === 'SecurityError') {
    return new ProjectAccessError('permission_denied', 'Read access to the folder is unavailable.', { cause: error });
  }
  return new ProjectAccessError(code, message, { cause: error });
}

function isMissing(error) {
  return error?.name === 'NotFoundError' || error?.name === 'TypeMismatchError';
}

function pathParts(path) {
  const parts = path.split('/');
  return parts.every((part) => part && part !== '.' && part !== '..' && !/[\\\0]/u.test(part)) ? parts : null;
}

function sourcePaths(locator, projectName) {
  const portable = locator.replaceAll('\\', '/');
  const name = portable.split('/').at(-1);
  const paths = new Set();
  const relative = portable.replace(/^\.\//, '');
  if (!/^[a-z][a-z\d+.-]*:/i.test(relative) && pathParts(relative)) paths.add(relative);
  const parts = portable.split('/');
  for (let i = parts.length - 2; i >= 0; i -= 1) {
    if (parts[i] === projectName) {
      const nested = parts.slice(i + 1).join('/');
      if (pathParts(nested)) paths.add(nested);
    }
  }
  if (name && pathParts(name)) paths.add(name);
  return { name: name || 'original image', paths };
}

function folderFiles(handle) {
  return {
    name: handle.name,
    mode: 'live',
    handle,
    async get(path) {
      const parts = pathParts(path);
      if (!parts) return null;
      try {
        let directory = handle;
        for (const part of parts.slice(0, -1)) directory = await directory.getDirectoryHandle(part);
        return await (await directory.getFileHandle(parts.at(-1))).getFile();
      } catch (error) {
        if (isMissing(error)) return null;
        throw accessError(error, 'read_failed', `Could not read ${path}.`);
      }
    },
  };
}

function snapshotFiles(selected) {
  const files = new Map();
  for (const file of selected) {
    const path = file.webkitRelativePath || file.name;
    if (!pathParts(path) || files.has(path)) {
      fail('invalid_snapshot', 'The snapshot has an invalid or duplicate file path.');
    }
    files.set(path, file);
  }
  const manifests = [...files.keys()].filter((path) => path.split('/').at(-1) === MANIFEST);
  if (manifests.length !== 1) {
    fail('invalid_snapshot', 'Select a snapshot folder containing one Quanta manifest.json.');
  }
  const prefix = manifests[0].slice(0, -MANIFEST.length);
  return {
    name: prefix.split('/').at(-2) || 'Quanta project',
    mode: 'snapshot',
    async get(path) { return files.get(prefix + path) ?? null; },
    *otherSources(name) {
      for (const [path, file] of files) {
        if (path.split('/').at(-1) === name) yield file;
      }
    },
  };
}

async function readManifest(files) {
  const file = await files.get(MANIFEST);
  if (!file) fail('document_not_found', 'The selected project has no manifest.json.');
  checkSize(file, MAX_MANIFEST_BYTES, 'manifest_size_limit', 'The project manifest exceeds the 16 MiB browser limit.');
  try {
    return await file.text();
  } catch (error) {
    throw accessError(error, 'read_failed', 'Could not read the project manifest.');
  }
}

async function verifiedSource(files, manifest, attached, previous) {
  const { name, paths } = sourcePaths(manifest.source.locator, files.name);
  const expected = manifest.source.identity.digest;
  if (attached?.digest === expected) return { file: attached.file, attached: true, name: attached.file.name };
  let issue;
  const checked = new Set();
  async function check(file, path) {
    if (!file || checked.has(file)) return null;
    checked.add(file);
    try {
      checkSourceSize(file);
      if (previous?.path !== path || previous.digest !== expected || previous.file.name !== file.name
        || previous.file.size !== file.size || previous.file.lastModified !== file.lastModified) {
        await verifyFile(file, expected, 'source_digest_mismatch', 'This file differs from the original photograph.');
      }
      return { file, name: file.name, path, digest: expected };
    } catch (error) {
      issue = accessError(error, 'source_unavailable', 'Could not read the original photograph.');
      if (issue.code === 'permission_denied') throw issue;
      return null;
    }
  }
  for (const path of paths) {
    const match = await check(await files.get(path), path);
    if (match) return match;
  }
  for (const file of files.otherSources?.(name) ?? []) {
    const match = await check(file, file.webkitRelativePath || file.name);
    if (match) return match;
  }
  return { name, error: issue ?? new ProjectAccessError('source_unavailable', 'Select the original photograph to render this project.') };
}

function previewError(detail) {
  fail('invalid_preview', `The native preview is invalid. ${detail}`);
}

function validatePreview(receipt, manifest, revision) {
  if (!object(receipt) || receipt.version !== 1 || receipt.revision !== revision.id
    || receipt.renderer_version !== revision.recipe.renderer_version || receipt.profile !== 'srgb-v1'
    || receipt.source_digest !== manifest.source.identity.digest || !digest(receipt.frame)
    || !digest(receipt.source_fingerprint) || !digest(receipt.digest)
    || !Number.isSafeInteger(receipt.width) || receipt.width < 1 || receipt.width > MAX_PREVIEW_EDGE
    || !Number.isSafeInteger(receipt.height) || receipt.height < 1 || receipt.height > MAX_PREVIEW_EDGE
    || receipt.width * receipt.height > MAX_PREVIEW_PIXELS) {
    previewError('Its receipt does not match this revision.');
  }
  const frame = manifest.frames[receipt.frame];
  const settings = manifest.frame_settings[receipt.frame];
  if (!object(frame) || frame.id !== receipt.frame || frame.revision !== receipt.revision
    || frame.source_fingerprint !== receipt.source_fingerprint
    || frame.width !== receipt.width || frame.height !== receipt.height
    || frame.full_width !== receipt.width || frame.full_height !== receipt.height
    || frame.region?.x !== 0 || frame.region?.y !== 0
    || frame.region?.width !== receipt.width || frame.region?.height !== receipt.height
    || !object(settings) || (settings.region != null && !equalValue(settings.region, frame.region))
    || settings.overlay != null || settings.coverage != null || settings.profile !== 'srgb') {
    previewError('Its full-image frame is unavailable or differs from the receipt.');
  }
}

function checkPng(bytes, width, height) {
  const data = new DataView(bytes);
  if (data.byteLength < 33 || data.getUint32(0) !== 0x89504e47 || data.getUint32(4) !== 0x0d0a1a0a
    || data.getUint32(8) !== 13 || data.getUint32(12) !== 0x49484452
    || data.getUint32(16) !== width || data.getUint32(20) !== height) {
    previewError('Its PNG dimensions differ from the receipt.');
  }
}

function projectReader(files, manifest, source) {
  return {
    async readSource() {
      if (!source.file) throw source.error;
      try {
        checkSourceSize(source.file);
        return await verifyFile(source.file, manifest.source.identity.digest, 'source_digest_mismatch',
          'This file differs from the original photograph.');
      } catch (error) {
        throw accessError(error, 'source_unavailable', 'Could not read the original photograph.');
      }
    },
    async readBlob(id) {
      if (!digest(id)) fail('invalid_digest', 'Expected a lowercase SHA-256 dependency digest.');
      const file = await files.get(`blobs/${id}`);
      if (!file) fail('blob_missing', `Dependency blob ${id} is missing.`);
      try {
        checkSize(file, MAX_ASSET_BYTES, 'dependency_size_limit', 'This dependency exceeds the browser input limit.');
        return await verifyFile(file, id, 'blob_digest_mismatch', `Dependency blob ${id} is damaged.`);
      } catch (error) {
        throw accessError(error, 'read_failed', `Could not read dependency blob ${id}.`);
      }
    },
    async readPreview(revisionId) {
      if (!digest(revisionId) || !Object.hasOwn(manifest.revisions, revisionId)) {
        fail('revision_not_found', 'The preview revision is unavailable.');
      }
      const index = await files.get(`cache/preview-${revisionId}.json`);
      if (!index) fail('preview_missing', 'No native preview is available for this revision.');
      try {
        checkSize(index, MAX_PREVIEW_RECEIPT_BYTES, 'invalid_preview', 'The native preview receipt exceeds the browser limit.');
        const receipt = parseJson(await index.text(), 'invalid_preview', 'The native preview receipt');
        validatePreview(receipt, manifest, manifest.revisions[revisionId]);
        const file = await files.get(`cache/${receipt.digest}.png`);
        if (!file) fail('preview_missing', `Native preview ${receipt.digest} is missing.`);
        checkSize(file, MAX_ASSET_BYTES, 'invalid_preview', 'The native preview exceeds the browser input limit.');
        const bytes = await verifyFile(file, receipt.digest, 'preview_digest_mismatch', 'The native preview PNG is damaged.');
        checkPng(bytes, receipt.width, receipt.height);
        return { bytes, receipt };
      } catch (error) {
        throw accessError(error, 'read_failed', 'Could not read the native preview.');
      }
    },
  };
}

function projectSource(source) {
  const state = source.file ? 'ready' : source.error?.code === 'source_digest_mismatch' ? 'mismatch' : 'missing';
  return { state, name: source.name, error: source.error };
}

function sameProject(previous, files, manifest) {
  if (!previous || previous.mode !== files.mode || previous.name !== files.name) return false;
  if (previous.manifest === manifest) return true;
  const previousId = previous.manifest.project_id;
  if (previousId && manifest.project_id && previousId !== manifest.project_id) return false;
  return equalValue(previous.manifest.source.identity, manifest.source.identity)
    && Object.keys(previous.manifest.revisions).some((id) => Object.hasOwn(manifest.revisions, id));
}

async function sameFolder(a, b) {
  if (a === b) return true;
  try {
    return Boolean(a && b && await a.isSameEntry?.(b));
  } catch {
    return false;
  }
}

function recentFolder(indexedDB, { projectId, handle } = {}) {
  if (!indexedDB) return Promise.resolve(undefined);
  return new Promise((resolve, reject) => {
    const open = indexedDB.open(DATABASE, 1);
    open.onerror = () => reject(open.error);
    open.onupgradeneeded = () => open.result.createObjectStore(STORE);
    open.onsuccess = () => {
      const db = open.result;
      const write = Boolean(handle);
      try {
        const tx = db.transaction(STORE, write ? 'readwrite' : 'readonly');
        const store = tx.objectStore(STORE);
        const projectKey = projectId ? `project-${projectId}` : null;
        const request = write ? store.put(handle, FOLDER_KEY) : store.get(projectKey ?? FOLDER_KEY);
        if (write && projectKey) store.put(handle, projectKey);
        tx.oncomplete = () => { db.close(); resolve(request.result); };
        tx.onabort = () => { db.close(); reject(tx.error); };
      } catch (error) {
        db.close();
        reject(error);
      }
    };
  }).catch(() => undefined);
}

export class ProjectStorage {
  #files = null;
  #project = null;
  #status = { state: 'empty' };
  #reviewTarget = null;
  #listeners = new Set();
  #reconnectHandle = null;
  #attached = null;
  #verified = null;
  #generation = 0;
  #selecting = false;
  #refreshing = null;
  #timer = null;
  #pollInterval;
  #pickDirectory;
  #indexedDB;

  constructor({ pollInterval = 3000, pickDirectory = globalThis.showDirectoryPicker?.bind(globalThis),
    indexedDB = globalThis.indexedDB } = {}) {
    this.#pollInterval = pollInterval;
    this.#pickDirectory = pickDirectory;
    this.#indexedDB = indexedDB;
  }

  get supportsLiveFolder() { return Boolean(this.#pickDirectory); }
  get project() { return this.#project; }
  get status() { return this.#status; }

  setReviewTarget(target) {
    const targetChanged = target?.projectId !== this.#reviewTarget?.projectId;
    this.#reviewTarget = target;
    if (!targetChanged) return;
    this.#generation += 1;
    this.#selecting = false;
    if (!target || this.#project?.manifest.project_id !== target.projectId) {
      this.#status = this.#project ? { state: 'ready', lastRead: this.#project.lastRead } : { state: 'empty' };
    }
  }

  #publish() {
    for (const listener of this.#listeners) listener(this.#project, this.#status);
  }

  #error(error) {
    this.#status = {
      state: error.code === 'permission_denied' ? 'permission' : this.#project ? 'stale' : 'error',
      error,
      lastRead: this.#project?.lastRead,
    };
    this.#publish();
  }

  #backgroundRefresh = () => {
    if (!globalThis.document?.hidden) void this.refresh().catch(() => {});
  };

  watch(listener) {
    this.#listeners.add(listener);
    if (this.#listeners.size === 1) {
      this.#timer = setInterval(this.#backgroundRefresh, this.#pollInterval);
      globalThis.addEventListener?.('focus', this.#backgroundRefresh);
      globalThis.document?.addEventListener('visibilitychange', this.#backgroundRefresh);
    }
    return () => {
      this.#listeners.delete(listener);
      if (!this.#listeners.size) {
        clearInterval(this.#timer);
        globalThis.removeEventListener?.('focus', this.#backgroundRefresh);
        globalThis.document?.removeEventListener('visibilitychange', this.#backgroundRefresh);
      }
    };
  }

  async #load(files, generation, restoring = false) {
    const previous = this.#project;
    const sameLocation = files.mode === 'snapshot' || await sameFolder(files.handle, this.#files?.handle);
    for (let attempt = 0; ; attempt += 1) {
      if (generation !== this.#generation) return this.#project;
      try {
        if (files.handle?.queryPermission && await files.handle.queryPermission(READ) !== 'granted') {
          fail('permission_denied', 'Read access to the folder is unavailable.');
        }
        const raw = await readManifest(files);
        const manifest = raw === previous?.manifestText ? previous.manifest
          : validateManifest(parseJson(raw, 'invalid_manifest', 'The project manifest'));
        if (this.#reviewTarget && manifest.project_id !== this.#reviewTarget.projectId) {
          if (restoring) return null;
          fail('project_mismatch', 'This folder does not match the project in the review link.');
        }
        const same = sameLocation && sameProject(previous, files, manifest);
        let source = await verifiedSource(files, manifest, same ? this.#attached : null,
          same && files === this.#files ? this.#verified : null);
        if (files.mode === 'live' && await readManifest(files) !== raw) {
          fail('document_changed', 'The project changed while it was being read.');
        }
        if (generation !== this.#generation) return this.#project;
        if (same && this.#attached?.digest === manifest.source.identity.digest) {
          const file = this.#attached.file;
          source = { file, attached: true, name: file.name };
        }
        const lastRead = new Date();
        const addedRevisionIds = same && previous.manifest !== manifest
          ? Object.keys(manifest.revisions).filter((id) => !Object.hasOwn(previous.manifest.revisions, id))
          : [];
        this.#project = {
          key: same ? previous.key : `project-${++nextProjectKey}`,
          mode: files.mode,
          name: files.name,
          manifest,
          manifestText: raw,
          reader: projectReader(files, manifest, source),
          source: projectSource(source),
          lastRead,
          addedRevisionIds,
          previousHead: same ? previous.manifest.head : null,
        };
        this.#status = { state: 'ready', lastRead };
        this.#files = files;
        this.#reconnectHandle = files.handle ?? null;
        if (!same) this.#attached = null;
        this.#verified = source.file && !source.attached ? source : null;
        this.#publish();
        return this.#project;
      } catch (cause) {
        const error = accessError(cause, 'read_failed', 'Could not read the project.');
        if (generation !== this.#generation) return this.#project;
        const retryable = ['document_changed', 'document_not_found', 'invalid_manifest', 'read_failed'];
        if (files.mode === 'live' && attempt < 2 && retryable.includes(error.code)) {
          await new Promise((resolve) => setTimeout(resolve, 45 * (attempt + 1)));
          continue;
        }
        if (error.code === 'permission_denied') this.#reconnectHandle = files.handle;
        this.#error(error);
        throw error;
      }
    }
  }

  async #select(action) {
    const generation = ++this.#generation;
    this.#selecting = true;
    try {
      return await action(generation);
    } finally {
      if (generation === this.#generation) this.#selecting = false;
    }
  }

  async openFolder() {
    if (!this.#pickDirectory) fail('folder_unsupported', 'Import a snapshot to review a project in this browser.');
    return this.#select(async (generation) => {
      let handle;
      try {
        handle = await this.#pickDirectory(READ);
      } catch (cause) {
        if (generation !== this.#generation || cause?.name === 'AbortError') return this.#project;
        const error = accessError(cause, 'read_failed', 'Could not open the project folder.');
        this.#error(error);
        throw error;
      }
      if (generation !== this.#generation) return this.#project;
      const project = await this.#load(folderFiles(handle), generation);
      if (generation === this.#generation) {
        void recentFolder(this.#indexedDB, { handle, projectId: project.manifest.project_id });
      }
      return project;
    });
  }

  async restoreFolder() {
    const target = this.#reviewTarget;
    if (!this.supportsLiveFolder || this.#selecting || (this.#files && (!target || this.#project.manifest.project_id === target.projectId))) {
      return this.#project;
    }
    const generation = this.#generation;
    let handle = await recentFolder(this.#indexedDB, { projectId: target?.projectId });
    if (!handle && target && !this.#project?.manifest.project_id) {
      const recent = this.#files?.handle ?? await recentFolder(this.#indexedDB);
      // A previously opened project may have just received its identity from the agent.
      if (recent?.name === target.name) handle = recent;
    }
    if (!handle || generation !== this.#generation) return this.#project;
    return this.#select(async (selected) => {
      const project = await this.#load(folderFiles(handle), selected, Boolean(target));
      if (project && selected === this.#generation && target) {
        void recentFolder(this.#indexedDB, { handle, projectId: target.projectId });
      }
      return project;
    });
  }

  async reconnect() {
    const handle = this.#reconnectHandle;
    if (!handle) return this.openFolder();
    return this.#select(async (generation) => {
      try {
        if (handle.requestPermission && await handle.requestPermission(READ) !== 'granted') {
          fail('permission_denied', 'Read access to the folder is unavailable.');
        }
      } catch (cause) {
        const error = accessError(cause, 'permission_denied', 'Read access to the folder is unavailable.');
        if (generation === this.#generation) this.#error(error);
        throw error;
      }
      const files = this.#files?.handle === handle ? this.#files : folderFiles(handle);
      const project = await this.#load(files, generation);
      if (generation === this.#generation) {
        void recentFolder(this.#indexedDB, { handle, projectId: project.manifest.project_id });
      }
      return project;
    });
  }

  async importSnapshot(selected) {
    let files;
    try {
      files = snapshotFiles(selected);
    } catch (error) {
      this.#error(error);
      throw error;
    }
    return this.#select((generation) => this.#load(files, generation));
  }

  async attachSource(file) {
    const project = this.#project;
    if (!project) fail('document_not_found', 'Open a project before choosing its original photograph.');
    const { digest: expected } = project.manifest.source.identity;
    try {
      checkSourceSize(file);
      await verifyFile(file, expected, 'source_digest_mismatch', 'This file differs from the original photograph.');
    } catch (error) {
      throw accessError(error, 'source_unavailable', 'Could not read the original photograph.');
    }
    if (this.#project?.key !== project.key) return this.#project;
    const source = { file, attached: true, name: file.name };
    this.#attached = { file, digest: expected };
    this.#project = {
      ...this.#project,
      reader: projectReader(this.#files, this.#project.manifest, source),
      source: projectSource(source),
      addedRevisionIds: [],
      previousHead: this.#project.manifest.head,
    };
    this.#publish();
    return this.#project;
  }

  refresh() {
    if (this.#files?.mode !== 'live' || this.#selecting
      || (this.#reviewTarget && this.#project.manifest.project_id !== this.#reviewTarget.projectId)
      || this.#reconnectHandle !== this.#files.handle) return Promise.resolve(this.#project);
    if (this.#refreshing?.generation === this.#generation) return this.#refreshing.promise;
    const run = { generation: this.#generation };
    run.promise = this.#load(this.#files, run.generation).finally(() => {
      if (this.#refreshing === run) this.#refreshing = null;
    });
    this.#refreshing = run;
    return run.promise;
  }
}
