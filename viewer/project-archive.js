import { ProjectAccessError } from './storage.js';

const MAX_ARCHIVE_BYTES = 512 * 1024 * 1024;
const MAX_DIRECTORY_BYTES = 16 * 1024 * 1024;
const MAX_ENTRIES = 65_535;
const END = 22;
const CENTRAL = 46;
const LOCAL = 30;
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true });
const CONTENT = /^(?:manifest\.json|objects\/sha256\/[0-9a-f]{2}\/[0-9a-f]{2}\/[0-9a-f]{64})$/u;
const crcTable = Uint32Array.from({ length: 256 }, (_, value) => {
  for (let bit = 0; bit < 8; bit++) value = (value >>> 1) ^ (value & 1 ? 0xedb88320 : 0);
  return value;
});

function requireArchive(condition, message) {
  if (!condition) throw new ProjectAccessError('invalid_snapshot', message);
}

async function crc32(blob, signal) {
  let crc = 0xffffffff;
  const stream = blob.stream().getReader();
  try {
    for (;;) {
      signal?.throwIfAborted();
      const { value, done } = await stream.read();
      if (done) return (crc ^ 0xffffffff) >>> 0;
      for (const byte of value) crc = (crc >>> 8) ^ crcTable[(crc ^ byte) & 255];
    }
  } finally {
    await stream.cancel();
    stream.releaseLock();
  }
}

function header(length, signature) {
  const view = new DataView(new ArrayBuffer(length));
  view.setUint32(0, signature, true);
  return view;
}

export function projectFolderName(name) {
  const label = name.replace(/\.quanta$/iu, '').replace(/[^a-z0-9._-]/giu, '-').replace(/^\.+/u, '').slice(0, 80);
  return `${label || 'photo'}.quanta`;
}

export async function writeProjectArchive(name, entries, { signal } = {}) {
  requireArchive(entries.size > 0 && entries.size <= MAX_ENTRIES, 'The snapshot has too many files.');
  const parts = [];
  const directory = [];
  let offset = 0;
  let directorySize = 0;
  const folder = projectFolderName(name);
  for (const [path, blob] of entries) {
    requireArchive(CONTENT.test(path), 'The snapshot contains an invalid file path.');
    const filename = encoder.encode(`${folder}/${path}`);
    const crc = await crc32(blob, signal);
    const local = header(LOCAL, 0x04034b50);
    const central = header(CENTRAL, 0x02014b50);
    for (const [view, shift] of [[local, 0], [central, 2]]) {
      view.setUint16(4 + shift, 20, true);
      view.setUint16(12 + shift, 33, true); // DOS date 1980-01-01.
      view.setUint32(14 + shift, crc, true);
      view.setUint32(18 + shift, blob.size, true);
      view.setUint32(22 + shift, blob.size, true);
      view.setUint16(26 + shift, filename.byteLength, true);
    }
    central.setUint16(4, 20, true);
    central.setUint32(42, offset, true);
    parts.push(local.buffer, filename, blob);
    directory.push(central.buffer, filename);
    offset += LOCAL + filename.byteLength + blob.size;
    directorySize += CENTRAL + filename.byteLength;
    requireArchive(offset + directorySize + END <= MAX_ARCHIVE_BYTES, 'The project exceeds the 512 MiB snapshot limit.');
  }
  const end = header(END, 0x06054b50);
  end.setUint16(8, entries.size, true);
  end.setUint16(10, entries.size, true);
  end.setUint32(12, directorySize, true);
  end.setUint32(16, offset, true);
  return { name: `${folder}.zip`, blob: new Blob([...parts, ...directory, end.buffer], { type: 'application/zip' }) };
}

async function sliceView(file, start, length) {
  return new DataView(await file.slice(start, start + length).arrayBuffer());
}

function fileName(view, start, size) {
  return decoder.decode(new Uint8Array(view.buffer, view.byteOffset + start, size));
}

