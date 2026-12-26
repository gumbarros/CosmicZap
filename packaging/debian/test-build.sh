#!/usr/bin/env bash
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
bash "$here/build.sh" /bin/true 1.2.3 "$work"
package="$work/cosmiczap_1.2.3_$(dpkg --print-architecture).deb"
[[ $(dpkg-deb -f "$package" Package) == cosmiczap ]]
[[ $(dpkg-deb -f "$package" Version) == 1.2.3 ]]
[[ $(dpkg-deb -f "$package" Depends) == *libc6* ]]
dpkg-deb -x "$package" "$work/extracted"
test -x "$work/extracted/usr/bin/cosmiczap"
test -f "$work/extracted/usr/share/applications/io.github.gumbarros.CosmicZap.desktop"
test -f "$work/extracted/usr/share/icons/hicolor/scalable/apps/io.github.gumbarros.CosmicZap.svg"
if bash "$here/build.sh" /bin/true 'invalid/version' "$work" 2>/dev/null; then
  echo 'Invalid version was accepted' >&2
  exit 1
fi
