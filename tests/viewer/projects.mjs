import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFile, cp, mkdir, readFile, readdir, rm } from 'node:fs/promises';
import { basename, join, relative } from 'node:path';
import { ProjectStorage } from '../../viewer/storage.js';

export const digest = bytes => createHash('sha256').update(bytes).digest('hex');
export const objectPath = id => join('objects', 'sha256', id.slice(0, 2), id.slice(2, 4), id);

export function readProject(folder) {
  const handle = path => ({
    name: basename(path),
    queryPermission: async () => 'granted',
    getDirectoryHandle: async part => handle(join(path, part)),
    getFileHandle: async part => ({
      async getFile() {
        try {
          return new File([await readFile(join(path, part))], part);
        } catch (error) {
          if (error.code === 'ENOENT') throw new DOMException('Missing file', 'NotFoundError');
          throw error;
        }
      },
    }),
  });
  return new ProjectStorage({ pickDirectory: async () => handle(folder), indexedDB: null }).openFolder();
}

export function cli(binary, command, input, env = process.env) {
  try {
    return JSON.parse(execFileSync(binary, [command, '--json', '-'], {
      input: JSON.stringify(input), encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], env,
    }));
  } catch (error) {
    throw new Error(`Native ${command} failed: ${error.stderr || error.stdout || error.message}`, { cause: error });
  }
}

function node(id, type, params, extra = {}) {
  return { action: 'insert', node: { id, type, version: 1, params, ...extra } };
}

// Search only revision identity inputs. The real CLI creates the colliding revisions.
function collidingIds(parent, recipeDigest) {
  const prefixes = new Map();
  for (let index = 0; index < 100_000; index++) {
    const nodeId = `contrast-${index}`;
    const id = digest(JSON.stringify([1, parent, recipeDigest, [nodeId]]));
    const prefix = id.slice(0, 7);
    if (prefixes.has(prefix)) return [prefixes.get(prefix), { id, nodeId }];
    prefixes.set(prefix, { id, nodeId });
  }
  throw new Error('Could not generate the seven-character revision-prefix collision');
}

export async function stageProject(binary, repository, directory, format, { includeRemoval = false } = {}) {
  const paths = {
    jpeg: 'benchmarks/agentic-drive/cases/photo-01/photo-01-source.jpg',
    png: 'tests/fixtures/segmentation-final/apollo11-earth.png',
    png16: 'tests/fixtures/pngsuite/basn6a16.png',
    icc: 'tests/fixtures/icc/linear-rgb.png',
    orientation: 'tests/fixtures/orientation/portrait-6.jpg',
  };
  await mkdir(directory, { recursive: true });
  const input = join(repository, paths[format]);
  const source = join(directory, basename(input));
  await copyFile(input, source);
  const document = join(directory, `${format}.quanta`);
  const call = (command, input) => cli(binary, command, { document, ...input });
  const root = call('open', { source }).head;
  await rm(source);
  const edit = (base_revision, ...edits) => call('apply', { base_revision, edits }).revision;
  const save = (revision, expected_head) => call('save', { revision, expected_head });
  const render = (revision, settings = {}) => call('render', { revision, ...settings });

  // The coastal original was supplied sideways and has no EXIF orientation.
  const base = format === 'jpeg' ? edit(root, node('upright', 'rotate', { degrees: -90 })).id : root;
  const brighter = edit(base, node('brighter', 'exposure', { ev: format === 'jpeg' ? 0.2 : 0.45 }));
  const darker = edit(base, node('darker', 'exposure', { ev: -0.55 }));
  let selected = brighter;
  let mask;
  let collision;
  let changedGeometry;
  let retouch;
  let removed;

  if (format === 'png') {
    const selection = JSON.parse(await readFile(join(repository, 'tests/fixtures/segmentation-final/manifest.json')));
    const reference = selection.cases[0];
    const frame = render(base).frame;
    const materialized = call('segment', {
      ...reference.normalized_request, revision: base, frame: frame.id, idempotency_key: 'viewer-earth-mask',
    });
    mask = materialized.mask_ids[0];
    assert.ok(materialized.metadata.raster_digest);
    selected = edit(base, node('visible-earth', 'exposure', { ev: 0.65 }, { mask }));
    collision = collidingIds(base, brighter.recipe_digest);
    const firstCollision = edit(base, node(collision[0].nodeId, 'exposure', { ev: 0.45 }));
    assert.equal(firstCollision.id, collision[0].id);
    changedGeometry = edit(selected.id, node('crop-earthrise', 'crop', { x: 40, y: 30, width: 240, height: 190 }));
    retouch = edit(base, node('repair', 'clone', {
      frame: frame.id, source: [156.5, 158.5], target: [93.5, 173.5],
      sample_revision: darker.id, radius: 7.5,
    }));
    if (includeRemoval) {
      const target = call('mask', { frame: frame.id, geometry: {
        type: 'rectangle', x: 151, y: 96, width: 5, height: 7, feather: 1,
      } }).mask.id;
      const removal = edit(base, node('remove-spot', 'remove', {
        sampling_mask: mask, guides: [[[144.5, 101.5], [161.5, 101.5]]],
      }, { mask: target }));
      removed = edit(removal.id, node('crop-removal', 'crop', { x: 120, y: 74, width: 80, height: 62 }));
    }
  }

  save(darker.id, root);
  return {
    base, selected: selected.id, saved: darker.id, document, mask, collision,
    changedGeometry: changedGeometry?.id, retouch: retouch?.id, removed: removed?.id,
    render,
    async reference(revision, settings) {
      const oracle = await snapshot({ document }, join(directory, 'reference.quanta'));
      return call('render', { document: oracle, revision, ...settings });
    },
    addFollowup() {
      const followup = edit(selected.id, node('follow-up', 'saturation', { factor: 0.75 }));
      assert.equal(followup.parent, selected.id);
      if (collision) {
        const latest = edit(base, node(collision[1].nodeId, 'exposure', { ev: 0.45 }));
        assert.equal(latest.id, collision[1].id);
      }
      return followup.id;
    },
    labelRevision: (revision, label) => call('label', { revision, label }).revision,
    saveFollowup: revision => save(revision, darker.id),
    hasSaved: () => call('describe', {}).head,
  };
}

export async function snapshot(project, folder, { includeCache = false } = {}) {
  await cp(project.document, folder, {
    recursive: true,
    filter: path => {
      const top = relative(project.document, path).split('/')[0];
      return top !== '.lock' && (top !== 'cache' || includeCache);
    },
  });
  return folder;
}

export async function fingerprintTree(directory) {
  const result = {};
  async function walk(path) {
    for (const entry of await readdir(path, { withFileTypes: true })) {
      const child = join(path, entry.name);
      if (entry.isDirectory()) await walk(child);
      else if (entry.isFile()) result[relative(directory, child)] = digest(await readFile(child));
    }
  }
  await walk(directory);
  return result;
}
