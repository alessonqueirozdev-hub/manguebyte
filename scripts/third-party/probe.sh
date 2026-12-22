#!/usr/bin/env bash
# Runs the probe (crates/manguebyte-host/examples/plugin_probe.rs) on every plugin
# bundle under a folder, one process per bundle, so that a crash is the
# bundle's. Prints a summary and exits with status 1 if any bundle failed.
#
#   scripts/third-party/probe.sh <folder> [probe options]
#
# On Linux, run it under xvfb-run with --editor to open the editors too.
set -uo pipefail

folder="${1:?usage: probe.sh <folder> [probe options]}"
shift
probe="${PROBE:-target/release/examples/plugin_probe}"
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

# Says why a failing bundle is a known gap, if every failure of its log is
# one listed in known-gaps.txt.
known_gap() {
    local name text reason
    name="$(basename "$1")"
    while IFS='|' read -r gap_name gap_text gap_reason; do
        gap_name="$(echo "$gap_name" | sed 's/^ *//;s/ *$//')"
        case "$gap_name" in ''|'#'*) continue ;; esac
        [ "$gap_name" = "$name" ] || continue
        text="$(echo "$gap_text" | sed 's/^ *//;s/ *$//')"
        reason="$(echo "$gap_reason" | sed 's/^ *//;s/ *$//')"
        if grep -q "FAILURE" "$2" && ! grep "FAILURE" "$2" | grep -vqF -- "$text"; then
            echo "$reason"
            return 0
        fi
    done < "$(dirname "$0")/known-gaps.txt"
    return 1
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
    if [ "$status" -eq 1 ] && reason="$(known_gap "$bundle" "$log")"; then
        what="known gap"
        echo "::notice::$bundle: known gap: $reason"
    elif [ "$status" -ne 0 ]; then
        failed=$((failed + 1))
        # A crash: run the bundle again under gdb, to say in whose code it
        # happened (the probe's, or inside the plugin's own library). Only
        # what the debugger prints is kept; no source is read.
        if [ "$status" -gt 128 ] && [ "$status" -ne 142 ] && command -v gdb >/dev/null; then
            echo "::group::backtrace of $bundle"
            gdb -batch -ex "handle SIGUSR1 SIGUSR2 nostop noprint pass" -ex run -ex "bt 25" -ex "info symbol \$pc" -ex "info sharedlibrary" \
                --args "$probe" "$@" "$bundle" 2>&1 | tee -a "$log" | grep -E "^(Program received|#[0-9]+ )|^\\s+> | in section |No symbol" | tail -60
            echo "::endgroup::"
        fi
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
