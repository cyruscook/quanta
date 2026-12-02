#!/usr/bin/env python3
"""Compare learned denoising on three developed, high-ISO RAW photographs."""

import argparse
import hashlib
import json
from pathlib import Path
from time import perf_counter

import rawpy

import numpy as np
from PIL import Image, ImageDraw

from learned_review import Graph, as_picture, elapsed, pack, rendered_crop, tiled, unpack
from review import call, rms_difference

RAW = {
    'iso5000': '6f12a02a21f64b284328ee6d3b2d1bab4439720cad2e881adf3da72592128b11',
    'iso3200': '811df582d97918987312fa0fceae3ad19a20532a64ebda9782764ac7e629c265',
    'iso1250': 'b5e47c5fcf7332ac03e0134926f17a338a42e68c1fd7f83e16f45f4b767544e8',
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('quanta', type=Path)
    parser.add_argument('model', type=Path)
    parser.add_argument('raw', type=Path, help='Directory containing iso5000.CR2, iso3200.CR2 and iso1250.CR2')
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir()
    vectors = root / 'vectors'
    vectors.mkdir()
    model = Graph(args.model)
    report = {}
    for name, digest in RAW.items():
        source = args.raw.resolve() / f'{name}.CR2'
        if hashlib.sha256(source.read_bytes()).hexdigest() != digest:
            raise ValueError(f'Wrong RAW digest for {name}')
        width, height = 383, 249
        if name == 'iso1250':
            head = call(args.quanta, 'open', document=str(root / 'dimensions.quanta'), source=str(source))['head']
            frame = call(args.quanta, 'explain', document=str(root / 'dimensions.quanta'), revision=head)['frame']
            frame_width, frame_height = frame['width'], frame['height']
            local = {'x': (frame_width-width)//2, 'y': (frame_height-height)//2,
                     'width': width, 'height': height}
            path = source
            development = 'Quanta 6.5.0 native RAW development and default filmic view'
        else:
            # The public Quanta CR2 contract currently qualifies EOS 7D only.
            # Use a separately identified developer for the higher ISO captures.
            with rawpy.imread(str(source)) as raw:
                rgb = raw.postprocess(use_camera_wb=True, output_color=rawpy.ColorSpace.sRGB,
                                      gamma=(2.4, 12.92), output_bps=8,
                                      demosaic_algorithm=rawpy.DemosaicAlgorithm.AHD,
                                      no_auto_bright=True)
            frame_height, frame_width = rgb.shape[:2]
            x, y = (frame_width-width)//2, (frame_height-height)//2
            context = 40
            path = root / f'{name}-developed-context.png'
            Image.fromarray(rgb[y-context:y+height+context, x-context:x+width+context]).save(path)
            local = {'x': context, 'y': context, 'width': width, 'height': height}
            development = f'rawpy {rawpy.__version__}, LibRaw {rawpy.libraw_version}, AHD, camera WB, sRGB, no auto bright'
        region = {'x': (frame_width-width)//2, 'y': (frame_height-height)//2, 'width': width, 'height': height}
        developed, v2 = rendered_crop(args.quanta, root, name, path, local)
        samples = {'RAW developed': developed, 'Quanta v2': v2}
        display = np.asarray(samples['RAW developed'], dtype=np.float32) / 255
        values = pack(display, 12/255)
        start = perf_counter()
        result = model(values)
        full_ms = elapsed(start)
        model.save_vector(vectors, name, values, result)
        whole = unpack(result, height, width)
        tiled_result = tiled(model, display, 12/255, 128)
        samples['FFDNet'] = as_picture(whole)
        sheet = Image.new('RGB', (width*3, height+20), '#121212')
        labels = ImageDraw.Draw(sheet)
        measures = {}
        for index, (label, image) in enumerate(samples.items()):
            sheet.paste(image, (index*width, 20))
            labels.text((index*width+5, 5), label, fill='white')
            rgb = np.asarray(image, dtype=np.float64)
            luma = rgb @ [0.2126, 0.7152, 0.0722]
            measures[label] = {'adjacent_luma_rms': rms_difference(luma),
                               '16_pixel_luma_rms': rms_difference(luma, 16)}
        sheet.save(root / f'{name}.png')
        report[name] = {'sha256': digest, 'development': development, 'region': region, 'ms': full_ms, 'metrics': measures,
                        'whole_vs_tiled_max_normalized_srgb': float(np.max(np.abs(tiled_result-whole)))}
    (root / 'raw.json').write_text(json.dumps(report, indent=2) + '\n')


if __name__ == '__main__':
    main()
