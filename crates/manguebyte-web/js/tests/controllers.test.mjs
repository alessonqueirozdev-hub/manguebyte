// Controllers through the JavaScript API: setController schedules the
// record a sampler part reads its `<opcode>_onccN` modulations from, on the
// frame it names, and the part's volume and filter follow.

import { test } from 'node:test';
import assert from 'node:assert/strict';

import { skipWithoutWasm } from './wasm.js';
import { FakeContext, QUANTUM, RATE, make } from './audio-thread.js';

const { KIND, RECORD_SIZE, encodeRecord } = await import('../ring.js');

const peak = (samples) => samples.reduce((top, sample) => Math.max(top, Math.abs(sample)), 0);

/** Serves one SFZ text, whose regions play generated sines. */
function server(text) {
  const bytes = new TextEncoder().encode(text);
  return async (href) => ({
    ok: href === 'https://t.test/s.sfz',
    status: 200,
    arrayBuffer: async () => bytes.slice().buffer,
  });
}

/** Renders quanta until `promise` settles. */
async function settled(context, promise, limit = 200) {
  let done = false;
  promise.then(() => (done = true), () => (done = true));
  for (let quanta = 0; !done && quanta < limit; quanta++) await context.run(1);
  assert.ok(done, 'the promise never settled');
  return promise;
}

const seconds = (s) => Math.round(s * RATE);

test('the controller record is the Rust side\'s: kind 7, the number and the value', () => {
  assert.equal(KIND.controller, 7);
  const bytes = new Uint8Array(RECORD_SIZE);
  const view = new DataView(bytes.buffer);
  encodeRecord(view, 0, { frame: 9, kind: KIND.controller, part: 3, channel: 5, param: 300, value: 0.25 });
  assert.deepEqual([...bytes.subarray(8, 16)], [7, 0, 3, 0, 0, 5, 0, 0]);
  assert.equal(view.getUint32(20, true), 300);
  assert.equal(view.getFloat64(24, true), 0.25);
});

test('setController moves what an SFZ instrument binds to a controller', { skip: skipWithoutWasm }, async () => {
  const context = new FakeContext(0);
  const engine = await make(context);
  try {
    await engine.createPart(0, 'sampler', 'none');
    // The part plays the samples as they are: no loudness normalisation to
    // glide the level meanwhile.
    engine.setParam(0, 'sampler.normalize', 0);
    await context.run(1);
    const fetch = server('<control> set_hdcc300=1\n<region> sample=*sine amplitude=0 amplitude_oncc300=100 ampeg_release=0.05\n');
    await settled(context, engine.loadSfz(0, 'https://t.test/s.sfz', { fetch }));
    const t = context.currentTime;
    engine.noteOn(0, 69, 1, t + 0.01);
    engine.setController(0, 300, 0.25, t + 0.12);
    engine.setController(0, 300, 1, t + 0.24);
    const { left } = await context.run(Math.ceil(0.4 / (QUANTUM / RATE)));
    const before = peak(left.subarray(seconds(0.06), seconds(0.11)));
    const quarter = peak(left.subarray(seconds(0.16), seconds(0.23)));
    const again = peak(left.subarray(seconds(0.28), seconds(0.38)));
    assert.ok(before > 0.05, `${before}`);
    assert.ok(Math.abs(quarter / before - 0.25) < 0.02, `${quarter / before}`);
    assert.ok(Math.abs(again / before - 1) < 0.02, `${again / before}`);
    assert.equal((await engine.stats()).unrouted, 0);
    await engine.close();
  } finally {
    engine.release();
  }
});

test('a controller of a MIDI number keeps the precision it was given', { skip: skipWithoutWasm }, async () => {
  const context = new FakeContext(0);
  const engine = await make(context);
  try {
    await engine.createPart(0, 'sampler', 'none');
    engine.setParam(0, 'sampler.normalize', 0);
    await context.run(1);
    const fetch = server('<region> sample=*sine amplitude=0 amplitude_oncc1=100\n');
    await settled(context, engine.loadSfz(0, 'https://t.test/s.sfz', { fetch }));
    const t = context.currentTime;
    engine.setController(0, 1, 1, t);
    engine.noteOn(0, 69, 1, t + 0.01);
    engine.setController(0, 1, 0.3, t + 0.12);
    const { left } = await context.run(Math.ceil(0.3 / (QUANTUM / RATE)));
    const whole = peak(left.subarray(seconds(0.06), seconds(0.11)));
    const third = peak(left.subarray(seconds(0.2), seconds(0.28)));
    // 0.3 is not a multiple of 1/127: 38/127 would be 0.2992.
    assert.ok(Math.abs(third / whole - 0.3) < 0.002, `${third / whole}`);
    await engine.close();
  } finally {
    engine.release();
  }
});

test('setController refuses what is not a controller and a part that has none leaves it unrouted', { skip: skipWithoutWasm }, async () => {
  const context = new FakeContext(0);
  const engine = await make(context);
  try {
    assert.throws(() => engine.setController(0, 512, 0.5), /from 0 to 511/);
    assert.throws(() => engine.setController(0, -1, 0.5), /from 0 to 511/);
    assert.throws(() => engine.setController(0, 1.5, 0.5), /from 0 to 511/);
    assert.throws(() => engine.setController(0, 74, Number.NaN), /must be a number/);
    assert.throws(() => engine.setController(0, 74, '0.5'), /must be a number/);
    assert.throws(() => engine.setController(0, 74, 0.5, undefined, 16), /from 0 to 15/);
    assert.throws(() => engine.setController(0, 74, 0.5, undefined, -1), /from 0 to 15/);
    assert.throws(() => engine.setController(0, 74, 0.5, undefined, 1.5), /from 0 to 15/);
    await engine.createPart(0, 'synth');
    engine.setController(0, 74, 0.5, 0.01);
    engine.setController(0, 64, 1, 0.01, 3);
    await context.run(8);
    const stats = await engine.stats();
    assert.equal(stats.unrouted, 2);
    assert.equal(stats.ignored, 0);
    await engine.close();
  } finally {
    engine.release();
  }
});
