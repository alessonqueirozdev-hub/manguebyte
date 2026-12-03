// Tunings through the JavaScript API: encodeTuning writes the messages the
// Rust side reads (the same golden bytes, tests/tuning.rs checks Rust
// writes them), and setTuning plays a part in the tuning it describes,
// measured by what the worklet's engine says each key sounds and by the
// pitch of a sine it plays.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { skipWithoutWasm } from './wasm.js';
import { FakeContext, QUANTUM, RATE, make } from './audio-thread.js';

const { CHAIN, TEMPERAMENTS, TUNING_HEADER_BYTES, encodeTuning } = await import('../engine.js');

const hex = (bytes) => Buffer.from(bytes).toString('hex');

const golden = new Map(
  readFileSync(new URL('./fixtures/tuning-golden.hex', import.meta.url), 'utf8')
    .split('\n')
    .filter((line) => line !== '' && !line.startsWith('#'))
    .map((line) => line.split(' ')),
);

const SCL = '! a\nx\n 1\n 2/1\n';
const KBM = '2\n0\n127\n60\n60\n261.625565\n1\n0\nx\n';
const SYSEX = [0xf0, 0x7f, 0x7f, 0x08, 0x02, 0x00, 0x01, 69, 69, 0x40, 0x00, 0xf7];

test('encodeTuning writes the bytes the Rust side writes', () => {
  const cases = {
    default: null,
    equal_19: { equal: 19 },
    equal_13_tritave: { equal: 13, period: 1901.955, referenceKey: 60, referenceHz: 261.6, transpose: -1, detune: 5 },
    werckmeister_iii_on_d_at_415: { temperament: 'werckmeister_iii', key: 'D', referenceHz: 415 },
    scala_with_mapping: { scala: SCL, mapping: KBM },
    scala_alone: { scala: SCL },
    mts: { mts: SYSEX },
  };
  assert.deepEqual([...golden.keys()], Object.keys(cases));
  for (const [name, tuning] of Object.entries(cases)) {
    assert.equal(hex(encodeTuning(tuning)), golden.get(name), name);
  }
  // Text and bytes are the same thing; a pitch class is a number or a name.
  const bytes = new TextEncoder().encode(SCL);
  assert.equal(hex(encodeTuning({ scala: bytes })), golden.get('scala_alone'));
  assert.equal(hex(encodeTuning({ temperament: 'werckmeister_iii', key: 2, referenceHz: 415 })), golden.get('werckmeister_iii_on_d_at_415'));
  assert.equal(hex(encodeTuning({ temperament: 'just', key: 'Bb' })).slice(0, 6), '02070a');
  assert.equal(TEMPERAMENTS.length, 8);
  // Reference alone is the usual scale at another pitch.
  const baroque = encodeTuning({ referenceHz: 415 });
  assert.equal(baroque.length, TUNING_HEADER_BYTES);
  assert.equal(baroque[0], 1);
  assert.equal(new DataView(baroque.buffer).getUint32(4, true), 12);
});

test('encodeTuning refuses what cannot mean one tuning', () => {
  assert.throws(() => encodeTuning(7), /null or an object/);
  assert.throws(() => encodeTuning({ equal: 19, temperament: 'just' }), /one of equal, temperament, scala and mts/);
  assert.throws(() => encodeTuning({ temperament: 'meantone' }), /no temperament meantone/);
  assert.throws(() => encodeTuning({ temperament: 'just', key: 'H' }), /no pitch class/);
  assert.throws(() => encodeTuning({ temperament: 'just', key: 12 }), /whole number from 0 to 11/);
  assert.throws(() => encodeTuning({ equal: 0 }), /whole number from 1/);
  assert.throws(() => encodeTuning({ equal: 19.5 }), /whole number/);
  assert.throws(() => encodeTuning({ equal: 19, period: -1 }), /above 0 cents/);
  assert.throws(() => encodeTuning({ equal: 19, colour: 1 }), /no setting colour/);
  assert.throws(() => encodeTuning({ scala: SCL, mapping: KBM, referenceHz: 415 }), /brings its own reference/);
  assert.throws(() => encodeTuning({ scala: SCL, mapping: KBM, referenceKey: 60 }), /brings its own reference/);
  assert.throws(() => encodeTuning({ mts: SYSEX, detune: 3 }), /takes no reference/);
  assert.throws(() => encodeTuning({ temperament: 'just', period: 1200 }), /setting of equal/);
  assert.throws(() => encodeTuning({ equal: 12, key: 3 }), /setting of temperament/);
  assert.throws(() => encodeTuning({ equal: 12, mapping: KBM }), /setting of scala/);
  assert.throws(() => encodeTuning({ referenceHz: 0 }), /above 0/);
  assert.throws(() => encodeTuning({ referenceHz: Number.NaN }), /must be a number/);
  assert.throws(() => encodeTuning({ referenceKey: 128 }), /from 0 to 127/);
  assert.throws(() => encodeTuning({ scala: 3 }), /text or bytes/);
});

