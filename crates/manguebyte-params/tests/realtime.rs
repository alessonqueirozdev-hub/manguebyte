//! Proves that what the audio thread does with parameters never touches
//! the heap: reading and setting values, following them with a
//! [`ParamSmoother`] in every style, and watching them with [`Changed`].
//!
//! This test replaces the global allocator with one that counts, and fails
//! if any of that allocates, reallocates or frees on the thread that runs it.
//! The methods that return text allocate and are for other threads; they are
//! not here.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use manguebyte_params::{
    BoolParam, Changed, ChoiceParam, FloatParam, FloatRange, IntParam, Param, ParamSet,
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

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Runs `work` and panics if it used the heap in any way on this thread.
fn assert_no_heap_use(what: &str, work: impl FnOnce()) {
    HEAP_CALLS.with(|calls| calls.set(0));
    WATCHING.with(|watching| watching.set(true));
    work();
    WATCHING.with(|watching| watching.set(false));
    let calls = HEAP_CALLS.with(Cell::get);
    assert_eq!(calls, 0, "{what} used the heap {calls} time(s)");
}

#[test]
fn the_guard_itself_catches_an_allocation() {
    let caught = std::panic::catch_unwind(|| {
        assert_no_heap_use("a Vec", || drop(std::hint::black_box(vec![0u8; 64])));
    });
    WATCHING.with(|watching| watching.set(false));
    assert!(caught.is_err(), "the allocation guard is not working");
}

const RATE: f64 = 48_000.0;

/// Every style, with times that make the ramps last several blocks, and one
/// that is too short to ramp at all.
fn styles() -> [Smoothing; 6] {
    [
        Smoothing::None,
        Smoothing::Linear(20.0),
        Smoothing::Linear(0.001),
        Smoothing::Exponential(20.0),
        Smoothing::Exponential(0.001),
        Smoothing::Exponential(500.0),
    ]
}

#[test]
fn a_smoother_follows_a_parameter_without_using_the_heap() {
    for style in styles() {
        let gain = FloatParam::new("gain", "Gain", FloatRange::linear(0.0, 1.0), 0.5);
        let mut smoother = ParamSmoother::new(style);
        let mut block = [0.0_f32; 64];
        assert_no_heap_use(&format!("{style:?}"), || {
            smoother.prepare(RATE, gain.value());
            for turn in 0..400 {
                // What a user moving a slider does, between blocks.
                gain.set(if turn % 7 < 3 { 0.9 } else { 0.1 });
                smoother.follow(&gain);
                match turn % 3 {
                    0 => smoother.next_block(&mut block),
                    1 => {
                        for value in &mut block {
                            *value = smoother.next_value();
                        }
                    }
                    _ => block.fill(smoother.current()),
                }
                std::hint::black_box((
                    smoother.target(),
                    smoother.is_smoothing(),
                    block[block.len() - 1],
                ));
                if turn % 100 == 99 {
                    smoother.reset(0.25);
                    smoother.set_target(f32::NAN);
                    smoother.set_target(0.75);
                }
            }
        });
        // It still did its job while it was being watched.
        for _ in 0..4 * RATE as usize {
            smoother.next_value();
        }
        assert!(
            (smoother.current() - smoother.target()).abs() < 1e-3,
            "{style:?}"
        );
    }
}

#[test]
fn change_detection_does_not_use_the_heap() {
    let mut cutoff = Changed::new();
    let mut seen = 0_u32;
    assert_no_heap_use("Changed", || {
        for step in 0..1000_u32 {
            if cutoff.update((step / 10) as f32).is_some() {
                seen += 1;
            }
            if step % 250 == 249 {
                cutoff.invalidate();
            }
        }
    });
    assert!(seen >= 100, "{seen}");
}

struct Params {
    cutoff: FloatParam,
    voices: IntParam,
    shape: ChoiceParam,
    bypass: BoolParam,
}
param_set!(Params {
    cutoff,
    voices,
    shape,
    bypass
});

#[test]
fn reading_and_setting_parameters_does_not_use_the_heap() {
    let params = Params {
        cutoff: FloatParam::new(
            "cutoff",
            "Cutoff",
            FloatRange::logarithmic(20.0, 20_000.0),
            1_000.0,
        ),
        voices: IntParam::new("voices", "Voices", 1, 16, 8),
        shape: ChoiceParam::new("shape", "Shape", &["Sine", "Saw", "Square"], 0),
        bypass: BoolParam::new("bypass", "Bypass", false),
    };
    let target = params.shape.param_id();
    let mut total = 0.0;
    assert_no_heap_use("parameters", || {
        for step in 0..1000_u32 {
            let position = f64::from(step % 11) / 10.0;
            total += f64::from(params.cutoff.value());
            params.cutoff.set(100.0 + step as f32);
            params.voices.set((step % 20) as i32);
            params.shape.set_index((step % 5) as usize);
            params.bypass.set(step % 2 == 0);
            total += params.voices.value() as f64 + params.shape.index() as f64;
            params.visit(&mut |param| {
                param.set_normalized(position);
                param.set_plain(param.plain());
                total += param.plain_to_normalized(param.plain());
                total += param.stored_plain(position).unwrap_or(0.0);
                total += param.normalized_to_plain(position);
                total += param.step_count().map_or(0.0, f64::from);
            });
            // What a wrapper does with an event: find the parameter by its
            // number, and store the value.
            if let Some(param) = params.find_param(target) {
                param.set_plain(f64::from(step % 3));
            }
            // Values a host should not send.
            params.cutoff.set_plain(f64::NAN);
            params.shape.set_plain(f64::INFINITY);
            params.voices.set_plain(-1e300);
        }
    });
    assert!(total.is_finite());
}
