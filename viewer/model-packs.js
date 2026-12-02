import { ProjectAccessError, sha256 } from './storage.js';
import { readModelPackArchive } from './project-archive.js';

// The viewer document is one level below the site root. Worker chunks live at the root.
const siteRoot = typeof document === 'undefined' ? import.meta.url : new URL('../', document.baseURI);
export const modelDirectory = new URL('./models/', siteRoot);
const registryUrl = new URL('runtime.json', modelDirectory);
const DATABASE = 'quanta-models';
const STORE = 'packs';
const MAX_MANIFEST_BYTES = 128 * 1024;
const MAX_PACK_BYTES = 256 * 1024 * 1024;
let registryPromise;

function requirePack(condition, code, message) {
  if (!condition) throw new ProjectAccessError(code, message);
}

export function modelRegistry() {
  registryPromise ??= fetch(registryUrl).then(async (response) => {
    requirePack(response.ok, 'model_unavailable', 'The local browser model registry is unavailable.');
    return response.json();
  }).catch((error) => {
    registryPromise = undefined;
    throw error;
  });
  return registryPromise;
}

function transact(mode, run) {
  requirePack(globalThis.indexedDB, 'storage_unavailable', 'Local model storage is unavailable.');
  return new Promise((resolve, reject) => {
    const fail = (error) => reject(new ProjectAccessError(error?.name === 'QuotaExceededError' ? 'storage_quota' : 'storage_unavailable',
      error?.message ?? 'Local model storage is unavailable.', { cause: error }));
    const request = indexedDB.open(DATABASE, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    request.onerror = () => fail(request.error);
    request.onsuccess = () => {
      const db = request.result;
      try {
        const tx = db.transaction(STORE, mode, { durability: 'strict' });
        tx.onabort = () => { db.close(); fail(tx.error); };
        const result = run(tx.objectStore(STORE));
        tx.oncomplete = () => { db.close(); resolve(result?.result); };
      } catch (error) {
        db.close();
        fail(error);
      }
    };
  });
}

export async function installModelFiles(files) {
  const [first] = files;
  const contents = files.length === 1 && /\.zip$/iu.test(first.name)
    ? await readModelPackArchive(first, { maxBytes: MAX_PACK_BYTES }) : files;
  return installModelPack(contents.find(({ name }) => name === 'manifest.json'), contents);
}

export async function installModelPack(manifestFile, files) {
  const registry = await modelRegistry();
  requirePack(registry.runtime, 'model_unavailable', 'This viewer has no model runtime.');
  requirePack(manifestFile instanceof Blob && manifestFile.size > 0 && manifestFile.size <= MAX_MANIFEST_BYTES,
    'invalid_model_pack', 'Choose the model pack manifest.');
  const manifestDigest = await sha256(await manifestFile.arrayBuffer());
  const approved = registry.packs.find(({ digest }) => digest === manifestDigest);
  requirePack(approved, 'incompatible_model_pack', 'This viewer does not recognize the model pack manifest.');
  const manifest = approved.manifest;
  let total = 0;
  for (const asset of manifest.assets) {
    const matches = Array.from(files).filter(({ name }) => name === asset.name);
    requirePack(matches.length === 1 && matches[0] instanceof Blob && matches[0].size === asset.bytes,
      'model_asset_missing', `Select the complete pack, including ${asset.name}.`);
    const [file] = matches;
    total += file.size;
    requirePack(total <= MAX_PACK_BYTES, 'model_pack_limit', 'The model pack exceeds the browser byte limit.');
    const bytes = await file.arrayBuffer();
    requirePack(await sha256(bytes) === asset.sha256,
      'model_digest_mismatch', `Model asset ${asset.name} is damaged.`);
    await transact('readwrite', (store) => store.put(bytes, ['asset', asset.sha256]));
  }
  await transact('readwrite', (store) => store.put({ digest: manifestDigest }, manifest.id));
  return { id: manifest.id, revision: manifest.revision, digest: manifestDigest, bytes: total };
}

export async function modelPackStatus() {
  const { packs } = await modelRegistry();
  return Promise.all(packs.map(async ({ manifest, digest, download_url: downloadUrl }) => {
    const installed = await transact('readonly', (store) => store.get(manifest.id)).catch(() => null);
    const status = installed ? (installed.digest === digest ? 'installed' : 'incompatible')
      : downloadUrl ? 'downloadable' : 'missing';
    return { id: manifest.id, revision: manifest.revision, status, digest,
      bytes: manifest.assets.reduce((size, asset) => size + asset.bytes, 0),
      ...(downloadUrl && { download_url: downloadUrl }) };
  }));
}

export async function readModelGraph(id, name) {
  const { runtime, packs } = await modelRegistry();
  requirePack(runtime, 'model_unavailable', 'This viewer has no model runtime.');
  const approved = packs.find(({ manifest }) => manifest.id === id);
  const asset = approved?.manifest.assets.find((asset) => asset.name === name && asset.kind === 'onnx');
  requirePack(asset, 'model_unavailable', 'The requested graph is unavailable in this viewer.');
  const installed = await transact('readonly', (store) => store.get(id));
  requirePack(installed?.digest === approved.digest, 'model_unavailable', 'Install the compatible model pack first.');
  const stored = await transact('readonly', (store) => store.get(['asset', asset.sha256]));
  const buffer = stored instanceof Blob ? await stored.arrayBuffer() : stored;
  requirePack(buffer instanceof ArrayBuffer && buffer.byteLength === asset.bytes,
    'model_digest_mismatch', `Model asset ${name} is damaged.`);
  const bytes = new Uint8Array(buffer);
  requirePack(await sha256(bytes) === asset.sha256, 'model_digest_mismatch', `Model asset ${name} is damaged.`);
  return { bytes, asset, pack: approved.manifest, runtime };
}
