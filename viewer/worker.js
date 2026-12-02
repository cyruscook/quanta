const MAX_SOURCE_BYTES = 128 * 1024 * 1024;
const MAX_EXPORT_BYTES = 256 * 1024 * 1024;
const MAX_BLOB_BYTES = 24_000_000;
const MAX_BLOB_BATCH_BYTES = 48 * 1024 * 1024;
const MAX_BLOB_BATCH_COUNT = 128;
const SHA256 = /^[0-9a-f]{64}$/;
const MAX_FRAME_PIXELS = 4_000_000;
const MAX_FRAME_EDGE = 4096;

let modulePromise;
let renderer;
let decodeMs;

function renderError(code, message) {
  return Object.assign(new Error(message), { code });
}

function loadModule() {
  modulePromise ??= import('./wasm/quanta_wasm.js')
    .then(async (bindings) => ({ bindings, wasm: await bindings.default() }))
    .catch(() => {
      throw renderError('wasm_unavailable', 'The Quanta browser renderer could not load.');
    });
  return modulePromise;
}

function bytesWithin(buffer, limit, code, message) {
  if (!(buffer instanceof ArrayBuffer) || !buffer.byteLength || buffer.byteLength > limit) {
    throw renderError(code, message);
  }
  return new Uint8Array(buffer);
}

function errorReceipt(error) {
  const message = error?.message ?? String(error);
  // wasm-bindgen exposes the serialized Quanta error as Error.message.
  if (message.startsWith('{')) {
    try {
      const receipt = JSON.parse(message);
      if (typeof receipt.code === 'string' && typeof receipt.message === 'string') return receipt;
    } catch {
      // Fall back to the JavaScript error below.
    }
  }
  return {
    code: typeof WebAssembly === 'object' && error instanceof WebAssembly.RuntimeError
      ? 'wasm_runtime' : error?.code ?? 'render_failed',
    message,
  };
}

function validateFrame(width, height, pixels) {
  if (!Number.isSafeInteger(width) || width < 1 || width > MAX_FRAME_EDGE
      || !Number.isSafeInteger(height) || height < 1 || height > MAX_FRAME_EDGE
      || width * height > MAX_FRAME_PIXELS || pixels.byteLength !== width * height * 4) {
    throw renderError('invalid_frame', 'The renderer returned invalid display dimensions.');
  }
}

async function openSource({ sourceJson, sourceBytes }) {
  const bytes = bytesWithin(sourceBytes, MAX_SOURCE_BYTES, 'source_size_limit',
    'This source exceeds the 128 MiB browser input limit.');
  const { bindings } = await loadModule();
  renderer?.free();
  renderer = undefined;
  const started = performance.now();
  renderer = new bindings.ViewerRenderer(sourceJson, bytes);
  decodeMs = performance.now() - started;
}

async function renderFrame({ requestJson, displayResidentBytes = 0 }) {
  const { wasm } = await loadModule();
  renderer.setDisplayResidentBytes(displayResidentBytes);
  const started = performance.now();
  const frame = renderer.render(requestJson);
  try {
    const receipt = JSON.parse(frame.receipt);
    const pixels = frame.takePixels();
    const { width, height } = receipt.frame;
    validateFrame(width, height, pixels);
    return {
      receipt,
      pixels: new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, pixels.byteLength),
      width,
      height,
      timings: {
        decodeMs,
        renderMs: performance.now() - started,
        wasmMemoryBytes: wasm.memory.buffer.byteLength,
        residency: JSON.parse(renderer.residency()),
      },
    };
  } finally {
    frame.free();
  }
}

async function exportImage({ requestJson, displayResidentBytes = 0 }) {
  const { wasm } = await loadModule();
  renderer.setDisplayResidentBytes(displayResidentBytes);
  const image = renderer.exportImage(requestJson);
  try {
    const receipt = JSON.parse(image.receipt);
    const bytes = image.takeBytes();
    if (!(bytes instanceof Uint8Array) || !bytes.byteLength || bytes.byteLength > MAX_EXPORT_BYTES) {
      throw renderError('invalid_export', 'The encoded image is outside the browser download limits.');
    }
    return { receipt, bytes, wasmMemoryBytes: wasm.memory.buffer.byteLength };
  } finally {
    image.free();
  }
}

async function exportDimensions({ manifestText, revision }) {
  const { bindings } = await loadModule();
  const { width, height } = JSON.parse(bindings.exportDimensions(manifestText, revision));
  if (!Number.isSafeInteger(width) || width < 1 || width > 0xffff_ffff
      || !Number.isSafeInteger(height) || height < 1 || height > 0xffff_ffff) {
    throw renderError('invalid_export_dimensions', 'The renderer returned invalid full-image dimensions.');
  }
  return { width, height };
}

