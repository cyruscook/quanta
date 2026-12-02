import { ProjectAccessError, sha256 } from './storage.js';
import { projectFolderName, readProjectArchive, writeProjectArchive } from './project-archive.js';
import { modelPackStatus } from './model-packs.js';

const COMMAND_VERSION = 3;
const MAX_SOURCE_BYTES = 128 * 1024 * 1024;
const MAX_PENDING = 16;
const SHA256 = /^[0-9a-f]{64}$/;
const commands = new Set(['open', 'describe', 'discover', 'render', 'segment', 'grade', 'depth', 'mask', 'style', 'style-preview', 'learned-denoise', 'generative-repair', 'apply', 'save', 'export', 'backup']);
const exportFields = new Set([
  'document', 'revision', 'destination', 'profile', 'quality', 'format', 'bit_depth', 'jpeg_quality',
  'replace', 'alpha_handling', 'compression', 'metadata',
]);
const exportMime = { jpeg: 'image/jpeg', png: 'image/png', tiff: 'image/tiff' };

function requireCommand(condition, code, message, field) {
  if (condition) return;
  const error = new ProjectAccessError(code, message);
  if (field) error.field = field;
  throw error;
}

function filesOnly(files, allowed) {
  requireCommand(Object.keys(files).every((key) => allowed.includes(key)), 'invalid_request', 'Unexpected file attachment.', 'files');
}

function newProjectId() {
  return Array.from(crypto.getRandomValues(new Uint8Array(32)), (part) => part.toString(16).padStart(2, '0')).join('');
}

function serializeError(error) {
  const { name, code, message, field, details, retryable, node_id } = error;
  return { code: code ?? (name === 'AbortError' ? 'cancelled' : 'browser_error'), message, field, details, retryable, node_id };
}

async function reportModelPacks(result) {
  const packs = await modelPackStatus().catch(() => []);
  if (packs.length) result.model_packs = packs.map(({ id, revision, status, bytes }) => ({
    id, revision, status, bytes, reason: {
      missing: 'Install the matching local model pack.',
      downloadable: 'Download the release model pack, then install its local files.',
      incompatible: 'Install the model pack matching this viewer release.',
    }[status] ?? null,
  }));
}

export function downloadFile(name, blob) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  document.body.append(link);
  try {
    link.click();
  } finally {
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  }
}

