const MAX_SOURCE_BYTES = 128 * 1024 * 1024;
const MAX_BLOB_BYTES = 24_000_000;
const MAX_FRAME_PIXELS = 4_000_000;
const MAX_FRAME_EDGE = 4096;
const MAX_CACHE_BYTES = 48 * 1024 * 1024;
const MAX_CACHE_FRAMES = 128;
const MAX_DEPENDENCIES_PER_RENDER = 128;
const SHA256 = /^[0-9a-f]{64}$/;
const USE_NATIVE_FOR = new Set([
  'unsupported_dimensions', 'renderer_unavailable', 'unsupported_renderer', 'unsupported_renderer_version',
  'unsupported_source', 'unsupported_plane', 'unsupported_format', 'unsupported_codec',
  'decoder_unavailable', 'decoder_mismatch', 'decode_failed',
  'viewer_memory_limit', 'viewer_output_limit', 'dependency_size_limit', 'source_size_limit',
  'source_unavailable', 'source_missing', 'source_mismatch', 'source_digest_mismatch', 'missing_source',
  'missing_dependency', 'blob_missing', 'wasm_unavailable', 'wasm_runtime', 'worker_unavailable',
  'worker_crashed', 'render_timeout', 'permission_denied',
]);

function renderError(code, message, details) {
  return Object.assign(new Error(message), { code, details });
}

function abortError() {
  return new DOMException('The preview request was cancelled.', 'AbortError');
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
  return Object.entries(previous[collection] ?? {}).every(([id, value]) =>
    Object.hasOwn(following, id) && JSON.stringify(value) === JSON.stringify(following[id]));
}

