const MANIFEST = 'manifest.json';
const READ = { mode: 'read' };
const WRITE = { mode: 'readwrite' };
const HASH = /^[0-9a-f]{64}$/;
const DATABASE = 'quanta-review';
const STORE = 'folder';
const FOLDER_KEY = 'last-opened';
const MANAGED_DATABASE = 'quanta-projects';
const MANAGED_FILES = 'files';
const MANAGED_RECENT = 'last-opened';
const MAX_MANIFEST_BYTES = 16 * 1024 * 1024;
const MAX_SOURCE_BYTES = 128 * 1024 * 1024;
const MAX_ASSET_BYTES = 24_000_000;
const GRADE_LUT_BYTES = 33 * 33 * 33 * 3 * 4;
const MAX_REPAIR_PATCH_BYTES = 80 + 512 * 512 * 16;
const MAX_REPAIR_PATCH_STORAGE = 32 * 1024 * 1024;
const DEPTH_MAP_HEADER_BYTES = 224;
const MAX_DEPTH_MAP_BYTES = DEPTH_MAP_HEADER_BYTES + 1024 * 1024 * 2;
const MAX_DEPTH_MAP_STORAGE = 64 * 1024 * 1024;
const MAX_PREVIEW_RECEIPT_BYTES = 4096;
const MAX_PREVIEW_EDGE = 4096;
const MAX_PREVIEW_PIXELS = 4_000_000;
const MAX_FEEDBACK_BYTES = 3 * 1024 * 1024;
export const MAX_COMMENT_BYTES = 4096;
const utf8 = new TextEncoder();
const strictUtf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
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

