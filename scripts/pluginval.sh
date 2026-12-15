#!/usr/bin/env bash
# Runs pluginval on every plugin of one kind in a folder.
#
#   scripts/pluginval.sh <folder holding pluginval> <folder of plugins> <vst3|component>
#
# On Linux it runs under a virtual X server, so that the editor tests run.
set -uo pipefail

tool="${1:?usage: pluginval.sh <pluginval folder> <plugin folder> <vst3|component>}"
plugins="${2:?usage: pluginval.sh <pluginval folder> <plugin folder> <vst3|component>}"
kind="${3:?usage: pluginval.sh <pluginval folder> <plugin folder> <vst3|component>}"
program="$(find "$tool" -maxdepth 3 -type f \( -name pluginval -o -name pluginval.exe \) | head -1)"
if [ -z "$program" ]; then
    # macOS: the program is inside an application bundle.
    program="$(find "$tool" -type f -path '*/Contents/MacOS/pluginval' | head -1)"
fi
[ -n "$program" ] || { echo "::error::pluginval not found under $tool"; exit 1; }
chmod +x "$program"

run=("$program")
if [ "$(uname -s)" = Linux ]; then
    run=(xvfb-run -a -s "-screen 0 1280x1024x24" "$program")
fi

failed=0
checked=0
for plugin in "$plugins"/*."$kind"; do
    [ -e "$plugin" ] || continue
    checked=$((checked + 1))
    echo "::group::$plugin"
    # Level 5 is the one pluginval recommends for a host that is not picky;
    # level 10 adds the longest tests. --validate-in-process keeps the log in
    # one place.
    if "${run[@]}" --strictness-level "${PLUGINVAL_LEVEL:-5}" --validate-in-process --verbose "$plugin"; then
        echo "$plugin: passes"
    else
        echo "::error::pluginval reports failures for $plugin"
        failed=$((failed + 1))
    fi
    echo "::endgroup::"
done
echo "$checked plugins validated, $failed with failures"
[ "$checked" -gt 0 ] && [ "$failed" -eq 0 ]
