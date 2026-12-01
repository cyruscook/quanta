import assert from 'node:assert/strict';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { deflateSync } from 'node:zlib';

import { cli, readProject } from './projects.mjs';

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

function makePng(bitDepth, gamma, sampleAt = sample => (sample * 37) % 256) {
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
      samples[row * stride + sample + 1] = sampleAt(sample, row);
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

async function checkRemoval(version) {
  const source = join(temp, 'blemish.png');
  const document = join(temp, `blemish-v${version}.quanta`);
  const original = makePng(8, null, (x, y) => (
    x >= 210 && x < 228 && y >= 27 && y < 35 ? 215 : 74 + x % 5 + y % 3
  ));
  await writeFile(source, original);
  const { head } = cli(binary, 'open', { document, source });
  const base = cli(binary, 'render', { document, revision: head });
  const mask = geometry => cli(binary, 'mask', { document, frame: base.frame.id, geometry }).mask.id;
  const target = mask({ type: 'rectangle', x: 210, y: 27, width: 18, height: 8, feather: 0 });
  const protection = mask({ type: 'rectangle', x: 217, y: 30, width: 2, height: 2, feather: 0 });
  const sampling = mask({ type: 'luminance_range', min: 0, max: 0.2, feather: 0, upstream_revision: head });
  const params = {
    sampling_mask: sampling, protection_mask: protection, guides: [[[202.5, 31.5], [238.5, 31.5]]], grain: 0.85,
  };
  if (version === 2) {
    const rectangle = (x, y, width, height) => mask({ type: 'rectangle', x, y, width, height, feather: 0 });
    params.donor_regions = [
      { target_mask: rectangle(210, 27, 9, 8), sampling_mask: rectangle(166, 16, 38, 28) },
      { target_mask: rectangle(219, 27, 9, 8), sampling_mask: rectangle(234, 16, 38, 28) },
    ];
  }
  const { revision } = cli(binary, 'apply', {
    document,
    base_revision: head,
    edits: [{ action: 'insert', node: {
      id: 'clear-blemish', type: 'remove', version, mask: target, params,
    } }],
  });
  const settings = { long_edge: 256 };
  const native = cli(binary, 'render', { document, revision: revision.id, ...settings });
  const unchanged = cli(binary, 'render', { document, revision: head, ...settings });
  assert.notEqual(native.pixel_digest, unchanged.pixel_digest);
  const destination = join(temp, `blemish-v${version}-repaired.png`);
  const encoding = { format: 'png' };
  const exported = cli(binary, 'export', { document, revision: revision.id, destination, ...encoding });
  const { manifestText: manifest } = await readProject(document);
  assert.deepEqual(JSON.parse(browser.exportDimensions(manifest, revision.id)), {
    width: exported.frame.width,
    height: exported.frame.height,
  });
  const renderer = new browser.ViewerRenderer(JSON.stringify(JSON.parse(manifest).source), original);
  try {
    renderer.setManifest(manifest);
    const frame = renderer.render(JSON.stringify({ revision: revision.id, settings }));
    try {
      const receipt = JSON.parse(frame.receipt);
      assert.deepEqual(receipt.frame, native.frame);
      assert.equal(receipt.pixel_digest, native.pixel_digest);
      assert.deepEqual(frame.takePixels(), browser.decodePreview(
        await readFile(native.preview.path), native.frame.width, native.frame.height,
      ));
    } finally {
      frame.free();
    }
    const output = renderer.exportImage(JSON.stringify({ revision: revision.id, profile: 'srgb', encoding }));
    try {
      assert.equal(JSON.parse(output.receipt).pixel_digest, exported.pixel_digest);
      assert.deepEqual(output.takeBytes(), new Uint8Array(await readFile(destination)));
    } finally {
      output.free();
    }
  } finally {
    renderer.free();
  }
  console.log(`Remove v${version} preview and full-resolution PNG export parity passed`);
}

try {
  for (const { bitDepth, gamma, filmic } of [
    { bitDepth: 1 }, { bitDepth: 2 }, { bitDepth: 4 }, { bitDepth: 8, gamma: 65000 },
    { bitDepth: 8, gamma: 100000, filmic: true },
  ]) {
    const name = filmic ? 'filmic' : `png-${bitDepth}`;
    const source = join(temp, `${name}.png`);
    const document = join(temp, `${name}.quanta`);
    const original = makePng(bitDepth, gamma);
    await writeFile(source, original);
    const { head } = cli(binary, 'open', {
      document, source, ...(filmic ? { interpretation: 'scene-linear-srgb-v1' } : {}),
    });
    const edits = [{ action: 'insert', node: { id: 'exposure', type: 'exposure', version: 1, params: { ev: 0.45 } } }];
    if (filmic) edits.push({ action: 'insert', node: {
      id: 'filmic', type: 'filmic_rgb', version: 1, params: { white_ev: 5, highlight_desaturation: 0.5 },
    } });
    const { revision } = cli(binary, 'apply', {
      document,
      base_revision: head,
      edits,
    });
    const settings = { long_edge: 160 };
    const native = cli(binary, 'render', { document, revision: revision.id, ...settings });
    if (filmic) assert.equal(native.settings.view, 'filmic-rgb-v1');

    const { manifestText: manifest } = await readProject(document);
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
        if (!gamma || filmic) assert.ok(matchingFloatDigest);
        console.log(`${name} display parity passed`, { gamma, matchingFloatDigest });
      } finally {
        frame.free();
      }
    } finally {
      renderer.free();
    }
  }
  await checkRemoval(1);
  await checkRemoval(2);
} finally {
  await rm(temp, { recursive: true, force: true });
}