/** The frequency of a sine in `samples`, by its upward zero crossings. */
function frequencyOf(samples) {
  const crossings = [];
  for (let i = 1; i < samples.length; i++) {
    if (samples[i - 1] < 0 && samples[i] >= 0) {
      crossings.push(i - 1 + -samples[i - 1] / (samples[i] - samples[i - 1]));
    }
  }
  assert.ok(crossings.length > 20, `${crossings.length} cycles`);
  return ((crossings.length - 1) * RATE) / (crossings.at(-1) - crossings[0]);
}

test('setTuning gives a part the tuning, and keyFrequency says what its keys sound', { skip: skipWithoutWasm }, async () => {
  const context = new FakeContext(0);
  const engine = await make(context);
  try {
    assert.equal(engine.revision, 1);
    await engine.createPart(0, 'synth');
    await engine.createPart(1, 'drums', 'none');
    const near = (a, b, why) => assert.ok(Math.abs(a - b) < 1e-6, `${why}: ${a} is not ${b}`);
    near(await engine.keyFrequency(0, 69), 440, 'the usual tuning');
    await engine.setTuning(0, { equal: 19 });
    near(await engine.keyFrequency(0, 88), 880, '19 steps to the octave');
    await engine.setTuning(0, { temperament: 'pythagorean' });
    near((await engine.keyFrequency(0, 67)) / (await engine.keyFrequency(0, 60)), 1.5, 'a pure fifth');
    await engine.setTuning(0, { referenceHz: 415 });
    near(await engine.keyFrequency(0, 69), 415, 'baroque pitch');
    await engine.setTuning(0, { scala: '! major\nthe major scale\n 7\n 9/8\n 5/4\n 4/3\n 3/2\n 5/3\n 15/8\n 2/1\n' });
    near((await engine.keyFrequency(0, 64)) / (await engine.keyFrequency(0, 60)), 1.5, 'a Scala scale');
    await engine.setTuning(0, null);
    await engine.setTuning(0, { mts: SYSEX });
    near(await engine.keyFrequency(0, 69), 440 * 2 ** (0.5 / 12), 'MTS: a quarter tone up');
    near(await engine.keyFrequency(0, 70), 440 * 2 ** (1 / 12), 'and the next key where it was');
    await engine.setTuning(0, null);
    near(await engine.keyFrequency(0, 81), 880, 'the usual tuning again');
    assert.ok(Number.isNaN(await engine.keyFrequency(9, 69)), 'no such part');
    assert.ok(Number.isNaN(await engine.keyFrequency(0, 128)), 'no such key');

    // A tuning that cannot be made says why; the part keeps what it had.
    await engine.setTuning(0, { equal: 19 });
    await assert.rejects(engine.setTuning(0, { scala: 'not a scale' }), /setTuning: \.scl/);
    near(await engine.keyFrequency(0, 88), 880, 'still 19 steps');
    await assert.rejects(engine.setTuning(1, { equal: 19 }), /drums, which have no tuning/);
    await assert.rejects(engine.setTuning(9, { equal: 19 }), /no such part/);
    await assert.rejects(engine.setTuning(0, { equal: 19, colour: 1 }), /no setting colour/);
    await engine.close();
  } finally {
    engine.release();
  }
});

