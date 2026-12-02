const MAX_SOURCE_BYTES = 128 * 1024 * 1024;
const MAX_BLOB_BYTES = 24_000_000;
const MAX_FRAME_PIXELS = 4_000_000;
const MAX_FRAME_EDGE = 4096;
const MAX_CACHE_BYTES = 48 * 1024 * 1024;
const MAX_CACHE_FRAMES = 128;
const MAX_DEPENDENCIES_PER_RENDER = 128;
const MAX_DEPENDENCY_BATCH_BYTES = 48 * 1024 * 1024;
const EXPORT_WORKER_RECYCLE_BYTES = 512 * 1024 * 1024;
const SHA256 = /^[0-9a-f]{64}$/;
const USE_NATIVE_FOR = new Set([
  'unsupported_dimensions', 'renderer_unavailable', 'unsupported_renderer', 'unsupported_renderer_version',
  'unsupported_source', 'unsupported_plane', 'unsupported_format', 'unsupported_codec',
  'decoder_unavailable', 'decoder_mismatch', 'decode_failed',
  'viewer_memory_limit', 'viewer_output_limit', 'dependency_size_limit', 'source_size_limit',
  'source_unavailable', 'source_missing', 'source_mismatch', 'source_digest_mismatch', 'missing_source',
  'missing_dependency', 'blob_missing', 'blob_digest_mismatch', 'wasm_unavailable', 'wasm_runtime', 'worker_unavailable',
  'worker_crashed', 'render_timeout', 'permission_denied',
]);

function renderError(code, message, details) {
  return Object.assign(new Error(message), { code, details });
}

function abortError() {
  return new DOMException('The image request was cancelled.', 'AbortError');
}

function normalizeSettings(input) {
  const { long_edge, width, height, overlay, coverage } = input;
  const settings = {};
  for (const [field, value] of Object.entries({ long_edge, width, height })) {
    if (value == null) continue;
    if (!Number.isSafeInteger(value) || value < 1 || value > 0xffff_ffff) {
      throw renderError('invalid_parameter', 'Preview dimensions must be positive integers.', { field });
    }
    settings[field] = value;
  }
  if (long_edge != null && (width != null || height != null)) {
    throw renderError('invalid_parameter', 'Choose a long edge or exact dimensions for the preview.');
  }
  if (overlay != null && coverage != null) {
    throw renderError('invalid_parameter', 'Choose one mask visualization for the preview.');
  }
  for (const [field, value] of Object.entries({ overlay, coverage })) {
    if (value == null) continue;
    if (!SHA256.test(value)) throw renderError('invalid_parameter', 'A full mask ID is required.', { field });
    settings[field] = value;
  }
  return settings;
}

function frameStillMatches(previous, next, collection) {
  const following = next[collection] ?? {};
  return Object.entries(previous[collection] ?? {}).every(([id, value]) => {
    if (!Object.hasOwn(following, id)) return false;
    const refreshed = following[id];
    if (collection === 'revisions' && value.label !== refreshed.label) {
      const { label: previousLabel, ...before } = value;
      const { label: currentLabel, ...after } = refreshed;
      return JSON.stringify(before) === JSON.stringify(after);
    }
    return JSON.stringify(value) === JSON.stringify(refreshed);
  });
}

function compatibleRefresh(previous, next) {
  if (previous === next) return true;
  if (!previous || !next || (previous.key ?? previous.reader) !== (next.key ?? next.reader)
      || previous.readerScope !== next.readerScope || previous.source.state !== next.source.state) return false;
  if (previous.manifestText === next.manifestText) return true;
  const left = previous.manifest;
  const right = next.manifest;
  return JSON.stringify(left.source.identity) === JSON.stringify(right.source.identity)
    && left.source.interpretation_override === right.source.interpretation_override
    && ['revisions', 'masks', 'frames'].every((collection) => frameStillMatches(left, right, collection));
}

function validateInput(buffer, limit, code, message) {
  if (!(buffer instanceof ArrayBuffer) || !buffer.byteLength || buffer.byteLength > limit) {
    throw renderError(code, message);
  }
}

