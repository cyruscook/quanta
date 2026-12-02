import { inferGraph } from './model-runtime.js';
import { ProjectAccessError } from './storage.js';

export const PORTRAIT_MODEL = 'mediapipe-portrait';

function tensor(output, dimensions) {
  if (output?.dtype !== 'float32' || output.shape.join(',') !== dimensions.join(',')
      || output.data.length !== dimensions.reduce((product, value) => product * value, 1)) {
    throw new ProjectAccessError('invalid_model_output', 'The portrait model returned a different tensor shape.');
  }
  return output.data;
}

function graph(graph, name, data, shape, outputs) {
  return inferGraph({ model: PORTRAIT_MODEL, graph, feeds: { [name]: { dtype: 'float32', data, shape } }, outputs });
}

export async function portraitCommand(renderer, request, root, objects) {
  const input = renderer.browserPortraitInput(request, root, objects);
  try {
    const previous = input.previousResult;
    if (previous) return { previous: JSON.parse(previous) };
    const { Identity: segmenter } = await graph(
      'selfie-multiclass.onnx', 'input_29', input.takeSegmenter(), [1, 256, 256, 3], ['Identity']
    );
    const { alphas } = await graph(
      'selfie-general.onnx', 'pixel_values', input.takePerson(), [1, 3, 256, 256], ['alphas']
    );
    const classes = tensor(segmenter, [1, 256, 256, 6]);
    async function detect(data, detail) {
      const { regressors, classificators } = await graph(
        'face-detector.onnx', 'input', data, [1, 128, 128, 3], ['regressors', 'classificators']
      );
      return input.prepareCrops(tensor(regressors, [1, 896, 16]), tensor(classificators, [1, 896, 1]), detail);
    }
    let count = await detect(input.takeDetector(), false);
    if (!count) {
      const detail = input.detailDetector(classes);
      if (detail.length) count = await detect(detail, true);
    }
    for (let index = 0; index < count; index++) {
      const { Identity: coordinates, Identity_1: presence } = await graph(
        'face-landmarks.onnx', 'input_12', input.takeCrop(index), [1, 256, 256, 3], ['Identity', 'Identity_1']
      );
      input.recordLandmarks(index, tensor(coordinates, [1, 1, 1, 1434]), tensor(presence, [1, 1, 1, 1])[0]);
    }
    return { reply: input.publish(root, objects, classes, tensor(alphas, [1, 1, 256, 256])) };
  } finally {
    input.free();
  }
}
