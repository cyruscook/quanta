import { readModelGraph, modelRegistry } from './model-packs.js';
import { ProjectAccessError } from './storage.js';

let runtimePromise;
let session;
let activeKey;
let idleTimer;
let inferenceQueue = Promise.resolve();

function absolute(path) {
  return new URL(`./models/${path}`, import.meta.url).href;
}

export async function loadRuntime() {
  runtimePromise ??= (async () => {
    const { runtime } = await modelRegistry();
    if (!runtime) throw new ProjectAccessError('model_unavailable', 'The local ONNX runtime is unavailable.');
    const ort = await import(absolute(runtime.module));
    ort.env.wasm.numThreads = 1;
    ort.env.wasm.proxy = false;
    ort.env.wasm.wasmPaths = { mjs: absolute(runtime.glue), wasm: absolute(runtime.wasm) };
    return ort;
  })().catch((error) => {
    runtimePromise = undefined;
    throw error;
  });
  return runtimePromise;
}

async function releaseSession() {
  const stale = session;
  session = undefined;
  activeKey = undefined;
  if (stale) await stale.release();
}

export function inferGraph(request) {
  const result = inferenceQueue.then(() => runGraph(request));
  inferenceQueue = result.catch(() => {});
  return result;
}

async function runGraph({ model, graph, feeds, outputs }) {
  const key = `${model}/${graph}`;
  clearTimeout(idleTimer);
  try {
    const ort = await loadRuntime();
    if (session && activeKey !== key) await releaseSession();
    if (!session) {
      const pack = await readModelGraph(model, graph);
      session = await ort.InferenceSession.create(pack.bytes, { executionProviders: ['wasm'], graphOptimizationLevel: 'all' });
      activeKey = key;
    }
    const tensors = Object.fromEntries(Object.entries(feeds).map(([name, input]) => [name,
      new ort.Tensor(input.dtype, input.data, input.shape),
    ]));
    let result;
    try {
      result = await session.run(tensors, outputs);
      return Object.fromEntries(Object.entries(result).map(([name, tensor]) => [name,
        { shape: tensor.dims, dtype: tensor.type, data: tensor.data.slice() },
      ]));
    } finally {
      for (const tensor of [...Object.values(tensors), ...Object.values(result ?? {})]) tensor.dispose();
    }
  } catch (error) {
    if (error instanceof ProjectAccessError) throw error;
    throw new ProjectAccessError('model_runtime_error', `Local model inference failed. ${error.message}`, { cause: error });
  } finally {
    idleTimer = setTimeout(() => { void releaseSession().catch(() => {}); }, 30_000);
  }
}
