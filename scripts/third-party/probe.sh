#!/usr/bin/env bash
# Runs the probe (crates/manguebyte-host/examples/probe.rs) on every plugin
# bundle under a folder, one process per bundle, so that a crash is the
# bundle's. Prints a summary and exits with status 1 if any bundle failed.
#
#   scripts/third-party/probe.sh <folder> [probe options]
#
# On Linux, run it under xvfb-run with --editor to open the editors too.
set -uo pipefail

folder="${1:?usage: probe.sh <folder> [probe options]}"
shift
probe="${PROBE:-target/release/examples/probe}"
[ -x "$probe" ] || probe="$probe.exe"
logs="${PROBE_LOGS:-$folder/../probe-logs}"
mkdir -p "$logs"

# Runs a command for at most $1 seconds: `timeout` where there is one (Linux,
# Git for Windows), perl's alarm where there is not (macOS).
limit() {
    local seconds="$1"
    shift
    if command -v timeout >/dev/null; then
        timeout "$seconds" "$@"
    else
        perl -e 'alarm shift; exec @ARGV' "$seconds" "$@"
    fi
}

failed=0
total=0
summary="${GITHUB_STEP_SUMMARY:-/dev/null}"
{
    echo "| Bundle | Result | Plugins | Failures | Warnings |"
    echo "|---|---|---|---|---|"
} >> "$summary"

while IFS= read -r bundle; do
    total=$((total + 1))
    log="$logs/$(echo "${bundle#"$folder"/}" | tr '/ ' '__').txt"
    echo "::group::$bundle"
    # Five minutes at most, so a plugin that hangs is a failure, not a stuck job.
    limit 300 "$probe" "$@" "$bundle" 2>&1 | tee "$log"
    status=${PIPESTATUS[0]}
    echo "::endgroup::"
    totals="$(grep -E '^[0-9]+ plugins in' "$log" | tail -1)"
    plugins="$(echo "$totals" | awk '{print $1}')"
    failures="$(echo "$totals" | sed -E 's/.* ([0-9]+) failures.*/\1/')"
    warnings="$(echo "$totals" | sed -E 's/.* ([0-9]+) warnings.*/\1/')"
    if [ "$status" -ne 0 ]; then
        failed=$((failed + 1))
        case "$status" in
            1) what="FAILED" ;;
            124|142) what="TIMED OUT" ;;
            *) what="CRASHED (status $status)" ;;
        esac
        echo "::error::$bundle: $what"
    else
        what="ok"
    fi
    echo "| \`${bundle#"$folder"/}\` | $what | ${plugins:--} | ${failures:--} | ${warnings:--} |" >> "$summary"
done < <(find "$folder" \( -name '*.clap' -o -name '*.vst3' -o -name '*.lv2' -o -name '*.component' \) -prune -print | sort)

echo "$total bundles probed, $failed failed"
[ "$total" -gt 0 ] || { echo "::error::no plugin found under $folder"; exit 1; }
[ "$failed" -eq 0 ]
