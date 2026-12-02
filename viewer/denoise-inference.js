import { inferGraph } from './model-runtime.js';
import { modelRegistry } from './model-packs.js';
import { ProjectAccessError } from './storage.js';

const PACK = 'quanta-ffdnet-color';
const OUTPUT = 'denoised_phases';

export async function proposeDenoise(renderer, { requestJson, root, objects }, progress) {
  const input = renderer.browserDenoiseInput(requestJson, root, objects);
  try {
    if (input.previousResult) return { previous: JSON.parse(input.previousResult) };
    const { runtime, packs } = await modelRegistry();
    if (!runtime || !packs.some(({ digest, manifest }) => digest === input.packDigest && manifest.id === PACK)) {
      throw new ProjectAccessError('model_unavailable', 'Install the FFDNet color denoising pack.');
    }
    const total = input.tileCount;
    for (let completed = 0; completed < total; completed++) {
      progress({ phase: 'inference', completed, total });
      const data = input.nextTile();
      const shape = Array.from(input.tileShape);
      const output = await inferGraph({ model: PACK, graph: 'ffdnet.onnx',
        feeds: { phases_and_noise: { dtype: 'float32', shape, data } },
        outputs: [OUTPUT],
      });
      const tile = output[OUTPUT];
      if (tile?.dtype !== 'float32') {
        throw new ProjectAccessError('invalid_model_output', 'FFDNet returned an invalid tile tensor.');
      }
      input.acceptTile(new Uint32Array(tile.shape), tile.data);
    }
    progress({ phase: 'publishing', completed: total, total });
    return { reply: input.publishDenoise(root, objects, runtime.id) };
  } finally { input.free(); }
}
