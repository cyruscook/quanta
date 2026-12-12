import assert from 'node:assert/strict';
import test from 'node:test';
import { studioReviewUrl } from '../../viewer/mcp/bridge.js';

const project = 'a'.repeat(64);
const review = 'b'.repeat(64);
const fragment = `#review?project=${project}&name=A%20%26%20%C3%A9%2Equanta&review=${review}`;
const base = 'https://quantaedit.com/studio/local';
const valid = { project_id: project, project_name: 'A & é.quanta', review: { id: review }, fragment, url: base + fragment };

test('the direct anchor and MCP open-link accept only the bound Studio comparison', () => {
  assert.equal(studioReviewUrl(valid), valid.url);
  for (const origin of ['https://other.invalid/studio/local', 'https://user@quantaedit.com/studio/local',
    'https://quantaedit.com/studio', base + '/', base + '?other']) {
    assert.equal(studioReviewUrl({ ...valid, url: origin + fragment }), null);
  }
  for (const malformed of [fragment + '&token=x', fragment + '&name=x', fragment.replace(project, review),
    fragment.replace(review, project), fragment.replace('A%20', 'B%20'), '#review?']) {
    assert.equal(studioReviewUrl({ ...valid, url: base + malformed, fragment: malformed }), null);
  }
  for (const name of ['folder/file', 'folder\\file']) {
    const hash = `#review?project=${project}&name=${encodeURIComponent(name)}&review=${review}`;
    assert.equal(studioReviewUrl({ ...valid, project_name: name, url: base + hash, fragment: hash }), null);
  }
});
