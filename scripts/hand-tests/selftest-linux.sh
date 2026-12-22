#!/usr/bin/env bash
# Runs the Linux install script of a gathered hand-test folder with a stand-in
# for the home folder, and checks that it installs and removes the bundles.
#
#   scripts/hand-tests/selftest-linux.sh <folder>
set -euo pipefail
folder="$(cd "${1:?usage: selftest-linux.sh <folder>}" && pwd)"
home="$(mktemp -d)"
HOME="$home" "$folder/install-linux.sh"
test -e "$home/.clap/Mangue Pluck.clap"
test -e "$home/.vst3/Mangue Pluck.vst3"
test -e "$home/.lv2/Mangue Pluck.lv2/manifest.ttl"
HOME="$home" "$folder/install-linux.sh" --uninstall
test ! -e "$home/.clap/Mangue Pluck.clap"
test ! -e "$home/.lv2/Mangue Pluck.lv2"
echo "the Linux install script passes its self-test"
