import assert from 'node:assert/strict';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { deflateSync } from 'node:zlib';

import { cli } from './projects.mjs';

function pngChunk(name, data = Buffer.alloc(0)) {
  const content = Buffer.concat([Buffer.from(name, 'ascii'), data]);
  let crc = 0xffffffff;
  for (const byte of content) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) {
      crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0);
    }
  }
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length);
  const checksum = Buffer.alloc(4);
  checksum.writeUInt32BE((crc ^ 0xffffffff) >>> 0);
  return Buffer.concat([length, content, checksum]);
}

function makePng(bitDepth, gamma) {
  const width = 512;
  const height = 64;
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = bitDepth;
  header[9] = gamma ? 2 : 0; // RGB for the gamma case, grayscale for packed samples.
  const gammaData = Buffer.alloc(4);
  gammaData.writeUInt32BE(gamma ?? 0); // PNG stores gamma multiplied by 100,000.
  const stride = Math.ceil(width * bitDepth * (gamma ? 3 : 1) / 8) + 1;
  const samples = Buffer.alloc(stride * height);
  for (let row = 0; row < height; row++) {
    for (let sample = 0; sample < stride - 1; sample++) {
      samples[row * stride + sample + 1] = (sample * 37) % 256;
    }
  }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    pngChunk('IHDR', header),
    ...(gamma ? [pngChunk('gAMA', gammaData)] : []),
    pngChunk('IDAT', deflateSync(samples)),
    pngChunk('IEND'),
  ]);
}

const site = resolve(process.argv[2]);
const binary = resolve(process.argv[3]);
// Initialize the same browser module from local bytes without a browser or network.
const bindings = await readFile(join(site, 'wasm/quanta_wasm.js'));
const browser = await import('data:text/javascript;base64,' + bindings.toString('base64'));
await browser.default({ module_or_path: await readFile(join(site, 'wasm/quanta_wasm_bg.wasm')) });

const temp = await mkdtemp(join(tmpdir(), 'quanta-viewer-raster-'));
try {
  for (const { bitDepth, gamma } of [{ bitDepth: 1 }, { bitDepth: 2 }, { bitDepth: 4 }, { bitDepth: 8, gamma: 65000 }]) {
    const source = join(temp, `source-${bitDepth}.png`);
    const document = join(temp, `png-${bitDepth}.quanta`);
    const original = makePng(bitDepth, gamma);
    await writeFile(source, original);
    const { head } = cli(binary, 'open', { document, source });
    const { revision } = cli(binary, 'apply', {
      document,
      base_revision: head,
      edits: [{ action: 'insert', node: { id: 'exposure', type: 'exposure', version: 1, params: { ev: 0.45 } } }],
    });
    const settings = { long_edge: 160 };
    const native = cli(binary, 'render', { document, revision: revision.id, ...settings });

    const manifest = await readFile(join(document, 'manifest.json'), 'utf8');
    const renderer = new browser.ViewerRenderer(JSON.stringify(JSON.parse(manifest).source), original);
    try {
      renderer.setManifest(manifest);
      const frame = renderer.render(JSON.stringify({ revision: revision.id, settings }));
      try {
        const receipt = JSON.parse(frame.receipt);
        assert.deepEqual(receipt.frame, native.frame);
        assert.deepEqual(receipt.settings, native.settings);
        assert.deepEqual(frame.takePixels(), browser.decodePreview(
          await readFile(native.preview.path), native.frame.width, native.frame.height,
        ));
        const matchingFloatDigest = receipt.pixel_digest === native.pixel_digest;
        // The recorded gamma decoder uses platform powf. Its float digest can differ while
        // every quantized display sample agrees.
        if (!gamma) assert.ok(matchingFloatDigest);
        console.log(`PNG ${bitDepth}-bit display parity passed`, { gamma, matchingFloatDigest });
      } finally {
        frame.free();
      }
    } finally {
      renderer.free();
    }
  }
} finally {
  await rm(temp, { recursive: true, force: true });
}