async function readStoredEntries(file, { signal, validate, pathFor, maxBytes, maxEntries }) {
  validate(file.size >= END && file.size <= maxBytes, 'The archive is outside the browser archive limits.');
  const endAt = file.size - END;
  const end = await sliceView(file, endAt, END);
  const count = end.getUint16(10, true);
  const length = end.getUint32(12, true);
  const start = end.getUint32(16, true);
  validate(end.getUint32(0, true) === 0x06054b50 && end.getUint32(4, true) === 0
    && count > 0 && count <= maxEntries && count === end.getUint16(8, true) && length <= MAX_DIRECTORY_BYTES
    && start + length === endAt && end.getUint16(20, true) === 0,
  'Select a ZIP file supplied by Quanta.');
  const central = await sliceView(file, start, length);
  const entries = new Map();
  let nextHeader = 0;
  let offset = 0;
  for (let i = 0; i < count; i++) {
    signal?.throwIfAborted();
    validate(offset + CENTRAL <= length && central.getUint32(offset, true) === 0x02014b50,
      'The archive directory is incomplete.');
    const flags = central.getUint16(offset + 8, true);
    const method = central.getUint16(offset + 10, true);
    const crc = central.getUint32(offset + 16, true);
    const size = central.getUint32(offset + 24, true);
    const nameSize = central.getUint16(offset + 28, true);
    const localAt = central.getUint32(offset + 42, true);
    validate(flags === 0 && method === 0 && size === central.getUint32(offset + 20, true)
      && central.getUint16(offset + 30, true) === 0 && central.getUint32(offset + 32, true) === 0
      && offset + CENTRAL + nameSize <= length && localAt === nextHeader,
    'The archive contains an unsupported ZIP entry.');
    const name = fileName(central, offset + CENTRAL, nameSize);
    const path = pathFor(name);
    validate(path && !entries.has(path), 'The archive contains an invalid or repeated file path.');
    const dataAt = localAt + LOCAL + nameSize;
    nextHeader = dataAt + size;
    validate(nextHeader <= start, 'Archive file contents are incomplete.');
    const local = await sliceView(file, localAt, LOCAL + nameSize);
    validate(local.getUint32(0, true) === 0x04034b50 && local.getUint32(6, true) === 0
      && local.getUint32(14, true) === crc && local.getUint32(18, true) === size
      && local.getUint32(22, true) === size && local.getUint16(26, true) === nameSize
      && local.getUint16(28, true) === 0 && fileName(local, LOCAL, nameSize) === name,
    'The archive directory differs from its file contents.');
    const content = file.slice(dataAt, nextHeader);
    validate(await crc32(content, signal) === crc, `The archive entry ${path} is damaged.`);
    entries.set(path, new File([content], path.split('/').at(-1), { lastModified: 0 }));
    offset += CENTRAL + nameSize;
  }
  validate(entries.has('manifest.json') && offset === length && nextHeader === start,
    'The archive is missing its manifest or contains unexpected data.');
  return entries;
}

export async function readProjectArchive(file, { signal } = {}) {
  let folder;
  const pathFor = (name) => {
    const split = name.indexOf('/');
    if (split < 1) return null;
    const dirname = name.slice(0, split);
    const path = name.slice(split + 1);
    if (dirname !== projectFolderName(dirname) || !CONTENT.test(path)) return null;
    folder ??= dirname;
    return dirname === folder ? path : null;
  };
  const entries = await readStoredEntries(file, {
    signal, validate: requireArchive, pathFor, maxBytes: MAX_ARCHIVE_BYTES, maxEntries: MAX_ENTRIES,
  });
  return { name: folder, entries };
}

export async function readModelPackArchive(file, { maxBytes }) {
  const validate = (condition, message) => {
    if (!condition) throw new ProjectAccessError('invalid_model_pack', message);
  };
  return [...(await readStoredEntries(file, {
    validate, maxBytes, maxEntries: 128,
    pathFor: (name) => /^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/u.test(name) ? name : null,
  })).values()];
}
