"""Generate an unquantized relative-colorimetric D50 Lab reference with Little CMS."""

import ctypes as ct
import hashlib
import json
from pathlib import Path

from PIL import Image, ImageCms, __version__ as pillow_version


ROOT = Path(__file__).resolve().parent
assert (pillow_version, ImageCms.core.littlecms_version) == ("13.0.0", "2.19")
wheel = Path(ImageCms.__file__).resolve().parent.parent / "pillow.libs"
path, = sorted(wheel.glob("liblcms2*.so.*"))
cms = ct.CDLL(str(path))


def bind(name, result, arguments):
    function = getattr(cms, name)
    function.restype = result
    function.argtypes = arguments
    return function


ptr, uint = ct.c_void_p, ct.c_uint32
open_profile = bind("cmsOpenProfileFromMem", ptr, [ptr, uint])
create_lab = bind("cmsCreateLab4Profile", ptr, [ptr])
create_transform = bind("cmsCreateTransform", ptr, [ptr, uint, ptr, uint, uint, uint])
transform_pixels = bind("cmsDoTransform", None, [ptr, ptr, ptr, uint])
delete_transform = bind("cmsDeleteTransform", None, [ptr])
close_profile = bind("cmsCloseProfile", ct.c_int, [ptr])
encoded_version = bind("cmsGetEncodedCMMversion", ct.c_int, [])
assert encoded_version() == 2190

# Little CMS TYPE_RGB_DBL and TYPE_Lab_DBL use FLOAT_SH(1), CHANNELS_SH(3), and
# BYTES_SH(0) for a double. PT_RGB is 4 and PT_Lab is 10.
rgb_double = (1 << 22) | (4 << 16) | (3 << 3)
lab_double = (1 << 22) | (10 << 16) | (3 << 3)
source_path = ROOT / "linear-rgb.png"
with Image.open(source_path) as image:
    profile = ct.create_string_buffer(image.info["icc_profile"])
    pixels = image.get_flattened_data()
source = open_profile(profile, len(profile) - 1)
target = create_lab(None)
assert source and target
transform = create_transform(source, rgb_double, target, lab_double, 1, 0x0100)
assert transform
try:
    values = [channel / 255 for pixel in pixels for channel in pixel]
    samples = (ct.c_double * len(values))(*values)
    lab = (ct.c_double * len(values))()
    transform_pixels(transform, samples, lab, len(pixels))
finally:
    delete_transform(transform)
    close_profile(target)
    close_profile(source)

manifest = {
    "file": source_path.name,
    "source_sha256": hashlib.sha256(source_path.read_bytes()).hexdigest(),
    "source_profile_sha256": hashlib.sha256(profile.raw[:-1]).hexdigest(),
    "oracle": "Pillow 13.0.0 wheel, Little CMS 2.19, relative colorimetric double RGB to double ICC Lab D50, no transform optimization",
    "comparison": "CIEDE2000 with kL=kC=kH=1, independent sRGB to Lab D50 from Quanta's normalized RGB samples",
    "max_delta_e00": 0.1,
    "expected_lab": [list(lab[i:i + 3]) for i in range(0, len(lab), 3)],
}
(ROOT / "de00.json").write_text(json.dumps(manifest, indent=2) + "\n")
