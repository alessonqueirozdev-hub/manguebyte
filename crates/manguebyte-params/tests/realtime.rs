//! Proves that the parameter calls a plugin makes while processing never
//! touch the heap.
//!
//! [`ParamSmoother`] promises that following a parameter and stepping it,
//! sample by sample or a block at a time, is safe on the audio thread, and
//! so do reading a parameter's value and applying a parameter event to a
//! [`ParamSet`]. This test replaces the global allocator with one that
//! counts, and fails if any of that allocates, reallocates or frees.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use manguebyte_params::{
    BoolParam, Changed, ChoiceParam, FloatParam, FloatRange, IntParam, Param, ParamId, ParamSet,
    ParamSmoother, Smoothing, param_set,
};

thread_local! {
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static HEAP_CALLS: Cell<usize> = const { Cell::new(0) };
}

struct CountingAllocator;

impl CountingAllocator {
    fn record() {
        // `try_with` because the allocator is still called while a thread's
        // locals are being torn down.
        let _ = WATCHING.try_with(|watching| {
            if watching.get() {
                let _ = HEAP_CALLS.try_with(|calls| calls.set(calls.get() + 1));
            }
        });
    }
}

// SAFETY: every method forwards to the system allocator unchanged; the only
// addition is bumping a thread-local counter, which does not allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Runs `work` and returns how many times it called the allocator.
fn heap_calls(work: impl FnOnce()) -> usize {
    HEAP_CALLS.with(|calls| calls.set(0));
    WATCHING.with(|watching| watching.set(true));
    work();
    WATCHING.with(|watching| watching.set(false));
    HEAP_CALLS.with(Cell::get)
}

#[test]
fn smoothing_never_allocates() {
    let gain = FloatParam::new("gain", "Gain", FloatRange::linear(0.0, 1.0), 1.0)
        .with_smoothing(Smoothing::Linear(10.0));
    let cutoff = FloatParam::new(
        "cutoff",
        "Cutoff",
        FloatRange::logarithmic(20.0, 20_000.0),
        1_000.0,
    );
    let mut linear = gain.smoother();
    linear.prepare(48_000.0, gain.value());
    let mut exponential = ParamSmoother::new(Smoothing::Exponential(10.0));
    exponential.prepare(48_000.0, cutoff.value());
    let mut instant = ParamSmoother::new(Smoothing::None);
    instant.prepare(48_000.0, gain.value());
    let mut changed = Changed::new();
    let mut block = [1.0f32; 512];
    let mut ramp = [0.0f32; 512];
    let mut seen = [0.0f32; 8];
    let mut events = 0u32;
    let calls = heap_calls(|| {
        // Blocks of a plugin whose controls keep moving: each block follows
        // the parameters, then steps the smoothers over the block, one
        // sample at a time and a block at a time.
        for round in 0..20 {
            gain.set(if round % 2 == 0 { 0.0 } else { 1.0 });
            cutoff.set(if round % 3 == 0 { 200.0 } else { 8_000.0 });
            linear.follow(&gain);
            exponential.follow(&cutoff);
            instant.set_target(gain.value());
            if linear.is_smoothing() || exponential.is_smoothing() {
                events += 1;
            }
            for sample in &mut block {
                *sample *= linear.next_value();
            }
            exponential.next_block(&mut ramp);
            // A block with nothing moving takes the constant path.
            instant.next_block(&mut ramp);
            seen[round % seen.len()] = ramp[511] + instant.current() + linear.target();
            if changed.update(cutoff.value()).is_some() {
                events += 1;
            }
            if round == 9 {
                // A reset in the middle of a ramp, as on a restart.
                linear.reset(0.5);
                exponential.reset(440.0);
                changed.invalidate();
            }
            if round == 10 {
                // A target that is not a number is ignored.
                linear.set_target(f32::NAN);
            }
        }
        // Let both ramps settle, so the values below are the targets.
        gain.set(0.25);
        linear.follow(&gain);
        for _ in 0..480 {
            seen[0] = linear.next_value();
        }
        cutoff.set(1_000.0);
        exponential.follow(&cutoff);
        for _ in 0..48_000 {
            seen[1] = exponential.next_value();
        }
    });
    assert_eq!(calls, 0, "smoothing used the heap");
    assert!(events > 0, "the smoothers never moved");
    assert!(seen.iter().all(|value| value.is_finite()));
    assert_eq!(linear.current(), 0.25);
    assert!(!linear.is_smoothing());
    assert_eq!(exponential.current(), 1_000.0);
    assert!(!exponential.is_smoothing());
}

#[test]
fn applying_parameter_events_never_allocates() {
    struct Params {
        cutoff: FloatParam,
        voices: IntParam,
        bypass: BoolParam,
        shape: ChoiceParam,
    }
    param_set!(Params {
        cutoff,
        voices,
        bypass,
        shape
    });

    let params = Params {
        cutoff: FloatParam::new(
            "cutoff",
            "Cutoff",
            FloatRange::logarithmic(20.0, 20_000.0),
            1_000.0,
        ),
        voices: IntParam::new("voices", "Voices", 1, 16, 8),
        bypass: BoolParam::new("bypass", "Bypass", false),
        shape: ChoiceParam::new("shape", "Shape", &["Sine", "Saw", "Square"], 0),
    };
    // What a block of host automation carries: a parameter and a plain
    // value, including one for no parameter, one that is not a number and
    // one outside its range.
    let events = [
        (params.cutoff.param_id(), 440.0),
        (params.voices.param_id(), 3.4),
        (params.bypass.param_id(), 1.0),
        (params.shape.param_id(), 2.0),
        (ParamId(0), 1.0),
        (params.cutoff.param_id(), f64::NAN),
        (params.cutoff.param_id(), 1.0e9),
    ];
    let mut sum = 0.0f64;
    let mut labels = 0u64;
    let calls = heap_calls(|| {
        for _ in 0..100 {
            // Applying the events, as a wrapper does inside `process`.
            for (id, value) in events {
                if let Some(param) = params.find_param(id) {
                    if let Some(stored) = param.stored_plain(value) {
                        param.set_plain(stored);
                        sum += param.plain() + param.normalized();
                    }
                }
            }
            // Reading the typed fields, as the plugin itself does, and
            // writing them back the typed way.
            sum += f64::from(params.cutoff.value())
                + f64::from(params.voices.value())
                + f64::from(params.bypass.value())
                + params.shape.index() as f64;
            params.voices.set(5);
            params.bypass.set(false);
            params.shape.set_index(1);
            // A normalised write and read, and the poll a wrapper makes
            // for renamed parameters.
            params.cutoff.set_normalized(0.5);
            sum += params.cutoff.normalized();
            labels = labels.wrapping_add(params.labels_version());
        }
    });
    assert_eq!(calls, 0, "applying parameter events used the heap");
    assert!(sum.is_finite());
    // The events and the typed writes landed.
    assert_eq!(params.voices.value(), 5);
    assert!(!params.bypass.value());
    assert_eq!(params.shape.index(), 1);
    // Halfway along a logarithmic range, in the middle of the octaves.
    assert!((params.cutoff.value() - 632.46).abs() < 0.01);
}
