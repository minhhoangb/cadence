const assert = require('node:assert/strict');
const L = require('../src/notebook-layout.js');
const base = { id: 'a', x: 0, y: 0, w: 400, h: 100 };
assert.deepEqual(L.changeBox(base, 'move', 10000, -200, 800, 80), { ...base, x: 400, y: 0 });
assert.deepEqual(L.changeBox(base, 'resize', -1000, -1000, 800, 240), { ...base, w: 200, h: 240 });
const overlaps = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
const arranged = L.resolve([base, { id: 'b', x: 0, y: 40, w: 400, h: 300 }, { id: 'c', x: 420, y: 0, w: 380, h: 80 }], 800, 'b');
assert.equal(arranged.find(box => box.id === 'b').y, 40, 'Dragged frame retains its intended position');
assert.equal(arranged.find(box => box.id === 'a').y, 356);
assert.equal(arranged.find(box => box.id === 'c').y, 0, 'Independent columns must not shift');
for (const a of arranged) for (const b of arranged) if (a !== b) assert(!overlaps(a, b));
assert.equal(base.y, 0, 'Geometry helpers must not mutate source data');
const tall = L.resolve(Array.from({ length: 4 }, (_, index) => ({ id: 'tall' + index, x: 0, y: 0, w: 300, h: 100000 })), 300);
assert.doesNotThrow(() => L.validateLayouts({ writing: Object.fromEntries(tall.map(box => [box.id, { ...box, x: 0, w: 1 }])) }), 'Computed layout of valid long content must remain saveable');
const layout = { writing: { 'block:a': { x: 0.3, y: 210, w: 0.6, h: 400 } }, goals: {}, library: {} };
assert.deepEqual(L.validateLayouts(layout), layout);
assert.deepEqual(L.validateLayouts(undefined), {});
for (const box of [{x:0,y:0,w:0,h:100},{x:0.9,y:0,w:0.5,h:100},{x:NaN,y:0,w:1,h:100},{x:0,y:-1,w:1,h:100},{x:0,y:0,w:1,h:Infinity}]) {
  assert.throws(() => L.validateLayouts({ writing: { a: box } }), /Invalid/);
}
console.log('Notebook layout passed: geometry bounds, natural-height minimum, overlap resolution and persisted layout validation.');
