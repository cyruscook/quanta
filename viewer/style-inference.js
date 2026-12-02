import { inferGraph } from './model-runtime.js';
import { modelRegistry } from './model-packs.js';
import { ProjectAccessError } from './storage.js';

const PACK = 'quanta-magenta-style-onnx';
const EMBEDDING = 'mobilenet_conv/Conv/BiasAdd';
const STYLIZED = 'transformer/expand/conv3/conv/Sigmoid';
const MAX_EMBEDDINGS = 12;
const embeddings = new Map();

function requireOutput(tensor, shape) {
  if (tensor?.dtype !== 'float32' || tensor.shape.join(',') !== shape.join(',')
      || tensor.data.length !== shape.reduce((total, length) => total * length, 1)) {
    throw new ProjectAccessError('invalid_model_output', 'The style model returned an unexpected tensor shape.');
  }
  return tensor;
}

async function referenceEmbedding(input) {
  const key = `${input.packDigest}:${input.referenceDigest}`;
  const cached = embeddings.get(key);
  if (cached) {
    embeddings.delete(key);
    embeddings.set(key, cached);
    return cached;
  }
  const predicted = await inferGraph({ model: PACK, graph: 'style-prediction.onnx',
    feeds: { style_image: { dtype: 'float32', shape: [1, 256, 256, 3], data: input.takeReference() } },
    outputs: [EMBEDDING],
  });
  const embedding = requireOutput(predicted[EMBEDDING], [1, 1, 1, 100]);
  embeddings.set(key, embedding);
  if (embeddings.size > MAX_EMBEDDINGS) embeddings.delete(embeddings.keys().next().value);
  return embedding;
}

export async function proposeStyle(renderer, { command, requestJson, root, objects, referenceBytes }, progress) {
  const preview = command === 'style-preview';
  const reference = new Uint8Array(referenceBytes);
  const input = preview ? renderer.browserStylePreviewInput(requestJson, root, objects, reference)
    : renderer.browserStyleInput(requestJson, root, objects, reference);
  try {
    const { runtime, packs } = await modelRegistry();
    if (!runtime || !packs.some(({ digest, manifest }) => digest === input.packDigest && manifest.id === PACK)) {
      throw new ProjectAccessError('model_unavailable', 'Install the reference style pack for this viewer release.');
    }
    const embedding = await referenceEmbedding(input);
    const total = input.tileCount;
    for (let completed = 0; completed < total; completed++) {
      progress({ phase: 'inference', completed, total });
      const shape = [1, 384, 384, 3];
      const output = await inferGraph({ model: PACK, graph: 'style-transfer.onnx',
        feeds: { content_image: { dtype: 'float32', data: input.nextTile(), shape }, [EMBEDDING]: embedding },
        outputs: [STYLIZED],
      });
      input.acceptTile(requireOutput(output[STYLIZED], shape).data);
    }
    if (preview) return input.finishStylePreview();
    progress({ phase: 'publishing', completed: total, total });
    return input.publishStyle(root, objects, embedding.data, runtime.id);
  } finally { input.free(); }
}