async function decodePreview({ previewBytes, width, height }) {
  const bytes = bytesWithin(previewBytes, MAX_BLOB_BYTES, 'invalid_preview',
    'The indexed native preview exceeds the browser input limit.');
  if (!Number.isSafeInteger(width) || width < 1 || width > MAX_FRAME_EDGE
      || !Number.isSafeInteger(height) || height < 1 || height > MAX_FRAME_EDGE
      || width * height > MAX_FRAME_PIXELS) {
    throw renderError('invalid_preview', 'The indexed native preview dimensions exceed the browser limit.');
  }
  const module = await loadModule().catch((error) => {
    if (error.code === 'wasm_unavailable') return null;
    throw error;
  });
  if (module) {
    const pixels = module.bindings.decodePreview(bytes, width, height);
    validateFrame(width, height, pixels);
    return { pixels: new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, pixels.byteLength) };
  }

  // The indexed digest already verified these bytes. Bound PNG decode by checking IHDR first.
  const header = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (bytes.byteLength < 33 || header.getUint32(0) !== 0x89504e47 || header.getUint32(4) !== 0x0d0a1a0a
      || header.getUint32(8) !== 13 || header.getUint32(12) !== 0x49484452
      || header.getUint32(16) !== width || header.getUint32(20) !== height
      || bytes[24] !== 8 || ![2, 6].includes(bytes[25])) {
    throw renderError('invalid_preview', 'The indexed native preview is not a matching RGB or RGBA PNG.');
  }
  const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }), {
    premultiplyAlpha: 'none',
  });
  if (bitmap.width !== width || bitmap.height !== height) {
    bitmap.close();
    throw renderError('invalid_preview', 'The indexed native preview dimensions did not match.');
  }
  return { bitmap };
}

function addBlobs(assets) {
  if (!Array.isArray(assets) || !assets.length || assets.length > MAX_BLOB_BATCH_COUNT) {
    throw renderError('dependency_size_limit', 'This dependency batch exceeds the browser input limit.');
  }
  const digests = new Set();
  let total = 0;
  const verified = assets.map(({ digest, blobBytes }) => {
    if (!SHA256.test(digest) || digests.has(digest)) {
      throw renderError('invalid_digest', 'The dependency batch contains an invalid or duplicate digest.');
    }
    digests.add(digest);
    const bytes = bytesWithin(blobBytes, MAX_BLOB_BYTES, 'dependency_size_limit',
      'A render dependency exceeds the 24 MB browser input limit.');
    total += bytes.byteLength;
    return { digest, bytes };
  });
  if (total > MAX_BLOB_BATCH_BYTES) {
    throw renderError('dependency_size_limit', 'This dependency batch exceeds the browser input limit.');
  }
  for (const { digest, bytes } of verified) renderer.addBlob(digest, bytes);
}