export function createAuthoring({ storage, renderer, enabled }) {
  function checkDocument(project, request) {
    requireCommand(project, 'document_not_found', 'Open a project first.', 'document');
    requireCommand(request.document === project.manifest.project_id, 'document_changed', 'The request belongs to a different local project.', 'document');
  }

  async function open(request, source, signal) {
    const projectId = newProjectId();
    requireCommand(typeof request.document === 'string' && request.document.length > 0 && request.document.length <= 1024,
      'invalid_request', 'Give the new project a name.', 'document');
    requireCommand(typeof request.source === 'string' && request.source.length > 0 && source instanceof Blob,
      'source_unavailable', 'Attach the original photograph as files.source.', 'source');
    requireCommand(source.size > 0 && source.size <= MAX_SOURCE_BYTES,
      'source_size_limit', 'The original photograph must be between 1 byte and 128 MiB.', 'source');
    const sourceBytes = await source.arrayBuffer();
    signal?.throwIfAborted();
    const { result, publication } = await renderer.browserCommand('open', { ...request, document: projectId }, {
      projectId, sourceBytes, signal,
    });
    const name = projectFolderName(request.document);
    await storage.commitManaged(name, publication, { source, signal });
    await reportModelPacks(result);
    return { result };
  }

  async function run(command, request, { files = {}, signal, onProgress } = {}) {
    signal?.throwIfAborted();
    requireCommand(enabled(), 'document_unavailable', 'Exit linked review to edit projects.');
    requireCommand(commands.has(command), 'unsupported_command', 'This browser command is unavailable.', 'command');
    requireCommand(request && typeof request === 'object' && !Array.isArray(request), 'invalid_request', 'Provide a JSON request.', 'request');
    requireCommand(files && typeof files === 'object' && !Array.isArray(files), 'invalid_request', 'Invalid file attachments.', 'files');
    filesOnly(files, command === 'open' ? ['source'] : ['style', 'style-preview'].includes(command) ? ['reference'] : []);
    if (command === 'open' && files.source != null) return open(request, files.source, signal);
    let project = storage.project;
    if (project?.mode === 'managed') project = await storage.refresh();
    signal?.throwIfAborted();
    if (command !== 'discover' || request.document != null) checkDocument(project, request);
    const editable = ['render', 'segment', 'grade', 'depth', 'mask', 'style', 'style-preview', 'learned-denoise', 'generative-repair', 'apply', 'save'].includes(command);
    requireCommand(!editable || project.mode === 'managed', 'read_only_project', 'Make an editable copy before changing this project.', 'document');
    if (command === 'open') {
      requireCommand(request.source == null && request.relink !== true, 'invalid_request', 'The managed original is fixed when the project is created.', 'source');
      requireCommand(request.plane == null || request.plane === project.manifest.source.identity.plane,
        'invalid_request', 'The source plane is fixed when the project is created.', 'plane');
      requireCommand(request.interpretation == null || request.interpretation === project.manifest.source.interpretation_override,
        'invalid_request', 'The source interpretation is fixed when the project is created.', 'interpretation');
      const { result } = await renderer.browserCommand('describe', { document: request.document }, { project, signal });
      await reportModelPacks(result);
      return { result };
    }
    if (command === 'backup') {
      requireCommand(typeof request.destination === 'string' && request.destination.length > 0,
        'invalid_destination', 'Name the snapshot destination.', 'destination');
      requireCommand(Object.keys(request).every((key) => ['document', 'destination', 'bundle_source', 'review_revisions'].includes(key))
        && (request.review_revisions == null || Array.isArray(request.review_revisions) && request.review_revisions.length === 0),
      'invalid_request', 'Browser snapshots include editable project data only.', 'review_revisions');
      const entries = await storage.portableEntries();
      const archive = await writeProjectArchive(project.name, entries, { signal });
      return {
        result: { document: request.destination, manifest_version: project.manifest.version,
          head: project.manifest.head, source_mode: 'managed' },
        files: { project: new File([archive.blob], archive.name, { type: archive.blob.type }) },
      };
    }
    if (command === 'export') {
      const { document, revision, destination, profile = 'srgb', quality, ...encoding } = request;
      requireCommand(Object.keys(request).every((key) => exportFields.has(key)) && (quality == null || quality === 'exact'),
        'invalid_request', 'Browser exports use the full revision grid.', 'settings');
      requireCommand(typeof destination === 'string' && destination.length > 0 && destination.length <= 1024
        && !/[\\/\x00-\x1f]/u.test(destination) && !['.', '..'].includes(destination),
      'invalid_destination', 'Choose a download filename.', 'destination');
      const encoded = await renderer.exportImage(revision, { profile, encoding }, { signal });
      const { frame } = encoded.receipt;
      const format = encoding.format ?? 'png';
      return {
        result: { ...encoded.receipt, document, revision, destination, width: frame.width, height: frame.height,
          digest: await sha256(encoded.bytes), format, bit_depth: encoding.bit_depth ?? 8 },
        files: { image: new File([encoded.bytes], destination, { type: exportMime[format] }) },
      };
    }
    let referenceBytes;
    if (['style', 'style-preview'].includes(command)) {
      const reference = files.reference;
      requireCommand(reference instanceof Blob && reference.size > 0 && typeof request.reference === 'string'
        && request.reference.length > 0, 'source_unavailable', 'Attach a local reference image as files.reference.', 'reference');
      requireCommand(reference.size <= 32 * 1024 * 1024, 'source_size_limit', 'The style reference exceeds the 32 MiB input limit.', 'reference');
      referenceBytes = await reference.arrayBuffer();
      signal?.throwIfAborted();
    }
    const options = { project: command === 'discover' && request.document == null ? null : project,
      signal, onProgress, referenceBytes };
    for (let attempt = 0; ; attempt++) {
      const { result, publication, coverage_digest: digest, raster_files: rasters, bytes, pixelBytes, previewBytes } =
        await renderer.browserCommand(command, request, options);
      try {
        if (publication) {
          let offset = 0;
          const coverage = digest == null ? Object.entries(rasters ?? {}).map(([id, length]) => {
            requireCommand(SHA256.test(id) && Number.isSafeInteger(length) && length > 0
              && bytes && offset + length <= bytes.byteLength, 'invalid_mask_data', 'The prepared mask coverage is invalid.');
            const item = { digest: id, bytes: bytes.subarray(offset, offset + length) };
            offset += length;
            return item;
          }) : [{ digest, bytes }];
          requireCommand(!rasters || offset === bytes?.byteLength, 'invalid_mask_data', 'The prepared mask coverage is truncated.');
          await storage.commitManaged(project.name, publication, { project: options.project, signal, coverage });
        }
        if (command === 'describe') await reportModelPacks(result);
        const artifacts = {};
        if (result.preview && previewBytes) {
          artifacts.preview = new File([previewBytes], `${result.preview.digest}.png`, { type: 'image/png' });
        }
        if (result.pixels && pixelBytes) {
          artifacts.pixels = new File([pixelBytes], `${result.pixels.digest}.${result.pixels.format}`, { type: 'application/octet-stream' });
        }
        return Object.keys(artifacts).length ? { result, files: artifacts } : { result };
      } catch (error) {
        if (error.code !== 'document_changed' || attempt >= 1) throw error;
        project = await storage.refresh();
        checkDocument(project, request);
        options.project = project;
      }
    }
  }

  function connect() {
    const { port1, port2 } = new MessageChannel();
    const pending = new Map();
    let projectId = storage.project?.manifest.project_id;
    port1.onmessage = async ({ data }) => {
      if (!data || !['string', 'number'].includes(typeof data.id)) return;
      const { id } = data;
      if (data.type === 'cancel') {
        pending.get(id)?.abort();
        return;
      }
      if (data.type === 'close') {
        for (const controller of pending.values()) controller.abort();
        port1.close();
        return;
      }
      try {
        requireCommand(data.version === COMMAND_VERSION, 'unsupported_command_version', 'Use browser command contract version 3.', 'version');
        requireCommand(!pending.has(id) && pending.size < MAX_PENDING, 'invalid_request', 'Use a unique request ID and wait for pending requests.', 'id');
        const isNew = data.command === 'open' && data.files?.source != null;
        requireCommand(!isNew || !projectId && !pending.size, 'document_changed', 'This command port belongs to a local project.', 'document');
        requireCommand(!projectId || projectId === storage.project?.manifest.project_id,
          'document_changed', 'The command port’s project is no longer open.', 'document');
        requireCommand(projectId || isNew || data.command === 'discover' && data.request?.document == null,
          'document_not_found', 'Open a project before using this command port.', 'document');
        const controller = new AbortController();
        pending.set(id, controller);
        port1.postMessage({ id, type: 'progress', phase: 'running' });
        try {
          const reply = await run(data.command, data.request, { files: data.files, signal: controller.signal,
            onProgress: (progress) => port1.postMessage({ id, type: 'progress', ...progress }),
          });
          if (isNew) projectId = reply.result.document;
          port1.postMessage({ id, type: 'result', ...reply });
        } finally {
          pending.delete(id);
        }
      } catch (error) {
        port1.postMessage({ id, type: 'error', error: serializeError(error) });
      }
    };
    return port2;
  }

  return {
    run,
    connect,
    async importArchive(file) {
      const { name, entries } = await readProjectArchive(file);
      return storage.importArchive(name, entries);
    },
  };
}