function compatibleRefresh(previous, next) {
  if (previous === next) return true;
  if (!previous || !next || (previous.key ?? previous.reader) !== (next.key ?? next.reader)
      || previous.source.state !== next.source.state) return false;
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

  async render(revision, input = {}, { signal, priority = 'display' } = {}) {
    if (signal?.aborted) throw abortError();
    const project = this.#project;
    if (!project || !SHA256.test(revision) || !Object.hasOwn(project.manifest.revisions, revision)) {
      throw renderError('revision_not_found', 'This revision is not retained in the open project.');
    }
    const settings = normalizeSettings(input);
    const key = JSON.stringify([revision, settings]);
    const cached = this.#cache.get(key);
    if (cached) {
      this.#cache.delete(key);
      if (priority === 'display') cached.priority = 'display';
      this.#cache.set(key, cached);
      return cached.frame;
    }

    let job = this.#jobs.get(key);
    if (!job) {
      job = { key, project, revision, settings, priority, waiters: new Set() };
      this.#jobs.set(key, job);
    } else if (priority === 'display') {
      job.priority = 'display';
    }
    return new Promise((resolve, reject) => {
      const waiter = { resolve, reject, signal };
      waiter.abort = () => {
        job.waiters.delete(waiter);
        reject(abortError());
        if (!job.waiters.size && this.#active !== job) this.#jobs.delete(key);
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
      throw renderError('worker_unavailable', 'This browser could not start the Quanta preview worker.');
    }
    const workerFailed = () => {
      if (this.#worker === worker) this.#stopWorker(renderError('worker_crashed', 'The preview worker stopped unexpectedly.'));
    };
    worker.addEventListener('error', workerFailed);
    worker.addEventListener('messageerror', workerFailed);
    worker.addEventListener('message', ({ data }) => {
      const pending = this.#pending;
      if (this.#worker !== worker || !pending || data?.id !== pending.id) return;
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
      const timeout = setTimeout(() => this.#stopWorker(renderError('render_timeout',
        'The browser renderer did not finish this preview within 90 seconds.')), 90_000);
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
    const job = queued.find(({ priority }) => priority === 'display') ?? queued[0];
    this.#active = job;
    try {
      const frame = await this.#render(job);
      this.#assertActive(job);
      if (frame.source !== 'native' || job.project === this.#project) this.#remember(job, frame);
      this.#settle(job, undefined, frame);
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
        mismatch ? 'The selected source does not match this project.' : 'The original source is unavailable.');
    }
    const sourceBytes = await reader.readSource();
    this.#assertActive(job);
    validateInput(sourceBytes, MAX_SOURCE_BYTES, 'source_size_limit', 'This source exceeds the 128 MiB browser input limit.');
    const sourceJson = JSON.stringify(manifest.source);
    try {
      await this.#send('open', { sourceJson, sourceBytes }, [sourceBytes]);
      this.#assertActive(job);
      this.#sourceOpen = true;
    } catch (error) {
      this.#assertActive(job);
      if (!['worker_crashed', 'render_timeout'].includes(error.code)) this.#sourceError = error;
      throw error;
    }
  }

  async #render(job) {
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
    const { project, revision, settings } = job;
    if (this.#manifestText !== project.manifestText) {
      await this.#send('manifest', { manifestText: project.manifestText });
      this.#assertActive(job);
      this.#manifestText = project.manifestText;
    }
    const requestJson = JSON.stringify({ revision, settings });
    const dependencies = new Set();
    for (;;) {
      try {
        const result = await this.#send('render', { requestJson });
        const { frame, settings: actual } = result.receipt;
        const renderer = project.manifest.revisions[revision].recipe.renderer_version;
        if (frame.revision !== revision || actual.renderer_version !== renderer || actual.profile !== 'srgb'
            || actual.overlay !== (settings.overlay ?? null) || actual.coverage !== (settings.coverage ?? null)) {
          throw renderError('invalid_frame', 'The preview receipt does not match the requested revision or display settings.');
        }
        return { ...result, source: 'wasm', reduced: false };
      } catch (error) {
        const digest = error.details?.digest;
        if (error.code !== 'missing_dependency' || !SHA256.test(digest) || dependencies.has(digest)) throw error;
        this.#assertActive(job);
        if (!job.waiters.size) throw abortError();
        if (dependencies.size >= MAX_DEPENDENCIES_PER_RENDER) {
          throw renderError('viewer_memory_limit', 'This preview exceeds the browser render dependency budget.');
        }
        dependencies.add(digest);
        let blobBytes;
        try {
          blobBytes = await project.reader.readBlob(digest);
        } catch (cause) {
          throw renderError(error.code, cause.message, { ...error.details, asset_code: cause.code });
        }
        this.#assertActive(job);
        validateInput(blobBytes, MAX_BLOB_BYTES, 'dependency_size_limit', 'A render dependency exceeds the browser input limit.');
        await this.#send('blob', { digest, blobBytes }, [blobBytes]);
        this.#assertActive(job);
      }
    }
  }

  async #renderNative(job, fallbackReason) {
    if (!job.waiters.size) throw abortError();
    const { bytes, receipt } = await job.project.reader.readPreview(job.revision);
    this.#assertActive(job);
    const { width, height, renderer_version } = receipt;
    const frame = job.project.manifest.frames[receipt.frame];
    const renderer = job.project.manifest.revisions[job.revision].recipe.renderer_version;
    if (!frame || receipt.revision !== job.revision || renderer_version !== renderer || receipt.profile !== 'srgb-v1') {
      throw renderError('invalid_preview', 'The native preview does not match the requested revision and renderer.');
    }
    const decoded = await this.#send('preview', { previewBytes: bytes, width, height }, [bytes]);
    const { settings } = job;
    const reduced = (settings.long_edge != null && Math.max(width, height) < settings.long_edge)
      || (settings.width != null && width < settings.width) || (settings.height != null && height < settings.height);
    return {
      ...decoded, width, height, reduced, source: 'native',
      receipt: { frame, settings: { renderer_version, profile: 'srgb' }, native_preview: receipt },
      fallbackReason: { code: fallbackReason.code, message: fallbackReason.message },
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
