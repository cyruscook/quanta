import assert from 'node:assert/strict';
import test from 'node:test';

import { framePoint, removeRequest } from '../../viewer/remove-author.js';

test('drawing coordinates follow the fitted portrait grid through CSS resizing', () => {
  const frame = { width: 384, height: 576 };
  assert.deepEqual(framePoint(150, 175, { left: 102, top: 31, width: 192, height: 288 }, frame), [96, 288]);
  assert.deepEqual(framePoint(80, 112, { left: 56, top: 40, width: 96, height: 144 }, frame), [96, 288]);
  assert.deepEqual(framePoint(0, 999, { left: 56, top: 40, width: 96, height: 144 }, frame), [0, 575.999]);
});

test('retained target-only requests omit optional inputs and use a fresh operation ID', () => {
  const project = {
    name: 'photo.quanta',
    manifest: {
      frames: { observed: {} },
      revisions: { reviewed: { recipe: { operations: [{ id: 'remove' }, { id: 'remove-2' }] } } },
    },
  };
  const slot = {
    id: 'reviewed',
    frame: { receipt: { frame: { id: 'observed', width: 384, height: 576 } } },
  };
  const target = [[20, 40], [30, 40], [20, 50]];
  const shapes = { guide: [], target: [target], sampling: [], protection: [] };
  const message = removeRequest({ project, slot, shapes, grain: 1 });
  const steps = message.split('\n\n').filter(step => step.startsWith('quanta '));
  assert.equal(steps.length, 3);
  const [mask, apply, render] = steps.map(step => JSON.parse(step.slice(step.indexOf('\n'))));
  assert.deepEqual(mask, {
    document: project.name, frame: 'observed', geometry: { type: 'polygon', points: target },
  });
  assert.deepEqual(apply, {
    document: project.name,
    base_revision: 'reviewed',
    edits: [{
      action: 'insert',
      node: { id: 'remove-3', type: 'remove', version: 1, mask: '<TARGET_MASK_ID>', params: { grain: 1 } },
    }],
  });
  assert.deepEqual(render, { document: project.name, revision: '<CANDIDATE_REVISION_ID>' });
});
