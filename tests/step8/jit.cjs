const assert = require('node:assert/strict');
function sum(x) { return x.a + x.b; }
%PrepareFunctionForOptimization(sum);
const first = {a: 19, b: 23};
for (let i = 0; i < 10000; i++) assert.equal(sum(first), 42);
%OptimizeFunctionOnNextCall(sum);
assert.equal(sum(first), 42);
assert.equal(sum({b: 23, c: 0, a: 19}), 42);
%PrepareFunctionForOptimization(sum);
%OptimizeFunctionOnNextCall(sum);
assert.equal(sum(first), 42);
console.log('optimize, deoptimize, optimize: 42');