async function browserCommand(payload, progress) {
  const { command, requestJson, root, objects, projectId, sourceBytes, displayResidentBytes } = payload;
  const { bindings } = await loadModule();
  let reply;
  if (command === 'open') {
    const bytes = bytesWithin(sourceBytes, MAX_SOURCE_BYTES, 'source_size_limit',
      'This source exceeds the 128 MiB browser input limit.');
    reply = bindings.openBrowserProject(projectId, requestJson, bytes);
  } else if (command === 'generative-repair') {
    renderer.setDisplayResidentBytes(displayResidentBytes);
    const input = renderer.browserRepairInput(requestJson, root, objects);
    try {
      let output = new Float32Array();
      if (input.needsInference) {
        const { inferGraph } = await import('./model-runtime.js');
        const result = await inferGraph({
          model: 'quanta-migan-places2', graph: 'repair.onnx', outputs: ['generated_rgb'],
          feeds: { image_and_known: { dtype: 'float32', shape: [1, 4, 256, 256], data: input.takeTensor() } },
        });
        if (JSON.stringify(result.generated_rgb.shape) !== '[1,3,256,256]') {
          throw renderError('invalid_model_output', 'The repair model returned an unexpected tensor shape.');
        }
        output = result.generated_rgb.data;
      }
      reply = bindings.publishBrowserRepair(input, root, objects, output, 'onnxruntime-web-wasm-1.23.2');
    } finally {
      input.free();
    }
  } else if (command === 'depth') {
    renderer.setDisplayResidentBytes(displayResidentBytes);
    const model = JSON.parse(requestJson).model;
    const input = renderer.browserDepthInput(requestJson, root, objects);
    let observation;
    let data;
    try {
      if (input.previousResult) return { result: JSON.parse(input.previousResult) };
      observation = input.observation;
      data = input.takeTensor();
    } finally {
      input.free();
    }
    const { size: [width, height] } = JSON.parse(observation);
    const { inferGraph } = await import('./model-runtime.js');
    const { predicted_depth: predicted } = await inferGraph({
      model, graph: 'depth-anything-fp32.onnx', outputs: ['predicted_depth'],
      feeds: { pixel_values: { dtype: 'float32', data, shape: [1, 3, height, width] } },
    });
    if (predicted?.dtype !== 'float32' || predicted.shape.join(',') !== `1,${height},${width}`
        || predicted.data.length !== width * height) {
      throw renderError('inference_failed', 'The depth graph returned an unexpected shape.');
    }
    reply = bindings.publishBrowserDepth(requestJson, root, objects, observation, predicted.data);
  } else if (command === 'grade') {
    renderer.setDisplayResidentBytes(displayResidentBytes);
    const input = renderer.browserGradeInput(requestJson, root, objects);
    let observation;
    let data;
    try {
      if (input.previousResult) return { result: JSON.parse(input.previousResult) };
      observation = input.observation;
      data = input.takeTensor();
    } finally {
      input.free();
    }
    const { inferGraph } = await import('./model-runtime.js');
    const { lut } = await inferGraph({
      model: 'quanta-adaptive-grade', graph: 'grade.onnx', outputs: ['lut'],
      feeds: { thumbnail: { dtype: 'float32', data, shape: [1, 3, 256, 256] } },
    });
    if (lut?.dtype !== 'float32' || lut.shape.join(',') !== '33,33,33,3' || lut.data.length !== 33 ** 3 * 3) {
      throw renderError('invalid_model_output', 'The grade predictor returned a different LUT shape.');
    }
    const bytes = new Uint8Array(lut.data.length * 4);
    const output = new DataView(bytes.buffer);
    lut.data.forEach((value, index) => output.setFloat32(index * 4, value, true));
    reply = bindings.publishBrowserGrade(requestJson, root, objects, observation, bytes, 'onnxruntime-web-wasm-1.23.2');
  } else if (command === 'learned-denoise') {
    renderer.setDisplayResidentBytes(displayResidentBytes);
    const { proposeDenoise } = await import('./denoise-inference.js');
    const result = await proposeDenoise(renderer, payload, progress);
    if (result.previous) return { result: result.previous };
    reply = result.reply;
  } else if (command === 'style' || command === 'style-preview') {
    renderer.setDisplayResidentBytes(displayResidentBytes);
    bytesWithin(payload.referenceBytes, 32 * 1024 * 1024, 'source_size_limit',
      'The style reference exceeds the 32 MiB browser input limit.');
    const { proposeStyle } = await import('./style-inference.js');
    reply = await proposeStyle(renderer, payload, progress);
  } else if (command === 'segment' && JSON.parse(requestJson).model === 'mediapipe-portrait') {
    renderer.setDisplayResidentBytes(displayResidentBytes);
    const { portraitCommand } = await import('./portrait.js');
    const result = await portraitCommand(renderer, requestJson, root, objects);
    if (result.previous) return { result: result.previous };
    reply = result.reply;
  } else if (command === 'render' || command === 'segment') {
    renderer.setDisplayResidentBytes(displayResidentBytes);
    reply = renderer.browserRenderCommand(command, requestJson, root, objects);
  } else {
    reply = bindings.browserProjectCommand(command, requestJson, root, objects);
  }
  try {
    const result = JSON.parse(reply.metadata);
    if (result.coverage_digest || result.raster_files) result.bytes = reply.takeBytes();
    if (result.result.pixels) result.pixelBytes = reply.takePixels();
    if (result.result.preview) result.previewBytes = reply.takePreview();
    return result;
  } finally {
    reply.free();
  }
}

const handlers = {
  open: openSource,
  manifest: ({ manifestText }) => renderer.setManifest(manifestText),
  blob: (asset) => addBlobs([asset]),
  blobs: ({ assets }) => addBlobs(assets),
  render: renderFrame,
  export: exportImage,
  exportDimensions,
  preview: decodePreview,
  browserCommand,
};

self.onmessage = async ({ data: { id, type, payload } }) => {
  try {
    const result = await handlers[type](payload, (progress) => self.postMessage({ id, progress }));
    const transfer = [result?.pixels?.buffer, result?.bytes?.buffer, result?.bitmap,
      result?.pixelBytes?.buffer, result?.previewBytes?.buffer].filter(Boolean);
    self.postMessage({ id, result }, transfer);
  } catch (error) {
    self.postMessage({ id, error: errorReceipt(error) });
  }
};
