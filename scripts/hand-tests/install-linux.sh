#!/usr/bin/env bash
# Installs the example plugins of this folder where Linux hosts look, for the
# current user, and removes them with --uninstall.
#
#   ./install-linux.sh
#   ./install-linux.sh --uninstall
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"

for kind in clap vst3 lv2; do
    dir="$HOME/.$kind"
    for plugin in "$here"/plugins/*."$kind"; do
        [ -e "$plugin" ] || continue
        name="$(basename "$plugin")"
        rm -rf "${dir:?}/$name"
        if [ "${1:-}" = "--uninstall" ]; then echo "removed   $dir/$name"; continue; fi
        mkdir -p "$dir"
        cp -R "$plugin" "$dir/$name"
        echo "installed $dir/$name"
    done
done
