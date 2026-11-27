"""Generate original charts for the eight EXIF cases with Pillow 13.0.0."""
import hashlib
import json
from pathlib import Path
from PIL import Image, ImageDraw

directory = Path(__file__).resolve().parent
transforms = [None, Image.Transpose.FLIP_LEFT_RIGHT, Image.Transpose.ROTATE_180,
              Image.Transpose.FLIP_TOP_BOTTOM, Image.Transpose.TRANSPOSE,
              Image.Transpose.ROTATE_90, Image.Transpose.TRANSVERSE, Image.Transpose.ROTATE_270]
cases = []
for layout, size in [('landscape', (48, 32)), ('portrait', (32, 48))]:
    chart = Image.new('RGB', size, (32, 32, 32))
    draw = ImageDraw.Draw(chart)
    for xy, color in [((0, 0), (150, 32, 32)), ((16, 0), (40, 190, 40)),
                      ((0, 16), (40, 40, 190))]:
        x, y = xy
        draw.rectangle((x, y, x + 15, y + 15), fill=color)
    for orientation, inverse in enumerate(transforms, 1):
        raw = chart.transpose(inverse) if inverse is not None else chart
        exif = Image.Exif()
        exif[274] = orientation
        path = directory / f'{layout}-{orientation}.jpg'
        raw.save(path, quality=100, subsampling=0, exif=exif)
        cases.append(dict(file=path.name, sha256=hashlib.sha256(path.read_bytes()).hexdigest(),
                          orientation=orientation, width=size[0], height=size[1]))
manifest = dict(credit='Quanta contributors', license='CC0-1.0', revision=1,
    upstream_scenario='https://github.com/recurser/exif-orientation-examples/tree/219294e144531b0c01247913cb58b6f5531b5081',
    source='Project-owned asymmetric geometric charts; see generate.py.',
    request='Open with named untagged fallback, then export at original dimensions as PNG.',
    expected='Upright sRGB quadrant-center colors within 2 quantization levels of the chart.', cases=cases)
(directory / 'cases.json').write_text(json.dumps(manifest, indent=2) + '\n')