test('a part plays in its tuning', { skip: skipWithoutWasm }, async () => {
  const context = new FakeContext(0);
  const engine = await make(context);
  try {
    // A plain sine, so that its frequency can be counted.
    await engine.createPart(0, 'synth', 'none');
    engine.setParam(0, 'synth.wave', 3);
    engine.setParam(0, 'synth.sub', 0);
    engine.setParam(0, 'synth.detune', 0);
    await engine.setTuning(0, { equal: 19 });
    // Key 88 is a 19-tone octave above key 69: 880 Hz, where the usual
    // tuning has 1568 Hz.
    engine.noteOn(0, 88, 1, 0.02);
    const { left } = await context.run(Math.ceil(0.6 / (QUANTUM / RATE)));
    const heard = frequencyOf(left.subarray(Math.round(0.2 * RATE)));
    assert.ok(Math.abs(heard - 880) < 4, `${heard} Hz`);
    // Changed while it sounds: the note keeps its pitch, the next takes the new.
    await engine.setTuning(0, null);
    const next = await context.run(Math.ceil(0.3 / (QUANTUM / RATE)));
    assert.ok(Math.abs(frequencyOf(next.left.subarray(0, Math.round(0.2 * RATE))) - 880) < 4, 'the note sounding');
    engine.allNotesOff(0, context.currentTime);
    await context.run(Math.ceil(0.3 / (QUANTUM / RATE)));
    engine.noteOn(0, 81, 1, context.currentTime + 0.02);
    const again = await context.run(Math.ceil(0.6 / (QUANTUM / RATE)));
    assert.ok(Math.abs(frequencyOf(again.left.subarray(Math.round(0.2 * RATE))) - 880) < 4, 'key 81, usually');
    await engine.close();
  } finally {
    engine.release();
  }
});

test('the tape delays its part, and partLatency says by how much', { skip: skipWithoutWasm }, async () => {
  const context = new FakeContext(0);
  const engine = await make(context);
  try {
    await engine.createPart(2, 'synth', ['tape']);
    assert.equal(await engine.partLatency(2), 0, 'in the chain, switched off');
    await engine.setEffect(2, 'tape', { wow: 0, flutter: 0 });
    await context.run(2);
    assert.equal(await engine.partLatency(2), 411, 'at 48 kHz: the oversampling filters and the wow\'s centre');
    engine.removeEffect(2, 'tape');
    await context.run(8);
    assert.equal(await engine.partLatency(2), 0);
    assert.equal(await engine.partLatency(9), null, 'no such part');
    await engine.close();
  } finally {
    engine.release();
  }
});

test('the chain bits of the added effects are the engine\'s', { skip: skipWithoutWasm }, async () => {
  const context = new FakeContext(0);
  const engine = await make(context);
  try {
    // 'all' is every effect there is; 'all_0_2' the thirteen of 0.2.0.
    await engine.createPart(0, 'synth', 'all');
    assert.equal(await engine.partChain(0), CHAIN.all);
    assert.equal(CHAIN.all, 0x7f9fff);
    assert.equal(CHAIN.all_0_2, 0x1fff);
    await engine.createPart(1, 'synth', 'all_0_2');
    assert.equal(await engine.partChain(1), 0x1fff);
    await engine.setChain(1, ['granular', 'tape']);
    assert.equal(await engine.partChain(1), CHAIN.granular | CHAIN.tape);
    // Bits 13 and 14 are the master bus's, and 23 up are nobody's.
    await assert.rejects(engine.createPart(2, 'synth', 1 << 13), /unknown chain bit/);
    await assert.rejects(engine.createPart(2, 'synth', 1 << 23), /unknown chain bit/);
    await engine.close();
  } finally {
    engine.release();
  }
});

test('a worklet from before tunings is answered as a module that cannot tune', { skip: skipWithoutWasm }, async () => {
  const context = new FakeContext(0);
  const engine = await make(context);
  try {
    // An old, cached worklet.js answers a message it does not know with
    // nothing at all.
    const old = (type) => ['setTuning', 'keyFrequency', 'partLatency'].includes(type);
    const request = engine.request.bind(engine);
    engine.request = (type, ...rest) => (old(type) ? Promise.resolve(undefined) : request(type, ...rest));
    await assert.rejects(engine.setTuning(0, { equal: 19 }), /setTuning: the tuning is not valid, or the module cannot tune parts/);
    assert.ok(Number.isNaN(await engine.keyFrequency(0, 69)));
    assert.equal(await engine.partLatency(0), null);
    await engine.close();
  } finally {
    engine.release();
  }
});