function base64(buffer) {
  const bytes = new Uint8Array(buffer);
  if (bytes.toBase64) return bytes.toBase64();
  let text = '';
  for (let index = 0; index < bytes.length; index += 0x8000) {
    text += String.fromCharCode(...bytes.subarray(index, index + 0x8000));
  }
  return btoa(text);
}

export class RenderClient {
  #project;
  #worker;
  #pending;
  #nextId = 0;
  #sourceOpen = false;
  #sourceError;
  #manifestText;
  #jobs = new Map();
  #active;
  #cache = new Map();
  #cacheBytes = 0;

  setProject(project) {
    const previous = this.#project;
    if (previous === project) return;
    this.#project = project;
    if (compatibleRefresh(previous, project)) {
      // Native preview indexes can be replaced independently of the manifest.
      for (const [key, entry] of this.#cache) {
        if (entry.frame.source === 'native') this.#evict(key);
      }
      return;
    }
    this.#reset();
  }

  dispose() {
    this.setProject(null);
  }

  async render(revision, input = {}, { signal, priority = 'display', preferNativePreview = false } = {}) {
    if (signal?.aborted) throw abortError();
    const project = this.#projectFor(revision);
    const settings = normalizeSettings(input);
    const nativeFirst = Boolean(preferNativePreview && settings.long_edge && !settings.overlay && !settings.coverage);
    const key = JSON.stringify([revision, settings, nativeFirst]);
    const cached = this.#cache.get(key);
    if (cached) {
      this.#cache.delete(key);
      if (priority === 'display') cached.priority = 'display';
      this.#cache.set(key, cached);
      return cached.frame;
    }

    let job = this.#jobs.get(key);
    if (!job) {
      job = { type: 'render', key, project, revision, settings, priority, nativeFirst, waiters: new Set() };
      this.#jobs.set(key, job);
    } else if (priority === 'display') {
      job.priority = 'display';
    }
    return this.#wait(job, signal);
  }

  async exportImage(revision, { profile, encoding }, { signal } = {}) {
    if (signal?.aborted) throw abortError();
    const project = this.#projectFor(revision);
    const job = {
      type: 'export', key: Symbol(), project, revision, settings: { profile }, priority: 'export',
      requestJson: JSON.stringify({ revision, profile, encoding }), waiters: new Set(),
    };
    this.#jobs.set(job.key, job);
    return this.#wait(job, signal);
  }

  async exportDimensions(revision, { signal } = {}) {
    if (signal?.aborted) throw abortError();
    const project = this.#projectFor(revision);
    const job = { type: 'exportDimensions', key: Symbol(), project, revision, priority: 'export', waiters: new Set() };
    this.#jobs.set(job.key, job);
    return this.#wait(job, signal);
  }

  async browserCommand(command, request, { signal, project, projectId, sourceBytes, referenceBytes, onProgress } = {}) {
    if (signal?.aborted) throw abortError();
    const revision = request.revision;
    const usesRenderer = ['render', 'segment', 'grade', 'depth', 'style', 'style-preview', 'learned-denoise', 'generative-repair'].includes(command);
    if (usesRenderer && this.#projectFor(revision) !== project) throw abortError();
    const publication = project?.publication;
    const gradeLuts = {};
    for (const digest of publication?.gradeLuts ?? []) {
      signal?.throwIfAborted();
      const bytes = await project.reader.readBlob(digest);
      gradeLuts[digest] = base64(bytes);
    }
    const repairPatches = {};
    for (const digest of Object.keys(publication?.repairPatches ?? {})) {
      signal?.throwIfAborted();
      const bytes = await project.reader.readBlob(digest);
      repairPatches[digest] = base64(bytes);
    }
    const relativeDepthMaps = {};
    for (const digest of Object.keys(publication?.relativeDepthMaps ?? {})) {
      signal?.throwIfAborted();
      const bytes = await project.reader.readBlob(digest);
      relativeDepthMaps[digest] = base64(bytes);
    }
    const payload = {
      command,
      requestJson: JSON.stringify(request),
      root: publication?.root ?? '',
      objects: JSON.stringify({ metadata: Object.fromEntries(publication?.objects ?? []), grade_luts: gradeLuts, repair_patches: repairPatches, relative_depth_maps: relativeDepthMaps }),
      projectId,
      sourceBytes,
      referenceBytes,
    };
    const job = {
      type: 'browserCommand', key: Symbol(), project, revision, priority: 'command',
      payload, usesRenderer, onProgress, waiters: new Set(),
    };
    this.#jobs.set(job.key, job);
    return this.#wait(job, signal);
  }

  #projectFor(revision) {
    const project = this.#project;
    if (!project || !SHA256.test(revision) || !Object.hasOwn(project.manifest.revisions, revision)) {
      throw renderError('revision_not_found', 'This revision is not retained in the open project.');
    }
    return project;
  }

