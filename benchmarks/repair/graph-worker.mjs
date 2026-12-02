import * as ort from '/ort/ort.wasm.min.mjs';

ort.env.wasm.numThreads = 1;
ort.env.wasm.wasmPaths = '/ort/';
const sessions = new Map();

async function getBytes(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: ${response.status}`);
  return response.arrayBuffer();
}

async function openGraph(model) {
  const start = performance.now();
  const graph = await getBytes(`/graphs/${model}`);
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', graph));
  const actual = Array.from(digest, byte => byte.toString(16).padStart(2, '0')).join('');
  if (actual !== model) throw new Error('Graph digest mismatch');
  const session = await ort.InferenceSession.create(graph, { executionProviders: ['wasm'] });
  sessions.set(model, session);
  return { session, initMs: performance.now() - start };
}

async function infer(session, name, shape, values) {
  const inputs = { [name]: new ort.Tensor('float32', values, shape) };
  const result = await session.run(inputs);
  return result[session.outputNames[0]].data;
}

async function compareTiles(session, name, shape, input, whole) {
  // Each phase-domain sample spans two display pixels. The half-resolution
  // tile edge and halo correspond to 128 and 24 pixels on the display grid.
  const [, channels, height, width] = shape;
  const span = height * width;
  const start = performance.now();
  let maxAbs = 0;
  for (let y = 0; y < height; y += 64) {
    for (let x = 0; x < width; x += 64) {
      const right = Math.min(x + 64, width);
      const bottom = Math.min(y + 64, height);
      const left = Math.max(0, x - 12);
      const top = Math.max(0, y - 12);
      const w = Math.min(right + 12, width) - left;
      const h = Math.min(bottom + 12, height) - top;
      const tile = new Float32Array(channels * h * w);
      for (let channel = 0; channel < channels; channel++) {
        for (let row = 0; row < h; row++) {
          const offset = channel * span + (top + row) * width + left;
          tile.set(input.subarray(offset, offset + w), (channel * h + row) * w);
        }
      }
      const result = await infer(session, name, [1, channels, h, w], tile);
      for (let channel = 0; channel < 12; channel++) {
        for (let row = y; row < bottom; row++) {
          for (let col = x; col < right; col++) {
            const i = (channel * h + row - top) * w + col - left;
            const j = channel * span + row * width + col;
            maxAbs = Math.max(maxAbs, Math.abs(result[i] - whole[j]));
          }
        }
      }
    }
  }
  return { maxAbs, ms: performance.now() - start };
}

self.onmessage = async ({ data: { fixture, vector } }) => {
  try {
    const { sha256, input, shape } = vector;
    const { session, initMs } = sessions.has(sha256)
      ? { session: sessions.get(sha256), initMs: null } : await openGraph(sha256);
    const base = `/vectors/${fixture}/`;
    const values = new Float32Array(await getBytes(`${base}input.f32`));
    const native = new Float32Array(await getBytes(`${base}native.f32`));
    const selection = vector.selection ? new Uint8Array(await getBytes(`${base}selection.u8`)) : null;
    let start = performance.now();
    await infer(session, input, shape, values);
    const firstMs = performance.now() - start;
    start = performance.now();
    const web = await infer(session, input, shape, values);
    const repeatMs = performance.now() - start;
    if (web.length !== native.length) throw new Error('Output length differs');
    let maxAbs = 0;
    let maxRoundedCodeDifference = 0;
    const code = value => Math.round((Math.max(-1, Math.min(1, value)) + 1) * 127.5);
    for (let index = 0; index < native.length; index++) {
      if (!Number.isFinite(native[index]) || !Number.isFinite(web[index])) throw new Error('Nonfinite output');
      if (selection && !selection[index % selection.length]) continue;
      maxAbs = Math.max(maxAbs, Math.abs(native[index] - web[index]));
      if (selection) {
        maxRoundedCodeDifference = Math.max(maxRoundedCodeDifference, Math.abs(code(native[index]) - code(web[index])));
      }
    }
    const tiles = input === 'phases_and_noise' ? await compareTiles(session, input, shape, values, web) : null;
    self.postMessage({ fixture, initMs, firstMs, repeatMs, maxAbs, maxRoundedCodeDifference, tiles });
  } catch (error) {
    self.postMessage({ fixture, error: String(error) });
  }
};
