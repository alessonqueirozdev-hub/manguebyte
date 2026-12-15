#!/usr/bin/env bash
# Adds to a hand-test artifact folder what goes with the builds: the scripts
# for its system, the instructions, a file saying which commit built it, and
# the hashes of every file.
#
#   scripts/hand-tests/gather.sh <windows|linux|android> <folder>
set -euo pipefail
system="${1:?usage: gather.sh <windows|linux|android> <folder>}"
folder="${2:?usage: gather.sh <windows|linux|android> <folder>}"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"

mkdir -p "$folder"
cp "$root/docs/HAND_TESTS.md" "$folder/HAND_TESTS.md"
case "$system" in
    windows) cp "$here/install-windows.ps1" "$here/compare-wavs.ps1" "$folder/" ;;
    linux) cp "$here/install-linux.sh" "$folder/" ;;
    android) cp "$here/run-on-android.sh" "$folder/" ;;
esac
{
    # A pull request run checks out a merge commit; COMMIT names the real one.
    echo "commit:   ${COMMIT:-${GITHUB_SHA:-$(git -C "$root" rev-parse HEAD)}}"
    echo "run:      ${GITHUB_SERVER_URL:-}/${GITHUB_REPOSITORY:-}/actions/runs/${GITHUB_RUN_ID:-}"
    echo "built:    $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "system:   $system"
} > "$folder/BUILD.txt"
(cd "$folder" && find . -type f ! -name SHA256SUMS ! -path './plugins/*/*' -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS)
cat "$folder/BUILD.txt"