  #wait(job, signal) {
    return new Promise((resolve, reject) => {
      const waiter = { resolve, reject, signal };
      waiter.abort = () => {
        job.waiters.delete(waiter);
        const error = abortError();
        reject(error);
        if (job.waiters.size) return;
        if (this.#active === job) {
          if (job.type === 'render') return;
          if (this.#pending) this.#stopWorker(error);
          this.#active = undefined;
        }
        this.#jobs.delete(job.key);
        this.#runNext();
      };
      job.waiters.add(waiter);
      signal?.addEventListener('abort', waiter.abort, { once: true });
      this.#runNext();
    });
  }

  #settle(job, error, frame) {
    for (const waiter of job.waiters) {
      waiter.signal?.removeEventListener('abort', waiter.abort);
      if (error) waiter.reject(error);
      else waiter.resolve(frame);
    }
    job.waiters.clear();
  }

  #reset() {
    const error = abortError();
    this.#stopWorker(error);
    this.#sourceError = undefined;
    for (const job of this.#jobs.values()) this.#settle(job, error);
    this.#jobs.clear();
    this.#active = undefined;
    this.#cache.clear();
    this.#cacheBytes = 0;
  }

  #stopWorker(error) {
    this.#worker?.terminate();
    this.#worker = undefined;
    this.#sourceOpen = false;
    this.#manifestText = undefined;
    const pending = this.#pending;
    this.#pending = undefined;
    if (pending) {
      clearTimeout(pending.timeout);
      pending.reject(error);
    }
  }

  #getWorker() {
    if (this.#worker) return this.#worker;
    let worker;
    try {
      worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
    } catch {
      throw renderError('worker_unavailable', 'This browser could not start the Quanta rendering worker.');
    }
    const workerFailed = () => {
      if (this.#worker === worker) this.#stopWorker(renderError('worker_crashed', 'The rendering worker stopped unexpectedly.'));
    };
    worker.addEventListener('error', workerFailed);
    worker.addEventListener('messageerror', workerFailed);
    worker.addEventListener('message', ({ data }) => {
      const pending = this.#pending;
      if (this.#worker !== worker || !pending || data?.id !== pending.id) return;
      if (data.progress) {
        this.#active?.onProgress?.(data.progress);
        return;
      }
      this.#pending = undefined;
      clearTimeout(pending.timeout);
      if (!data.error) {
        pending.resolve(data.result);
        return;
      }
      const error = Object.assign(new Error(data.error.message), data.error);
      if (error.code === 'wasm_runtime') this.#stopWorker(error);
      pending.reject(error);
    });
    this.#worker = worker;
    return worker;
  }

  #send(type, payload, transfer = []) {
    const worker = this.#getWorker();
    const id = ++this.#nextId;
    return new Promise((resolve, reject) => {
      const exporting = this.#active.type === 'export';
      const dimensions = this.#active.type === 'exportDimensions';
      const seconds = exporting || this.#active.payload?.command === 'style' ? 240 : 90;
      const operation = exporting ? 'export' : dimensions ? 'export dimensions check'
        : this.#active.type === 'browserCommand' ? 'editing command' : 'preview';
      const timeout = setTimeout(() => this.#stopWorker(renderError(exporting ? 'export_timeout' : 'render_timeout',
        `The browser renderer did not finish this ${operation} within ${seconds} seconds.`)), seconds * 1000);
      this.#pending = { id, resolve, reject, timeout };
      try {
        worker.postMessage({ id, type, payload }, transfer);
      } catch (error) {
        this.#stopWorker(error);
      }
    });
  }

  #assertActive(job) {
    if (this.#active !== job) throw abortError();
  }

  async #runNext() {
    if (this.#active || !this.#jobs.size) return;
    const queued = [...this.#jobs.values()];
    const job = queued.find(({ priority }) => priority !== 'thumbnail') ?? queued[0];
    this.#active = job;
    try {
      let result;
      if (job.type === 'exportDimensions') {
        result = await this.#send('exportDimensions', { manifestText: job.project.manifestText, revision: job.revision });
      } else if (job.type === 'browserCommand') {
        if (job.usesRenderer) result = await this.#renderWasm(job);
        else result = await this.#send(job.type, job.payload, job.payload.sourceBytes ? [job.payload.sourceBytes] : []);
      } else {
        result = await (job.type === 'export' ? this.#renderWasm(job) : this.#render(job));
      }
      this.#assertActive(job);
      if (job.type === 'export') {
        // WebAssembly linear memory cannot shrink after a large export.
        if (result.wasmMemoryBytes >= EXPORT_WORKER_RECYCLE_BYTES) this.#stopWorker();
      } else if (job.type === 'render' && (result.source !== 'native' || job.project === this.#project)) {
        this.#remember(job, result);
      }
      this.#settle(job, undefined, result);
    } catch (error) {
      this.#settle(job, error);
    } finally {
      if (this.#active === job) {
        this.#jobs.delete(job.key);
        this.#active = undefined;
        this.#runNext();
      }
    }
  }

  #evict(key) {
    const entry = this.#cache.get(key);
    this.#cache.delete(key);
    this.#cacheBytes -= entry.bytes;
  }

  #remember(job, frame) {
    const bytes = frame.width * frame.height * 4;
    this.#cache.set(job.key, { frame, bytes, priority: job.priority });
    this.#cacheBytes += bytes;
    while (this.#cacheBytes > MAX_CACHE_BYTES || this.#cache.size > MAX_CACHE_FRAMES) {
      const thumbnail = [...this.#cache].find(([, entry]) => entry.priority === 'thumbnail');
      this.#evict(thumbnail?.[0] ?? this.#cache.keys().next().value);
    }
  }

  async #openSource(job) {
    if (this.#sourceError) throw this.#sourceError;
    if (this.#sourceOpen) return;
    const { source, reader, manifest } = job.project;
    if (source.state !== 'ready') {
      const mismatch = source.state === 'mismatch';
      throw source.error ?? renderError(mismatch ? 'source_mismatch' : 'source_missing',
        mismatch ? 'The project’s embedded source is damaged.' : 'The project’s embedded source is missing.');
    }
    const sourceBytes = await (reader.readRenderSource?.() ?? reader.readSource());
    this.#assertActive(job);
    validateInput(sourceBytes, MAX_SOURCE_BYTES, 'source_size_limit', 'This source exceeds the 128 MiB browser input limit.');
    const sourceJson = JSON.stringify(manifest.source);
    try {
      await this.#send('open', { sourceJson, sourceBytes }, [sourceBytes]);
      this.#assertActive(job);
      this.#sourceOpen = true;
    } catch (error) {
      this.#assertActive(job);
      if (!['worker_crashed', 'render_timeout', 'export_timeout', 'wasm_runtime'].includes(error.code)) {
        this.#sourceError = error;
      }
      throw error;
    }
  }

  async #render(job) {
    if (job.nativeFirst && typeof job.project.reader.readPreview === 'function') {
      try {
        return await this.#renderNative(job, undefined, job.settings.long_edge);
      } catch {
        this.#assertActive(job);
        if (!job.waiters.size) throw abortError();
      }
    }
    try {
      const { long_edge, width, height } = job.settings;
      if (Math.max(long_edge ?? 0, width ?? 0, height ?? 0) > MAX_FRAME_EDGE || (width ?? 0) * (height ?? 0) > MAX_FRAME_PIXELS) {
        throw renderError('viewer_output_limit', 'This preview exceeds the browser display dimensions.');
      }
      return await this.#renderWasm(job);
    } catch (error) {
      this.#assertActive(job);
      const { overlay, coverage } = job.settings;
      if (overlay || coverage || typeof job.project.reader.readPreview !== 'function'
          || (!USE_NATIVE_FOR.has(error.code) && job.project.source.state === 'ready')) throw error;
      try {
        return await this.#renderNative(job, error);
      } catch (fallbackError) {
        this.#assertActive(job);
        throw renderError(error.code, error.message, {
          ...error.details, preview_code: fallbackError.code, preview_message: fallbackError.message,
        });
      }
    }
  }

  async #renderWasm(job) {
    await this.#openSource(job);
    this.#assertActive(job);
    const { project, revision, settings, type } = job;
    if (this.#manifestText !== project.manifestText) {
      await this.#send('manifest', { manifestText: project.manifestText });
      this.#assertActive(job);
      this.#manifestText = project.manifestText;
    }
    const requestJson = job.requestJson ?? JSON.stringify({ revision, settings });
    const dependencies = new Set();
    for (;;) {
      try {
        const result = await this.#send(type, {
          ...(job.payload ?? { requestJson }), displayResidentBytes: this.#cacheBytes,
        });
        this.#assertActive(job);
        if (type === 'browserCommand') return result;
        const { frame, settings: actual } = result.receipt;
        const renderer = project.manifest.revisions[revision].recipe.renderer_version;
        if (type === 'export') {
          if (frame.revision !== revision || actual.renderer_version !== renderer || actual.profile !== settings.profile
              || actual.overlay !== null || actual.coverage !== null || actual.region?.x !== 0 || actual.region?.y !== 0
              || frame.width !== actual.full_width || frame.height !== actual.full_height
              || !(result.bytes instanceof Uint8Array) || !result.bytes.length) {
            throw renderError('invalid_export', 'The export receipt does not match the requested full image.');
          }
          return result;
        }
        if (frame.revision !== revision || actual.renderer_version !== renderer || actual.profile !== 'srgb'
            || actual.overlay !== (settings.overlay ?? null) || actual.coverage !== (settings.coverage ?? null)) {
          throw renderError('invalid_frame', 'The preview receipt does not match the requested revision or display settings.');
        }
        return { ...result, source: 'wasm', reduced: false };
      } catch (error) {
        this.#assertActive(job);
        if (!job.waiters.size) throw abortError();
        if (error.code === 'viewer_memory_limit' && this.#cacheBytes > 0) {
          this.#cache.clear();
          this.#cacheBytes = 0;
          continue;
        }
        if (error.code !== 'missing_dependency') throw error;
        const missing = error.details?.missing ?? [error.details];
        if (!Array.isArray(missing) || !missing.length
            || missing.length + dependencies.size > MAX_DEPENDENCIES_PER_RENDER) {
          throw renderError('viewer_memory_limit', 'This revision exceeds the browser render dependency budget.');
        }
        let batch = [];
        let bytes = 0;
        const assets = missing.map((asset) => {
          const { digest, expected_bytes: expected } = asset ?? {};
          if (typeof digest !== 'string' || !SHA256.test(digest) || dependencies.has(digest)
            || (expected != null && (!Number.isSafeInteger(expected) || expected < 1 || expected > MAX_BLOB_BYTES))) throw error;
          dependencies.add(digest);
          return { digest, expected };
        });
        for (const { digest, expected } of assets) {
          const size = expected ?? MAX_BLOB_BYTES;
          if (bytes + size > MAX_DEPENDENCY_BATCH_BYTES) {
            await this.#supplyDependencies(job, batch, error);
            batch = [];
            bytes = 0;
          }
          batch.push({ digest, expected });
          bytes += size;
        }
        await this.#supplyDependencies(job, batch, error);
      }
    }
  }

  async #supplyDependencies(job, batch, error) {
    this.#assertActive(job);
    if (!job.waiters.size) throw abortError();
    const reader = job.project.reader;
    const loaded = await Promise.allSettled(batch.map(async ({ digest, expected }) => {
      try {
        const blobBytes = await (reader.readRenderBlob?.(digest, expected) ?? reader.readBlob(digest));
        validateInput(blobBytes, MAX_BLOB_BYTES, 'dependency_size_limit', 'A render dependency exceeds the browser input limit.');
        if (expected != null && blobBytes.byteLength !== expected) {
          throw renderError('invalid_mask_data', 'Raster coverage differs from its recorded dimensions.');
        }
        return { digest, blobBytes };
      } catch (cause) {
        throw renderError(error.code, cause.message, { digest, asset_code: cause.code });
      }
    }));
    this.#assertActive(job);
    if (!job.waiters.size) throw abortError();
    const assets = loaded.map((entry) => {
      if (entry.status === 'rejected') throw entry.reason;
      return entry.value;
    });
    const transfer = assets.map(({ blobBytes }) => blobBytes);
    if (assets.length === 1) await this.#send('blob', assets[0], transfer);
    else await this.#send('blobs', { assets }, transfer);
    this.#assertActive(job);
  }

  async #renderNative(job, fallbackReason, minimumLongEdge = 0) {
    if (!job.waiters.size) throw abortError();
    const { bytes, receipt, origin = 'cache' } = await job.project.reader.readPreview(job.revision, { minimumLongEdge });
    this.#assertActive(job);
    if (!job.waiters.size) throw abortError();
    const { width, height, renderer_version } = receipt;
    const frame = job.project.manifest.frames[receipt.frame];
    const renderer = job.project.manifest.revisions[job.revision].recipe.renderer_version;
    if (!frame || receipt.revision !== job.revision || renderer_version !== renderer || receipt.profile !== 'srgb-v1') {
      throw renderError('invalid_preview', 'The native preview does not match the requested revision and renderer.');
    }
    if (Math.max(width, height) < minimumLongEdge) {
      throw renderError('preview_too_small', 'The native preview is too small for this display.');
    }
    const decoded = await this.#send('preview', { previewBytes: bytes, width, height }, [bytes]);
    const { settings } = job;
    const reduced = (settings.long_edge != null && Math.max(width, height) < settings.long_edge)
      || (settings.width != null && width < settings.width) || (settings.height != null && height < settings.height);
    const dimensionsMatch = settings.long_edge != null ? Math.max(width, height) === settings.long_edge
      : (settings.width != null || settings.height != null)
        && (settings.width == null || width === settings.width)
        && (settings.height == null || height === settings.height);
    return {
      ...decoded, width, height, reduced, source: 'native',
      receipt: { frame, settings: { renderer_version, profile: 'srgb' }, native_preview: receipt },
      provenance: { kind: 'verified-native-review', origin, dimensionsMatch, requested: { ...settings } },
      fallbackReason: fallbackReason && { code: fallbackReason.code, message: fallbackReason.message },
    };
  }
}

export function drawFrame(canvas, frame) {
  const context = canvas.getContext('2d', { alpha: true, colorSpace: 'srgb' });
  if (!context || (context.getContextAttributes?.()?.colorSpace ?? 'srgb') !== 'srgb') {
    throw renderError('color_space_unavailable', 'The browser could not create an sRGB display canvas.');
  }
  if (canvas.width !== frame.width) canvas.width = frame.width;
  if (canvas.height !== frame.height) canvas.height = frame.height;
  if (frame.bitmap) {
    context.clearRect(0, 0, frame.width, frame.height);
    context.drawImage(frame.bitmap, 0, 0);
    return;
  }
  const pixels = new ImageData(frame.pixels, frame.width, frame.height, { colorSpace: 'srgb' });
  if ((pixels.colorSpace ?? 'srgb') !== 'srgb') {
    throw renderError('color_space_unavailable', 'The browser could not create sRGB display pixels.');
  }
  context.putImageData(pixels, 0, 0);
}
