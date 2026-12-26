#!/usr/bin/env bash
# Package an already-built Linux binary. Run on the target Debian/Ubuntu base.
set -euo pipefail

if [[ $# -ne 3 ]]; then
  echo "Usage: $0 <binary> <version> <output-directory>" >&2
  exit 2
fi

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
binary=$(realpath -- "$1")
version=$2
output=$(realpath -m -- "$3")
dpkg --validate-version "$version"
[[ -x "$binary" ]] || { echo "Not an executable: $binary" >&2; exit 1; }
arch=$(dpkg --print-architecture)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/debian" "$work/package/DEBIAN" "$output"
cat > "$work/debian/control" <<'EOF'
Source: cosmiczap
Section: net
Priority: optional
Maintainer: CosmicZap contributors
Standards-Version: 4.6.2

Package: cosmiczap
Architecture: any
Description: A native WhatsApp client for the COSMIC desktop
EOF
install -Dm755 "$binary" "$work/package/usr/bin/cosmiczap"
dependencies=$(cd "$work" && dpkg-shlibdeps -O package/usr/bin/cosmiczap)
dependencies=${dependencies#shlibs:Depends=}
[[ -n "$dependencies" ]] || { echo "Could not determine runtime dependencies" >&2; exit 1; }

install -Dm644 "$repo/packaging/applications/io.github.gumbarros.CosmicZap.desktop" \
  "$work/package/usr/share/applications/io.github.gumbarros.CosmicZap.desktop"
install -Dm644 "$repo/packaging/icons/cosmiczap.svg" \
  "$work/package/usr/share/icons/hicolor/scalable/apps/io.github.gumbarros.CosmicZap.svg"
install -Dm644 "$repo/LICENSE" "$work/package/usr/share/doc/cosmiczap/copyright"
cat > "$work/package/DEBIAN/control" <<EOF
Package: cosmiczap
Version: $version
Architecture: $arch
Maintainer: CosmicZap contributors
Section: net
Priority: optional
Depends: $dependencies, libwayland-client0, libx11-6, libegl1, libgl1
Recommends: libvulkan1
Homepage: https://github.com/gumbarros/CosmicZap
Description: A native WhatsApp client for the COSMIC desktop
 CosmicZap is a native WhatsApp client built with libcosmic.
EOF
dpkg-deb --root-owner-group --build "$work/package" "$output/cosmiczap_${version}_${arch}.deb"
