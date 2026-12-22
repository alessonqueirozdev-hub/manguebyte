#!/usr/bin/env bash
# Downloads the third-party plugins of one system, checks each against the
# sha256 in plugins.txt, and unpacks each into its own folder.
#
#   scripts/third-party/fetch.sh <linux|windows|macos> <destination> [cache]
#
# Downloads are kept in <cache> (default: <destination>/../downloads), so a
# cache restored by CI saves the network. A download whose hash is
# "unpinned" is hashed and reported, and the script fails at the end, so that
# a new line is pinned by looking at its first run.
set -euo pipefail

system="${1:?usage: fetch.sh <linux|windows|macos> <destination> [cache]}"
destination="${2:?usage: fetch.sh <linux|windows|macos> <destination> [cache]}"
here="$(cd "$(dirname "$0")" && pwd)"
cache="${3:-$destination/../downloads}"
mkdir -p "$destination" "$cache"

hash_of() {
    # Git for Windows writes a backslash before the hash when the name has one.
    if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1 | tr -d '\\'; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# The 7-Zip program: `7z` (p7zip, and the Windows runners) or `7zz`.
seven_zip() {
    if command -v 7z >/dev/null; then 7z "$@"; else 7zz "$@"; fi
}

unpack() {
    local archive="$1" into="$2"
    mkdir -p "$into"
    case "$archive" in
        *.zip)
            if command -v unzip >/dev/null; then unzip -q -o "$archive" -d "$into"; else seven_zip x -y -o"$into" "$archive" >/dev/null; fi ;;
        *.tar.gz) tar -xzf "$archive" -C "$into" ;;
        *.7z) seven_zip x -y -o"$into" "$archive" >/dev/null ;;
        *) echo "unknown archive kind: $archive" >&2; return 1 ;;
    esac
}

# Removes the spaces around a value.
trim() {
    local value="$1"
    value="${value#"${value%%[![:space:]]*}"}"
    printf '%s' "${value%"${value##*[![:space:]]}"}"
}

unpinned=0
while IFS='|' read -r line_system name sha url; do
    line_system="$(trim "$line_system")"
    case "$line_system" in ''|'#'*) continue ;; esac
    [ "$line_system" = "$system" ] || continue
    name="$(trim "$name")"; sha="$(trim "$sha")"; url="$(trim "$url")"
    file="$cache/$name-$(basename "$url")"
    if [ ! -s "$file" ]; then
        echo "downloading $url"
        curl -fsSL --retry 4 --retry-delay 5 --connect-timeout 30 -o "$file.part" "$url"
        mv "$file.part" "$file"
    fi
    actual="$(hash_of "$file")"
    if [ "$sha" = unpinned ]; then
        echo "::warning::UNPINNED $name: sha256 $actual ($(wc -c <"$file") bytes) $url"
        echo "$system | $name | $actual | $url" >> "${PINS_OUT:-/dev/null}"
        unpinned=1
    elif [ "$actual" != "$sha" ]; then
        echo "::error::$name: sha256 is $actual, plugins.txt says $sha ($url)" >&2
        rm -f "$file"
        exit 1
    fi
    echo "unpacking $name"
    rm -rf "${destination:?}/$name"
    unpack "$file" "$destination/$name"
done < "$here/plugins.txt"

[ "$unpinned" = 0 ] || { echo "some downloads are not pinned yet: copy the hashes above into plugins.txt" >&2; exit 1; }
