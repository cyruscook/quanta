"""Build an original linear RGB patch chart and its independent Little CMS reference."""
import hashlib
import io
import json
import struct
from pathlib import Path
from PIL import Image, ImageCms

root = Path(__file__).resolve().parent
assert ImageCms.core.littlecms_version == "2.19"
srgb = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB"))
profile = bytearray(srgb.tobytes())
# Fix the header time and leave the optional profile ID unset.
profile[24:36] = struct.pack(">6H", 2026, 1, 1, 0, 0, 0)
profile[84:100] = bytes(16)
# Replace each channel transfer curve with a unit-gamma ICC curve.
offset = len(profile)
curve = b"curv" + bytes(4) + struct.pack(">IH", 1, 256)
profile.extend(curve + bytes(2))
struct.pack_into(">I", profile, 0, len(profile))
for i in range(struct.unpack_from(">I", profile, 128)[0]):
    tag = 132 + 12 * i
    if profile[tag:tag + 4] in (b"rTRC", b"gTRC", b"bTRC"):
        struct.pack_into(">II", profile, tag + 4, offset, len(curve))
im = Image.new("RGB", (6, 1))
im.putdata([(0, 0, 0), (18, 18, 18), (64, 128, 192), (127, 32, 10), (255, 0, 0), (255, 255, 255)])
converted = ImageCms.profileToProfile(im, ImageCms.ImageCmsProfile(io.BytesIO(profile)), srgb,
                                      renderingIntent=ImageCms.Intent.RELATIVE_COLORIMETRIC)
cases = []
for filename, embedded in [('linear-rgb.png', profile), ('invalid-rgb.png', profile[:48])]:
    path = root / filename
    im.save(path, icc_profile=bytes(embedded))
    cases.append(dict(file=filename, sha256=hashlib.sha256(path.read_bytes()).hexdigest()))
manifest = dict(credit="Quanta contributors", license="CC0-1.0", revision=1, source="generate.py",
                oracle="Pillow 13.0.0, Little CMS 2.19, relative colorimetric RGB8",
                request="Decode embedded ICC to the display sRGB working encoding",
                expected_rgb8=list(converted.get_flattened_data()), tolerance_codes=1, cases=cases)
(root / "cases.json").write_text(json.dumps(manifest, indent=2) + "\n")
