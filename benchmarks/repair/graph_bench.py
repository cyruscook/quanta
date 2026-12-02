"""Single-thread CPU sessions and interchange with the browser graph harness."""

import hashlib
import json
from pathlib import Path
from time import perf_counter

import numpy as np
import onnxruntime as ort


class Graph:
    def __init__(self, path):
        self.path = path.resolve(strict=True)
        options = ort.SessionOptions()
        options.intra_op_num_threads = options.inter_op_num_threads = 1
        options.log_severity_level = 3
        start = perf_counter()
        self.session = ort.InferenceSession(path, options, providers=['CPUExecutionProvider'])
        self.init_ms = elapsed(start)
        self.name = self.session.get_inputs()[0].name
        self.digest = hashlib.sha256(path.read_bytes()).hexdigest()

    def __call__(self, values):
        values = np.ascontiguousarray(values)
        return self.session.run(None, {self.name: values})[0]

    def save_vector(self, directory, name, values, result, selected=None):
        directory = Path(directory) / name
        directory.mkdir()
        values.astype('<f4').tofile(directory / 'input.f32')
        result.astype('<f4').tofile(directory / 'native.f32')
        metadata = {'model': str(self.path), 'sha256': self.digest, 'input': self.name,
                    'shape': list(values.shape), 'output_shape': list(result.shape)}
        if selected is not None:
            selected.astype('u1').tofile(directory / 'selection.u8')
            metadata['selection'] = True
        (directory / 'vector.json').write_text(json.dumps(metadata) + '\n')


def elapsed(start):
    return round((perf_counter() - start) * 1000, 3)
