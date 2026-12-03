"""Shared release checks for the native CLI."""
import json
import struct
import subprocess
import zlib


def cli(exe, document, command, *, env=None, **kw):
    argv = exe if isinstance(exe, list) else [exe]
    proc = subprocess.run([*argv, command, "--json", "-"], capture_output=True, text=True, env=env,
                          input=json.dumps({"document": str(document), **kw}), timeout=180)
    if proc.returncode:
        raise RuntimeError(f"{command}: {proc.stdout} {proc.stderr}")
    return json.loads(proc.stdout)


def decode_png(path):
    """Read the release fixture's RGBA8, noninterlaced PNG with the standard library."""
    data = path.read_bytes()
    assert data.startswith(b"\x89PNG\r\n\x1a\n")
    position = 8
    compressed = bytearray()
    while position < len(data):
        length, kind = struct.unpack_from(">I4s",data,position)
        block = data[position+8:position+8+length]
        crc, = struct.unpack_from(">I",data,position+8+length)
        assert zlib.crc32(kind+block) == crc
        position += 12+length
        if kind == b"IHDR":
            width,height,depth,color,compression,filter_type,interlace = struct.unpack(">IIBBBBB",block)
            assert (depth,color,compression,filter_type,interlace) == (8,6,0,0,0)
        elif kind == b"IDAT":
            compressed.extend(block)
        elif kind == b"IEND":
            break
    scanlines = zlib.decompress(compressed)
    stride = 4*width
    assert len(scanlines) == (stride+1)*height
    previous = bytearray(stride)
    pixels = bytearray()
    for pos in range(0,len(scanlines),stride+1):
        method = scanlines[pos]
        row = bytearray(scanlines[pos+1:pos+1+stride])
        for i in range(stride):
            a = row[i-4] if i>=4 else 0
            b = previous[i]
            c = previous[i-4] if i>=4 else 0
            estimate = a+b-c
            paeth = min((a,b,c), key=lambda value: abs(estimate-value))
            row[i] = (row[i] + (0,a,b,(a+b)//2,paeth)[method]) & 255
        pixels.extend(row)
        previous = row
    return width,height,pixels
