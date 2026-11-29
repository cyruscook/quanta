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

test('guided requests keep the whole target and build ordered mask pairs on the reviewed frame', () => {
  const project = {
    name: 'photo.quanta',
    manifest: { frames: {}, revisions: { reviewed: { recipe: { operations: [] } } } },
  };
  const slot = {
    id: 'reviewed', longEdge: 576,
    frame: { receipt: { frame: { id: 'observed', width: 384, height: 576 } } },
  };
  const triangle = (x, y) => [[x, y], [x + 10, y], [x, y + 10]];
  const shapes = {
    target: [triangle(0, 40)], sampling: [triangle(50, 50)], protection: [triangle(0, 40)],
    guide: [[[2, 40], [3, 41]]],
  };
  const first = { target: [triangle(0, 40)], sampling: [triangle(40, 0), triangle(50, 0)] };
  const second = { target: [triangle(3, 41)], sampling: [triangle(60, 0)] };
  const message = removeRequest({ project, slot, shapes, grain: 0.4, donorRegions: [first, second] });
  const steps = message.split('\n\n').filter(step => step.startsWith('quanta '));
  const bodies = steps.map(step => JSON.parse(step.slice(step.indexOf('\n'))));
  assert.deepEqual(bodies[0], { document: project.name, revision: 'reviewed', long_edge: 576 });
  const maskBodies = bodies.slice(1, -2);
  assert.ok(maskBodies.every(body => body.document === project.name && body.frame === '<FRAME_ID>'));
  assert.deepEqual(maskBodies.map(body => body.geometry), [
    ...[shapes.target[0], shapes.sampling[0], shapes.protection[0], first.target[0], ...first.sampling]
      .map(points => ({ type: 'polygon', points })),
    { type: 'combine', operation: 'union', left: '<REGION_1_DONOR_MASK_ID_PART_1>', right: '<REGION_1_DONOR_MASK_ID_PART_2>' },
    { type: 'polygon', points: second.target[0] },
    { type: 'polygon', points: second.sampling[0] },
  ]);
  const maskOutputs = steps.slice(1, -2).map(step => step.split('\n')[0].split('mask.id as ')[1]);
  assert.deepEqual(maskOutputs, [
    '<TARGET_MASK_ID>', '<DONOR_MASK_ID>', '<PROTECTION_MASK_ID>', '<REGION_1_TARGET_MASK_ID>',
    '<REGION_1_DONOR_MASK_ID_PART_1>', '<REGION_1_DONOR_MASK_ID_PART_2>', '<REGION_1_DONOR_MASK_ID>',
    '<REGION_2_TARGET_MASK_ID>', '<REGION_2_DONOR_MASK_ID>',
  ]);
  assert.deepEqual(bodies.at(-2), {
    document: project.name,
    base_revision: 'reviewed',
    edits: [{ action: 'insert', node: {
      id: 'remove', type: 'remove', version: 2, mask: '<TARGET_MASK_ID>',
      params: {
        grain: 0.4, sampling_mask: '<DONOR_MASK_ID>', protection_mask: '<PROTECTION_MASK_ID>',
        frame: '<FRAME_ID>', guides: shapes.guide,
        donor_regions: [
          { target_mask: '<REGION_1_TARGET_MASK_ID>', sampling_mask: '<REGION_1_DONOR_MASK_ID>' },
          { target_mask: '<REGION_2_TARGET_MASK_ID>', sampling_mask: '<REGION_2_DONOR_MASK_ID>' },
        ],
      },
    } }],
  });
});
