const assert = require('node:assert/strict');
const { test } = require('node:test');
test('three installed JS packages', () => {
  assert.equal(require('picocolors').createColors(false).green('ok'), 'ok');
  assert.equal(require('is-number')('8'), true);
  assert.equal(require('kind-of')(new Map()), 'map');
});