function validateManifest(value) {
  requireManifest(object(value) && Number.isSafeInteger(value.version), 'Missing version.');
  if (value.version !== 3) {
    fail('unsupported_manifest', `Project manifest version ${value.version} is unavailable.`);
  }
  const { source, revisions, head } = value;
  requireManifest(digest(value.project_id), 'Invalid project ID.');
  requireManifest(object(source) && object(source.identity) && digest(source.identity.digest)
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

export async function sha256(bytes) {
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
  };
}

function feedbackPath(id) {
  return `review/feedback-${id}.json`;
}

function validateReviewFeedback(feedback, projectId, review) {
  if (!object(feedback) || feedback.version !== 1 || feedback.project_id !== projectId
      || feedback.review_id !== review.id || !Array.isArray(feedback.comments)
      || !Object.keys(feedback).every((key) => ['version', 'project_id', 'review_id', 'comments', 'submitted_at_ms'].includes(key))
      || (feedback.submitted_at_ms != null && (!Number.isSafeInteger(feedback.submitted_at_ms) || feedback.submitted_at_ms < 0))
      || feedback.comments.length !== review.items.length
      || !feedback.comments.every((entry, index) => object(entry) && Object.keys(entry).length === 2
        && entry.item_id === review.items[index].id && typeof entry.comment === 'string'
        && (entry.comment.isWellFormed?.() ?? (strictUtf8.decode(utf8.encode(entry.comment)) === entry.comment))
        && utf8.encode(entry.comment).length <= MAX_COMMENT_BYTES)) {
    fail('invalid_feedback', 'This review’s submitted feedback is invalid.');
  }
  return feedback;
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

function objectPath(id) {
  return `objects/sha256/${id.slice(0, 2)}/${id.slice(2, 4)}/${id}`;
}

async function portableManifest(files, root) {
  requireManifest(digest(root.project_id) && digest(root.root) && root.store_format === 1
    && Number.isSafeInteger(root.generation) && root.generation > 0, 'Invalid portable root.');
  let readBytes = 0;
  const objects = new Map();
  async function readObject(id, type) {
    requireManifest(digest(id), 'Invalid portable object digest.');
    let raw = objects.get(id);
    if (raw === undefined) {
      const file = await files.get(objectPath(id));
      requireManifest(file, `Missing portable ${type} object ${id}.`);
      readBytes += file.size;
      if (readBytes > MAX_MANIFEST_BYTES) fail('manifest_size_limit', 'Portable project metadata exceeds the 16 MiB browser limit.');
      const bytes = await verifyFile(file, id, 'invalid_manifest', `Portable ${type} object ${id} is damaged.`);
      try {
        raw = strictUtf8.decode(bytes);
      } catch (cause) {
        fail('invalid_manifest', `Portable ${type} object is unreadable.`, cause);
      }
      objects.set(id, raw);
    }
    const envelope = parseJson(raw, 'invalid_manifest', `Portable ${type} object`);
    requireManifest(object(envelope) && Object.keys(envelope).length === 2 && envelope.type === type
      && object(envelope.value), `Invalid portable ${type} object.`);
    return { value: envelope.value, raw };
  }
  const { value: catalog } = await readObject(root.root, 'catalog');
  const { value: original } = await readObject(catalog.source, 'source');
  const { source, storage } = original;
  requireManifest(object(storage) && (
    (storage.mode === 'managed' && (storage.byte_length == null
      || (Number.isSafeInteger(storage.byte_length) && storage.byte_length > 0)))
    || (storage.mode === 'linked' && typeof storage.locator === 'string')
  ), 'Invalid source storage mode.');
  const { revision_index, mask_index, frame_index, labels = {} } = catalog;
  requireManifest([revision_index, mask_index, frame_index, labels].every(object), 'Invalid portable catalog indexes.');
  requireManifest(Object.entries(labels).every(([id, label]) => (
    Object.hasOwn(revision_index, id) && typeof label === 'string'
  )), 'Invalid portable revision label.');

  const recipes = new Map();
  const revisions = {};
  const revisionText = [];
  let revisionBytes = 0;
  for (const [id, descriptor] of Object.entries(revision_index)) {
    requireManifest(digest(id), 'Invalid portable revision ID.');
    const { value } = await readObject(descriptor, 'revision');
    const recipeId = value.recipe;
    if (!recipes.has(recipeId)) {
      const { value: recipe, raw } = await readObject(recipeId, 'recipe');
      // Rust serializes the tagged envelope in this order. Preserve recipe JSON number spellings for hashing.
      const match = /^\{\s*"type"\s*:\s*"recipe"\s*,\s*"value"\s*:\s*([\s\S]+)\}\s*$/u.exec(raw);
      requireManifest(match, 'Invalid portable recipe envelope.');
      recipes.set(recipeId, { recipe, text: match[1] });
    }
    const { recipe, text } = recipes.get(recipeId);
    const revision = { id: value.id, parent: value.parent, recipe_digest: value.recipe_digest };
    if (Object.hasOwn(labels, id)) revision.label = labels[id];
    const entry = `"${id}":${JSON.stringify(revision).slice(0, -1)},"recipe":${text}}`;
    revisionBytes += entry.length;
    if (revisionBytes > MAX_MANIFEST_BYTES) fail('manifest_size_limit', 'Portable history exceeds the 16 MiB browser limit.');
    revisionText.push(entry);
    revisions[id] = { ...revision, recipe };
  }
  const masks = {};
  const frames = {};
  const frame_settings = {};
  for (const [id, descriptor] of Object.entries(mask_index)) {
    requireManifest(digest(id), 'Invalid portable mask ID.');
    const { value } = await readObject(descriptor, 'mask');
    masks[id] = value;
  }
  for (const [id, descriptor] of Object.entries(frame_index)) {
    requireManifest(digest(id), 'Invalid portable frame ID.');
    const { value } = await readObject(descriptor, 'frame');
    requireManifest(object(value.frame) && value.frame.id === id, 'Invalid portable frame entry.');
    frames[id] = value.frame;
    if (value.settings != null) frame_settings[id] = value.settings;
  }
  const reviewIndex = catalog.review_index ?? {};
  const reviews = {};
  requireManifest(object(reviewIndex), 'Invalid review index.');
  for (const [id, descriptor] of Object.entries(reviewIndex)) {
    const { value } = await readObject(descriptor, 'review');
    requireManifest(digest(id) && object(value) && value.id === id && Array.isArray(value.items)
      && Number.isSafeInteger(value.created_at_ms) && value.created_at_ms >= 0
      && value.items.length > 0 && value.items.length <= 100
      && (value.title == null || (typeof value.title === 'string' && utf8.encode(value.title).length <= 256)),
    'Invalid review entry.');
    const itemIds = new Set();
    for (const item of value.items) {
      requireManifest(object(item) && digest(item.id) && !itemIds.has(item.id)
        && Object.hasOwn(revisions, item.candidate_revision) && Object.hasOwn(revisions, item.baseline_revision),
      'Invalid review item or missing review revision.');
      itemIds.add(item.id);
    }
    reviews[id] = value;
  }
  const inferenceIndex = catalog.idempotency_index ?? {};
  requireManifest(object(inferenceIndex), 'Invalid inference index.');
  for (const descriptor of Object.values(inferenceIndex)) await readObject(descriptor, 'inference');
  const gradeLuts = catalog.grade_luts_v1 ?? [];
  requireManifest(Array.isArray(gradeLuts) && gradeLuts.length <= 128 && gradeLuts.every(digest)
    && new Set(gradeLuts).size === gradeLuts.length, 'Invalid grade LUT index.');
  const repairPatches = catalog.repair_patches_v1 ?? {};
  requireManifest(object(repairPatches) && Object.keys(repairPatches).length <= 4096
    && Object.entries(repairPatches).every(([id, bytes]) => digest(id)
    && Number.isSafeInteger(bytes) && bytes >= 80 && bytes <= MAX_REPAIR_PATCH_BYTES)
    && Object.values(repairPatches).reduce((sum, bytes) => sum + bytes, 0) <= MAX_REPAIR_PATCH_STORAGE,
  'Invalid retained repair patch index.');
  const relativeDepthMaps = catalog.relative_depth_maps_v1 ?? {};
  requireManifest(object(relativeDepthMaps) && Object.keys(relativeDepthMaps).length <= 64
    && Object.entries(relativeDepthMaps).every(([id, bytes]) => digest(id)
      && Number.isSafeInteger(bytes) && bytes >= DEPTH_MAP_HEADER_BYTES && bytes <= MAX_DEPTH_MAP_BYTES)
    && Object.values(relativeDepthMaps).reduce((total, bytes) => total + bytes, 0) <= MAX_DEPTH_MAP_STORAGE,
  'Invalid relative depth map index.');
  const fields = { version: 3, project_id: root.project_id, source, head: catalog.head, masks, frames, frame_settings, reviews,
    repair_patches_v1: repairPatches, relative_depth_maps_v1: relativeDepthMaps };
  const manifest = validateManifest({ ...fields, revisions });
  const manifestText = `${JSON.stringify(fields).slice(0, -1)},"revisions":{${revisionText.join(',')}}}`;
  if (new TextEncoder().encode(manifestText).byteLength > MAX_MANIFEST_BYTES) {
    fail('manifest_size_limit', 'Portable history exceeds the 16 MiB browser limit.');
  }
  return { manifest, manifestText, storage, objects, gradeLuts, repairPatches, relativeDepthMaps };
}

async function readSourceFile(file, expected) {
  checkSourceSize(file);
  try {
    return await verifyFile(file, expected, 'source_digest_mismatch', 'The photograph differs from the recorded original.');
  } catch (error) {
    throw accessError(error, 'source_unavailable', 'Could not read the project’s source photograph.');
  }
}

async function verifiedSource(files, manifest, storage, previous, selected) {
  const expected = manifest.source.identity.digest;
  const path = objectPath(expected);
  const linked = storage?.mode === 'linked';
  const file = linked ? selected : await files.get(path);
  if (!file) {
    const message = linked ? 'Choose the original photograph to render this linked project.'
      : `The project’s embedded source is missing (${path}).`;
    return { linked, error: new ProjectAccessError('source_unavailable', message) };
  }
  try {
    checkSourceSize(file);
    if (storage?.byte_length != null && file.size !== storage.byte_length) {
      fail('source_digest_mismatch', 'The embedded photograph differs from its recorded size.');
    }
    if (previous?.digest !== expected || previous.file.size !== file.size
        || previous.file.lastModified !== file.lastModified || (linked && previous.file !== file)) {
      await readSourceFile(file, expected);
    }
    return { file, digest: expected, linked };
  } catch (error) {
    if (error.code === 'permission_denied') throw error;
    return { error, linked };
  }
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
  async function dependencyFile(id, expectedBytes) {
    if (!digest(id)) fail('invalid_digest', 'Expected a lowercase SHA-256 dependency digest.');
    const path = objectPath(id);
    const file = await files.get(path);
    if (!file) fail('blob_missing', `Dependency blob ${id} is missing.`);
    checkSize(file, MAX_ASSET_BYTES, 'dependency_size_limit', 'This dependency exceeds the browser input limit.');
    if (expectedBytes != null && file.size !== expectedBytes) {
      fail('invalid_mask_data', `Dependency blob ${id} differs from its recorded dimensions.`);
    }
    return file;
  }
  return {
    async readReviewFeedback(id) {
      if (!Object.hasOwn(manifest.reviews, id)) fail('review_not_found', 'This review is unavailable.');
      const file = await files.get(feedbackPath(id));
      if (!file?.size) return null;
      checkSize(file, MAX_FEEDBACK_BYTES, 'invalid_feedback', 'The submitted feedback file is too large.');
      let raw;
      try {
        raw = strictUtf8.decode(await file.arrayBuffer());
      } catch (error) {
        fail('invalid_feedback', 'The submitted feedback text is unreadable.', error);
      }
      const feedback = parseJson(raw, 'invalid_feedback', 'The submitted feedback');
      return validateReviewFeedback(feedback, manifest.project_id, manifest.reviews[id]);
    },
    async readSource() {
      if (!source.file) throw source.error;
      return readSourceFile(source.file, source.digest);
    },
    async readBlob(id) {
      try {
        const file = await dependencyFile(id);
        return await verifyFile(file, id, 'blob_digest_mismatch', `Dependency blob ${id} is damaged.`);
      } catch (error) {
        throw accessError(error, 'read_failed', `Could not read dependency blob ${id}.`);
      }
    },
    // Render inputs transfer ownership to the worker. WASM verifies their digests before use.
    async readRenderSource() {
      if (!source.file) throw source.error;
      try {
        return await source.file.arrayBuffer();
      } catch (error) {
        throw accessError(error, 'source_unavailable', 'Could not read the project’s source photograph.');
      }
    },
    async readRenderBlob(id, expectedBytes) {
      try {
        return await (await dependencyFile(id, expectedBytes)).arrayBuffer();
      } catch (error) {
        throw accessError(error, 'read_failed', `Could not read dependency blob ${id}.`);
      }
    },
    async readPreview(revisionId, { minimumLongEdge = 0 } = {}) {
      if (!digest(revisionId) || !Object.hasOwn(manifest.revisions, revisionId)) {
        fail('revision_not_found', 'The preview revision is unavailable.');
      }
      let firstError;
      for (const directory of ['cache', 'review']) {
        try {
          const index = await files.get(`${directory}/preview-${revisionId}.json`);
          if (!index) continue;
          checkSize(index, MAX_PREVIEW_RECEIPT_BYTES, 'invalid_preview', 'The native preview receipt exceeds the browser limit.');
          const receipt = parseJson(await index.text(), 'invalid_preview', 'The native preview receipt');
          validatePreview(receipt, manifest, manifest.revisions[revisionId]);
          if (Math.max(receipt.width, receipt.height) < minimumLongEdge) {
            fail('preview_too_small', 'The native preview is too small for this display.');
          }
          const file = await files.get(`${directory}/${receipt.digest}.png`);
          if (!file) fail('preview_missing', `Native preview ${receipt.digest} is missing.`);
          checkSize(file, MAX_ASSET_BYTES, 'invalid_preview', 'The native preview exceeds the browser input limit.');
          const bytes = await verifyFile(file, receipt.digest, 'preview_digest_mismatch', 'The native preview PNG is damaged.');
          checkPng(bytes, receipt.width, receipt.height);
          return { bytes, receipt, origin: directory };
        } catch (cause) {
          const error = accessError(cause, 'read_failed', 'Could not read the native preview.');
          if (error.code === 'permission_denied') throw error;
          firstError ??= error;
        }
      }
      if (firstError) throw firstError;
      fail('preview_missing', 'No native preview is available for this revision.');
    },
  };
}

function projectSource(source) {
  const state = source.file ? 'ready' : source.error?.code === 'source_digest_mismatch' ? 'mismatch' : 'missing';
  return { state, error: source.error, linked: source.linked };
}

function sameProject(previous, files, manifest) {
  if (!previous || previous.mode !== files.mode || previous.name !== files.name) return false;
  if (previous.manifest === manifest) return true;
  if (previous.manifest.project_id !== manifest.project_id) return false;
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

function managedError(error) {
  if (error instanceof ProjectAccessError || error?.name === 'AbortError') return error;
  if (error?.name === 'QuotaExceededError') {
    return new ProjectAccessError('storage_quota', 'Browser storage is full. The previous project is still available.', { cause: error });
  }
  return new ProjectAccessError('storage_unavailable', 'Browser project storage is unavailable.', { cause: error });
}

function managedTransaction(indexedDB, mode, action, signal) {
  signal?.throwIfAborted();
  if (!indexedDB) fail('storage_unavailable', 'Browser project storage is unavailable.');
  return new Promise((resolve, reject) => {
    const open = indexedDB.open(MANAGED_DATABASE, 1);
    open.onupgradeneeded = () => open.result.createObjectStore(MANAGED_FILES);
    open.onerror = () => reject(managedError(open.error));
    open.onsuccess = () => {
      const db = open.result;
      let tx;
      try {
        signal?.throwIfAborted();
        tx = db.transaction(MANAGED_FILES, mode, { durability: 'strict' });
      } catch (error) {
        db.close();
        reject(managedError(error));
        return;
      }
      let result;
      let failure;
      const abort = () => {
        try { tx.abort(); } catch { /* The transaction has finished. */ }
      };
      signal?.addEventListener('abort', abort, { once: true });
      const close = () => {
        signal?.removeEventListener('abort', abort);
        db.close();
      };
      tx.oncomplete = () => { close(); resolve(result); };
      tx.onabort = () => { close(); reject(managedError(failure ?? signal?.reason ?? tx.error)); };
      const run = (callback) => {
        try {
          signal?.throwIfAborted();
          callback();
        } catch (error) {
          failure = error;
          abort();
        }
      };
      run(() => action(tx.objectStore(MANAGED_FILES), run, (value) => { result = value; }));
    };
  });
}

function managedRead(indexedDB, key) {
  return managedTransaction(indexedDB, 'readonly', (store, run, result) => {
    const request = store.get(key);
    request.onsuccess = () => run(() => result(request.result));
  });
}

function managedFiles(indexedDB, projectId, name) {
  return {
    mode: 'managed',
    name,
    projectId,
    async get(path) {
      const bytes = await managedRead(indexedDB, [projectId, path]);
      return bytes == null ? null : new File([bytes], path.split('/').at(-1), { lastModified: 0 });
    },
  };
}

async function snapshotEntries(files, record, source) {
  if (record.storage.mode === 'linked') {
    fail('linked_source', 'Bundle linked originals with quanta backup before importing an editable copy.');
  }
  if (!source?.file) throw source?.error ?? new ProjectAccessError('source_unavailable', 'The project original is missing.');
  const entries = new Map([[MANIFEST, new Blob([record.raw])]]);
  for (const [id, raw] of record.objects) entries.set(objectPath(id), new Blob([raw]));
  await readSourceFile(source.file, source.digest);
  entries.set(objectPath(source.digest), source.file);
  for (const { kind } of Object.values(record.manifest.masks)) {
    if (kind.type !== 'raster') continue;
    const path = objectPath(kind.digest);
    if (entries.has(path)) continue;
    const file = await files.get(path);
    if (!file) fail('blob_missing', `Dependency blob ${kind.digest} is missing.`);
    checkSize(file, MAX_ASSET_BYTES, 'dependency_size_limit', 'This dependency exceeds the browser input limit.');
    if (file.size !== kind.width * kind.height) fail('invalid_mask_data', 'Raster coverage is the wrong size.');
    await verifyFile(file, kind.digest, 'blob_digest_mismatch', `Dependency blob ${kind.digest} is damaged.`);
    entries.set(path, file);
  }
  for (const id of record.gradeLuts) {
    const path = objectPath(id);
    const file = await files.get(path);
    if (!file) fail('blob_missing', `Grade LUT ${id} is missing.`);
    if (file.size !== GRADE_LUT_BYTES) fail('invalid_artifact', 'The grade LUT has an invalid byte count.');
    await verifyFile(file, id, 'blob_digest_mismatch', `Grade LUT ${id} is damaged.`);
    entries.set(path, file);
  }
  for (const [id, length] of Object.entries(record.repairPatches)) {
    const path = objectPath(id);
    const file = await files.get(path);
    if (!file) fail('blob_missing', `Repair patch ${id} is missing.`);
    if (file.size !== length) fail('invalid_artifact', 'The repair patch has an invalid byte count.');
    await verifyFile(file, id, 'blob_digest_mismatch', `Repair patch ${id} is damaged.`);
    entries.set(path, file);
  }
  for (const [id, length] of Object.entries(record.relativeDepthMaps)) {
    const path = objectPath(id);
    const file = await files.get(path);
    if (!file) fail('blob_missing', `Relative depth map ${id} is missing.`);
    if (file.size !== length) fail('invalid_artifact', 'The relative depth map has an invalid byte count.');
    await verifyFile(file, id, 'blob_digest_mismatch', `Relative depth map ${id} is damaged.`);
    entries.set(path, file);
  }
  return entries;
}

function folderWriteError(error) {
  if (error instanceof ProjectAccessError || error?.name === 'AbortError') return error;
  if (error?.name === 'NotAllowedError' || error?.name === 'SecurityError') {
    return new ProjectAccessError('permission_denied', 'Write access to the destination folder is unavailable.', { cause: error });
  }
  if (error?.name === 'NoModificationAllowedError' || error?.name === 'TypeMismatchError') {
    return new ProjectAccessError('destination_conflict', 'The destination is already in use.', { cause: error });
  }
  if (error?.name === 'QuotaExceededError') {
    return new ProjectAccessError('storage_quota', 'The destination does not have enough space for the project.', { cause: error });
  }
  return new ProjectAccessError('write_failed', 'Could not publish the project to the selected folder.', { cause: error });
}

async function checkFolderWriteAccess(directory) {
  if (directory.queryPermission && await directory.queryPermission(WRITE) !== 'granted') {
    fail('permission_denied', 'Write access to the destination folder is unavailable. Choose it again to resume the export.');
  }
}

async function existingFile(directory, name) {
  try {
    return await (await directory.getFileHandle(name)).getFile();
  } catch (error) {
    if (error.name === 'NotFoundError') return null;
    throw error;
  }
}

async function stageFolderFile(root, path, contents, signal) {
  signal?.throwIfAborted();
  await checkFolderWriteAccess(root);
  const parts = pathParts(path);
  let directory = root;
  for (const part of parts.slice(0, -1)) directory = await directory.getDirectoryHandle(part, { create: true });
  const name = parts.at(-1);
  const handle = await directory.getFileHandle(name, { create: true });
  const writer = await handle.createWritable({ mode: 'exclusive', keepExistingData: false });
  let closed = false;
  try {
    const existing = await handle.getFile();
    if (existing.size) {
      if (path === MANIFEST) fail('destination_conflict', 'A project already exists at the destination. Choose a different folder.');
      if (existing.size !== contents.size) fail('destination_conflict', `The existing object ${name} has different contents.`);
      await verifyFile(existing, name, 'destination_conflict', `The existing object ${name} has different contents.`);
      return;
    }
    await writer.write(contents);
    signal?.throwIfAborted();
    await checkFolderWriteAccess(root);
    if ((await handle.getFile()).size) fail('destination_conflict', `The destination file ${name} changed during export.`);
    await writer.close();
    closed = true;
    const stored = await handle.getFile();
    if (stored.size !== contents.size) fail('destination_checksum', `The written file ${name} is incomplete.`);
    const expected = path === MANIFEST ? await sha256(await contents.arrayBuffer()) : name;
    await verifyFile(stored, expected, 'destination_checksum', `The written file ${name} is damaged.`);
  } finally {
    if (!closed) await writer.abort().catch(() => {});
  }
}

export class ProjectStorage {
  #files = null;
  #project = null;
  #status = { state: 'empty' };
  #reviewTarget = null;
  #listeners = new Set();
  #reconnectHandle = null;
  #verified = null;
  #manifestRecord = null;
  #linkedSource = null;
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

  async #load(files, generation, restoring = false, selectedSource) {
    const previous = this.#project;
    const sameLocation = files.mode === 'snapshot' || await sameFolder(files.handle, this.#files?.handle);
    for (let attempt = 0; ; attempt += 1) {
      if (generation !== this.#generation) return this.#project;
      try {
        if (files.handle?.queryPermission && await files.handle.queryPermission(READ) !== 'granted') {
          fail('permission_denied', 'Read access to the folder is unavailable.');
        }
        const raw = await readManifest(files);
        let record = files === this.#files && raw === this.#manifestRecord?.raw ? this.#manifestRecord : null;
        if (!record) {
          const root = parseJson(raw, 'invalid_manifest', 'The project manifest');
          requireManifest(object(root) && Number.isSafeInteger(root.version), 'Missing version.');
          if (root.version !== 3) fail('unsupported_manifest', `Project manifest version ${root.version} is unavailable.`);
          if (this.#reviewTarget && root.project_id !== this.#reviewTarget.projectId) {
            if (restoring) return null;
            fail('project_mismatch', 'This folder does not match the project in the review link.');
          }
          record = await portableManifest(files, root);
          record.raw = raw;
        }
        const { manifest, manifestText, storage } = record;
        if (this.#reviewTarget && manifest.project_id !== this.#reviewTarget.projectId) {
          if (restoring) return null;
          fail('project_mismatch', 'This folder does not match the project in the review link.');
        }
        const same = sameLocation && sameProject(previous, files, manifest);
        const chosen = selectedSource ?? this.#linkedSource;
        const selected = chosen?.projectId === manifest.project_id && chosen.digest === manifest.source.identity.digest
          ? chosen.file : undefined;
        const prior = selectedSource && selected ? selectedSource
          : same && files === this.#files ? this.#verified : null;
        const source = await verifiedSource(files, manifest, storage, prior, selected);
        if (files.mode !== 'snapshot' && await readManifest(files) !== raw) {
          fail('document_changed', 'The project changed while it was being read.');
        }
        if (generation !== this.#generation) return this.#project;
        const lastRead = new Date();
        const addedRevisionIds = same && previous.manifest !== manifest
          ? Object.keys(manifest.revisions).filter((id) => !Object.hasOwn(previous.manifest.revisions, id))
          : [];
        this.#project = {
          key: same ? previous.key : `project-${++nextProjectKey}`,
          mode: files.mode,
          name: files.name,
          publication: { root: raw, objects: record.objects, gradeLuts: record.gradeLuts, repairPatches: record.repairPatches, relativeDepthMaps: record.relativeDepthMaps },
          manifest,
          manifestText,
          readerScope: files === this.#files ? previous?.readerScope : Symbol(),
          reader: projectReader(files, manifest, source),
          source: projectSource(source),
          lastRead,
          addedRevisionIds,
          previousHead: same ? previous.manifest.head : null,
        };
        this.#status = { state: 'ready', lastRead };
        this.#files = files;
        this.#manifestRecord = record;
        if (selectedSource && source.file === selectedSource.file) this.#linkedSource = selectedSource;
        this.#reconnectHandle = files.handle ?? null;
        this.#verified = source.file ? source : null;
        this.#publish();
        return this.#project;
      } catch (cause) {
        const error = accessError(cause, 'read_failed', 'Could not read the project.');
        if (generation !== this.#generation) return this.#project;
        const retryable = ['document_changed', 'document_not_found', 'invalid_manifest', 'read_failed'];
        if (files.mode !== 'snapshot' && attempt < 2 && retryable.includes(error.code)) {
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
    const handle = await recentFolder(this.#indexedDB, { projectId: target?.projectId });
    if (!handle || generation !== this.#generation) return this.#project;
    return this.#select(async (selected) => {
      const project = await this.#load(folderFiles(handle), selected, Boolean(target));
      if (project && selected === this.#generation && target) {
        void recentFolder(this.#indexedDB, { handle, projectId: target.projectId });
      }
      return project;
    });
  }

  async restoreManaged() {
    if (this.#files || this.#reviewTarget || this.#selecting) return this.#project;
    const generation = this.#generation;
    const recent = await managedRead(this.#indexedDB, MANAGED_RECENT).catch(() => null);
    if (!recent || generation !== this.#generation) return this.#project;
    return this.#select((selected) => this.#load(managedFiles(this.#indexedDB, recent.id, recent.name), selected));
  }

  async #writeManaged(name, root, files, expectedRoot, signal) {
    const { project_id: id, generation } = parseJson(root, 'invalid_manifest', 'The project manifest');
    requireManifest(digest(id) && Number.isSafeInteger(generation) && generation > 0, 'Invalid portable root.');
    const checkRoot = (value) => {
      if ((value ?? null) !== expectedRoot) {
        fail('document_changed', 'The project changed in another tab. Refresh the project and retry.');
      }
    };
    checkRoot(await managedRead(this.#indexedDB, [id, MANIFEST]));
    // Some WebKit storage hosts reject Blob values. Keep verified, immutable bytes and
    // stage each object independently so a large original need not be copied twice at once.
    for (const [path, file] of files) {
      if (path === MANIFEST) continue;
      signal?.throwIfAborted();
      const bytes = await file.arrayBuffer();
      await managedTransaction(this.#indexedDB, 'readwrite', (store) => store.put(bytes, [id, path]), signal);
    }
    await managedTransaction(this.#indexedDB, 'readwrite', (store, run) => {
      const request = store.get([id, MANIFEST]);
      request.onsuccess = () => run(() => {
        checkRoot(request.result);
        store.put(root, [id, MANIFEST]);
        store.put({ id, name }, MANAGED_RECENT);
      });
    }, signal);
    const location = this.#files?.projectId === id ? this.#files : managedFiles(this.#indexedDB, id, name);
    return this.#select((selected) => this.#load(location, selected));
  }

  async commitManaged(name, publication, { source, coverage, project, signal } = {}) {
    signal?.throwIfAborted();
    if (project && (this.#project?.key !== project.key || project.mode !== 'managed')) {
      fail('document_changed', 'The editable project is no longer open.');
    }
    const { root, objects, grade_luts: gradeLuts = {}, repair_patches: repairPatches = {},
      relative_depth_maps: relativeDepthMaps = {} } = publication;
    const current = project ? JSON.parse(project.publication.root) : null;
    const parsed = parseJson(root, 'invalid_manifest', 'The project manifest');
    requireManifest(parsed.generation === (current?.generation ?? 0) + 1
      && (!current || current.project_id === parsed.project_id), 'Unexpected publication generation.');
    const staged = new Map();
    for (const [id, raw] of Object.entries(objects)) {
      requireManifest(digest(id) && typeof raw === 'string', 'Invalid staged object.');
      staged.set(objectPath(id), new Blob([raw]));
    }
    const stagedReader = { get: async (path) => staged.get(path) ?? null };
    const record = await portableManifest(stagedReader, parsed);
    const sourceId = record.manifest.source.identity.digest;
    if (source) {
      await readSourceFile(source, sourceId);
      staged.set(objectPath(sourceId), source);
    } else if (!current) fail('source_unavailable', 'The new project must include the original photograph.');
    for (const item of Array.isArray(coverage) ? coverage : coverage ? [coverage] : []) {
      const raster = Object.values(record.manifest.masks).find(({ kind }) => kind.type === 'raster' && kind.digest === item.digest);
      requireManifest(raster && item.bytes.byteLength === raster.kind.width * raster.kind.height, 'Invalid staged coverage.');
      if (await sha256(item.bytes) !== item.digest) fail('blob_digest_mismatch', 'The new raster coverage is damaged.');
      staged.set(objectPath(item.digest), new Blob([item.bytes]));
    }
    for (const id of record.gradeLuts) {
      if (project?.publication.gradeLuts.includes(id)) continue;
      const encoded = gradeLuts[id];
      requireManifest(typeof encoded === 'string' && encoded.length === Math.ceil(GRADE_LUT_BYTES / 3) * 4,
        'The staged grade LUT is missing or truncated.');
      const bytes = Uint8Array.fromBase64?.(encoded) ?? Uint8Array.from(atob(encoded), (byte) => byte.charCodeAt(0));
      requireManifest(bytes.byteLength === GRADE_LUT_BYTES && await sha256(bytes) === id, 'The staged grade LUT is damaged.');
      staged.set(objectPath(id), new Blob([bytes]));
    }
    for (const [id, length] of Object.entries(record.repairPatches)) {
      if (project?.publication.repairPatches?.[id] === length) continue;
      const encoded = repairPatches[id];
      requireManifest(typeof encoded === 'string' && encoded.length === Math.ceil(length / 3) * 4,
        'The staged repair patch is missing or truncated.');
      const bytes = Uint8Array.fromBase64?.(encoded) ?? Uint8Array.from(atob(encoded), (byte) => byte.charCodeAt(0));
      requireManifest(bytes.byteLength === length && await sha256(bytes) === id, 'The staged repair patch is damaged.');
      staged.set(objectPath(id), new Blob([bytes]));
    }
    for (const [id, length] of Object.entries(record.relativeDepthMaps)) {
      if (project?.publication.relativeDepthMaps?.[id] === length) continue;
      const encoded = relativeDepthMaps[id];
      requireManifest(typeof encoded === 'string' && encoded.length === Math.ceil(length / 3) * 4,
        'The staged relative depth map is missing or truncated.');
      const bytes = Uint8Array.fromBase64?.(encoded) ?? Uint8Array.from(atob(encoded), (byte) => byte.charCodeAt(0));
      requireManifest(bytes.byteLength === length && await sha256(bytes) === id, 'The staged relative depth map is damaged.');
      staged.set(objectPath(id), new Blob([bytes]));
    }
    // Immutable objects from the pinned publication already survived a verified read.
    if (project) for (const id of project.publication.objects.keys()) staged.delete(objectPath(id));
    for (const { kind } of Object.values(record.manifest.masks)) {
      if (kind.type === 'raster' && !staged.has(objectPath(kind.digest))
          && !Object.values(project?.manifest.masks ?? {}).some(({ kind: prior }) => prior.type === 'raster' && prior.digest === kind.digest)) {
        fail('blob_missing', `Dependency blob ${kind.digest} is missing from the publication.`);
      }
    }
    if (project && this.#project?.key !== project.key) fail('document_changed', 'The editable project is no longer open.');
    return this.#writeManaged(name, root, staged, project?.publication.root ?? null, signal);
  }

  async makeEditable({ signal } = {}) {
    const project = this.#project;
    if (!project || project.mode === 'managed') return project;
    const staged = await this.portableEntries();
    signal?.throwIfAborted();
    if (project !== this.#project) fail('document_changed', 'The project changed while it was being copied.');
    const id = project.manifest.project_id;
    const existing = await managedRead(this.#indexedDB, [id, MANIFEST]);
    if (existing != null && existing !== project.publication.root) {
      fail('document_changed', 'A different version of this project is already stored in this browser.');
    }
    return this.#writeManaged(project.name, project.publication.root, staged, existing ?? null, signal);
  }

  async importArchive(name, entries) {
    const files = { name, mode: 'snapshot', get: async (path) => entries.get(path) ?? null };
    return this.#select((generation) => this.#load(files, generation));
  }

  async portableEntries() {
    if (!this.#manifestRecord || !this.#files) fail('document_not_found', 'Open a project first.');
    return snapshotEntries(this.#files, this.#manifestRecord, this.#verified);
  }

  async exportToFolder(name, { signal } = {}) {
    if (!this.#pickDirectory) fail('folder_unsupported', 'Export a project archive in this browser.');
    if (typeof name !== 'string' || pathParts(name)?.length !== 1 || !name.endsWith('.quanta')) {
      fail('invalid_destination', 'The destination must name a .quanta folder.');
    }
    const project = this.#project;
    if (!project || !this.#manifestRecord || !this.#files) fail('document_not_found', 'Open a project first.');
    const files = this.#files;
    const record = this.#manifestRecord;
    const verified = this.#verified;
    try {
      signal?.throwIfAborted();
      const parent = await this.#pickDirectory(WRITE);
      await checkFolderWriteAccess(parent);
      signal?.throwIfAborted();
      const entries = await snapshotEntries(files, record, verified);
      if (this.#project?.key !== project.key) fail('document_changed', 'The open project changed during export.');
      const publish = async () => {
        signal?.throwIfAborted();
        const directory = await parent.getDirectoryHandle(name, { create: true });
        if ((await existingFile(directory, MANIFEST))?.size) {
          fail('destination_conflict', 'A project already exists at the destination. Choose a different folder.');
        }
        for (const [path, contents] of entries) {
          if (path !== MANIFEST) await stageFolderFile(directory, path, contents, signal);
        }
        await stageFolderFile(directory, MANIFEST, entries.get(MANIFEST), signal);
      };
      if (globalThis.navigator?.locks) await navigator.locks.request(`quanta-project-export-${name}`, { signal }, publish);
      else await publish();
      return { name, head: record.manifest.head };
    } catch (error) {
      throw folderWriteError(error);
    }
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

  async chooseLinkedSource(file) {
    const project = this.#project;
    const files = this.#files;
    if (!project?.source.linked) return project;
    return this.#select(async (generation) => {
      const selected = { projectId: project.manifest.project_id, digest: project.manifest.source.identity.digest, file };
      await readSourceFile(file, selected.digest);
      if (generation !== this.#generation) return this.#project;
      return this.#load(files, generation, false, selected);
    });
  }

  async submitReviewFeedback(project, feedback) {
    const handle = this.#files?.handle;
    const { project_id: projectId, reviews } = project.manifest;
    const id = feedback.review_id;
    if (!handle || this.#project?.key !== project.key || !Object.hasOwn(reviews, id)) {
      fail('review_unavailable', 'Open the linked project folder to submit feedback.');
    }
    validateReviewFeedback(feedback, projectId, reviews[id]);
    const payload = `${JSON.stringify(feedback, null, 2)}\n`;
    if (utf8.encode(payload).length > MAX_FEEDBACK_BYTES) fail('invalid_feedback', 'The feedback file is too large.');
    try {
      if (handle.requestPermission && await handle.requestPermission(WRITE) !== 'granted') {
        fail('feedback_permission', 'Allow write access to the project folder to submit feedback.');
      }
      const commit = async () => {
        if (this.#files?.handle !== handle || this.#project?.key !== project.key) {
          fail('review_unavailable', 'The open project changed. Reopen the linked project to submit feedback.');
        }
        const root = parseJson(await readManifest(this.#files), 'invalid_manifest', 'The project manifest');
        if (root.project_id !== projectId) fail('project_mismatch', 'This folder no longer contains the linked project.');
        const directory = await handle.getDirectoryHandle('review', { create: true });
        const file = await directory.getFileHandle(feedbackPath(id).split('/').at(-1), { create: true });
        const writer = await file.createWritable({ mode: 'exclusive' });
        try {
          if ((await file.getFile()).size) fail('feedback_exists', 'Feedback has already been submitted for this review.');
          await writer.write(payload);
          await writer.close();
        } catch (error) {
          await writer.abort().catch(() => {});
          throw error;
        }
      };
      if (globalThis.navigator?.locks) await navigator.locks.request(`quanta-feedback-${projectId}-${id}`, commit);
      else await commit();
      return feedback;
    } catch (error) {
      if (error?.name === 'NotAllowedError' || error?.name === 'SecurityError') {
        fail('feedback_permission', 'Allow write access to the project folder to submit feedback.', error);
      }
      throw accessError(error, 'feedback_write_failed', 'Could not save feedback to the project folder. Try submitting again.');
    }
  }

  refresh() {
    if (!this.#files || this.#files.mode === 'snapshot' || this.#selecting
      || (this.#reviewTarget && this.#project.manifest.project_id !== this.#reviewTarget.projectId)
      || (this.#files.mode === 'live' && this.#reconnectHandle !== this.#files.handle)) return Promise.resolve(this.#project);
    if (this.#refreshing?.generation === this.#generation) return this.#refreshing.promise;
    const run = { generation: this.#generation };
    run.promise = this.#load(this.#files, run.generation).finally(() => {
      if (this.#refreshing === run) this.#refreshing = null;
    });
    this.#refreshing = run;
    return run.promise;
  }
}
