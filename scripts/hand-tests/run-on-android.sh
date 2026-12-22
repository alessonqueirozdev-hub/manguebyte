#!/usr/bin/env bash
# Puts the hardware tests on a phone over adb and runs them there.
#
#   ./run-on-android.sh                  # the phone adb sees
#   ./run-on-android.sh -s <serial>      # when more than one is connected
#
# The phone needs developer options and USB debugging on, and the computer
# needs adb (the Android platform-tools). Nothing is installed on the phone
# as an application: the programs run from /data/local/tmp as the shell user
# and are removed afterwards. The output is kept in android-results.txt.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
adb=(adb "$@")
dir=/data/local/tmp/manguebyte

"${adb[@]}" get-state >/dev/null || { echo "No phone found. Connect it and allow USB debugging."; exit 1; }
{
    echo "== phone"
    "${adb[@]}" shell getprop ro.product.model
    "${adb[@]}" shell getprop ro.build.version.release
    "${adb[@]}" shell getprop ro.build.version.sdk
    "${adb[@]}" shell getprop ro.product.cpu.abi
    echo "== uploading"
    "${adb[@]}" shell "rm -rf $dir && mkdir -p $dir"
    for file in "$here"/bin/*; do "${adb[@]}" push "$file" "$dir/$(basename "$file")"; done
    "${adb[@]}" shell "chmod +x $dir/*"
    echo "== list_audio_devices"
    "${adb[@]}" shell "$dir/list_audio_devices"
    echo "== hardware tests (every test that needs a device)"
    "${adb[@]}" shell "cd $dir && ./devices-hardware --ignored --test-threads 1 --nocapture"
    echo "== finished with status $?"
    "${adb[@]}" shell "rm -rf $dir"
} 2>&1 | tee android-results.txt
