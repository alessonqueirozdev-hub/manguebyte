#!/usr/bin/env bash
# Runs lv2lint on every plugin of every LV2 bundle in a folder.
#
#   scripts/lv2lint.sh <path to lv2lint> <folder of .lv2 bundles>
#
# The bundles are found through the folder named in LV2_PATH, as a host finds
# them, and each plugin's URI is read from the bundle's manifest. A plugin
# fails the script when lv2lint reports a failure; warnings and notes are
# shown but do not (see docs/TECH_DEBT.md, item 44, for which are expected).
set -uo pipefail

lint="${1:?usage: lv2lint.sh <lv2lint> <folder>}"
folder="$(cd "${2:?usage: lv2lint.sh <lv2lint> <folder>}" && pwd)"
failed=0
checked=0
for bundle in "$folder"/*.lv2; do
    # The manifest starts each plugin's entry with its URI, in angle brackets,
    # alone at the start of a line.
    for uri in $(grep -oE '^<[^>]+>' "$bundle/manifest.ttl" | tr -d '<>'); do
        checked=$((checked + 1))
        echo "::group::$uri"
        if "$lint" -Mpack -I "$bundle/" ${LV2LINT_OPTIONS:-} "$uri"; then
            echo "$uri: passes"
        else
            echo "::error::lv2lint reports failures for $uri"
            failed=$((failed + 1))
        fi
        echo "::endgroup::"
    done
done
echo "$checked plugins linted, $failed with failures"
[ "$checked" -gt 0 ] && [ "$failed" -eq 0 ]
