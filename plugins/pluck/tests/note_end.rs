//! Mangue Pluck tells its host when each note's voice has died away.

use mangue_pluck::Pluck;
use manguebyte::plugin::output::OutputKind;
use manguebyte::prelude::*;

#[test]
fn a_note_is_ended_after_its_release_and_only_then() {
    let mut harness = Harness::<Pluck>::new(48_000.0, 128);
    harness.note(0, 4_800, 64, 0.8);

    // While the note is held and sounding, nothing has ended.
    harness.render(4_800);
    let held: Vec<_> = harness
        .take_output()
        .into_iter()
        .filter(|(_, kind)| matches!(kind, OutputKind::NoteEnd { .. }))
        .collect();
    assert!(held.is_empty(), "a held note ended: {held:?}");

    // Past the release and the voice's tail it has, once.
    harness.render(4 * 48_000);
    let ends: Vec<_> = harness
        .take_output()
        .into_iter()
        .filter_map(|(frame, kind)| match kind {
            OutputKind::NoteEnd { note } => Some((frame, note.key)),
            _ => None,
        })
        .collect();
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert_eq!(ends[0].1, 64);
    assert!(ends[0].0 > 4_800, "ended at {}", ends[0].0);
}
