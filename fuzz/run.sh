#!/usr/bin/env bash
# Runs every fuzz target for a while, one after the other.
#
#   bash fuzz/run.sh [seconds per target, default 30] [target...]
#
# Needs a nightly toolchain and `cargo install cargo-fuzz`. Seeds the corpus
# first if there is none. A crash stops the script with its input under
# fuzz/artifacts/<target>/; copy it to fuzz/regressions/<target>/ with the fix.
set -euo pipefail

cd "$(dirname "$0")/.."
seconds="${1:-30}"
shift || true

if [ "$#" -gt 0 ]; then
    targets=("$@")
else
    targets=()
    for file in fuzz/fuzz_targets/*.rs; do
        name="$(basename "$file" .rs)"
        targets+=("$name")
    done
fi

if [ ! -d fuzz/corpus ]; then
    cargo run --manifest-path fuzz/Cargo.toml --example seed -- fuzz/corpus
fi

status=0
for target in "${targets[@]}"; do
    echo "::group::$target"
    # An input is at most as long as the longest seed, a decoder gets ten
    # seconds and two gigabytes for one input before that is a bug.
    if ! cargo +nightly fuzz run --features fuzzing "$target" -- \
        -max_total_time="$seconds" -max_len=65536 -timeout=10 -rss_limit_mb=2048 \
        -print_final_stats=1; then
        status=1
        echo "::error::the $target target found a bug: see fuzz/artifacts/$target"
    fi
    echo "::endgroup::"
done
exit "$status"
