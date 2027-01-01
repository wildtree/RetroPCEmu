#!/bin/sh
# Builds emu and packs it as a .deb for this machine's architecture into dist/.
#   sh packaging/linux/build-deb.sh [--no-build]
# Uses $CARGO_TARGET_DIR when set. Needs dpkg-deb (dpkg-shlibdeps from
# dpkg-dev is used for the library dependencies when it is installed).
# DEB_MAINTAINER overrides the Maintainer field.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

build=1
for a in "$@"; do
    case "$a" in
        --no-build) build=0 ;;
        *) echo "unknown option: $a" >&2; exit 2 ;;
    esac
done

version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
[ -n "$version" ] || { echo "version not found in Cargo.toml" >&2; exit 1; }
arch=$(dpkg --print-architecture)
maintainer=${DEB_MAINTAINER:-"emu developers <emu@localhost>"}
target=${CARGO_TARGET_DIR:-"$root/target"}

if [ "$build" = 1 ]; then
    cargo build --release -p emu-desktop
fi
bin="$target/release/emu"
[ -x "$bin" ] || { echo "$bin not found (build first)" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pkg="$work/emu_${version}_${arch}"
mkdir -p "$pkg/DEBIAN" "$pkg/usr/bin" "$pkg/usr/share/applications" \
    "$pkg/usr/share/icons/hicolor/scalable/apps" "$pkg/usr/share/doc/emu/machines"
for n in 16 24 32 48 64 128 256 512; do
    mkdir -p "$pkg/usr/share/icons/hicolor/${n}x${n}/apps"
    install -m 644 "packaging/icons/emu-$n.png" "$pkg/usr/share/icons/hicolor/${n}x${n}/apps/emu.png"
done

install -m 755 "$bin" "$pkg/usr/bin/emu"
strip "$pkg/usr/bin/emu" 2>/dev/null || true
install -m 644 packaging/linux/emu.desktop "$pkg/usr/share/applications/emu.desktop"
install -m 644 packaging/icons/emu.svg "$pkg/usr/share/icons/hicolor/scalable/apps/emu.svg"
# the repository keeps CRLF line endings; installed docs use LF
tr -d '\r' < README.md > "$pkg/usr/share/doc/emu/README.md"
tr -d '\r' < machines/README.md > "$pkg/usr/share/doc/emu/machines/README.md"
tr -d '\r' < LICENSE > "$pkg/usr/share/doc/emu/copyright"
tr -d '\r' < THIRD-PARTY-NOTICES.txt > "$pkg/usr/share/doc/emu/THIRD-PARTY-NOTICES.txt"
chmod 644 "$pkg/usr/share/doc/emu/README.md" "$pkg/usr/share/doc/emu/machines/README.md" \
    "$pkg/usr/share/doc/emu/copyright" "$pkg/usr/share/doc/emu/THIRD-PARTY-NOTICES.txt"

# libraries linked at build time (libc, libasound when built with audio)
depends=""
if command -v dpkg-shlibdeps >/dev/null 2>&1; then
    mkdir -p "$work/src/debian"
    printf 'Source: emu\n\nPackage: emu\nArchitecture: any\n' > "$work/src/debian/control"
    depends=$(cd "$work/src" && dpkg-shlibdeps -O "$pkg/usr/bin/emu" 2>/dev/null | sed -n 's/^shlibs:Depends=//p') || depends=""
fi
if [ -z "$depends" ]; then
    depends="libc6, libgcc-s1"
    if objdump -p "$pkg/usr/bin/emu" 2>/dev/null | grep -q 'NEEDED.*libasound'; then
        depends="$depends, libasound2t64 | libasound2"
    fi
fi
# loaded at run time: OpenGL/EGL and the keyboard map, plus Wayland or X11
depends="$depends, libegl1 | libgl1, libxkbcommon0"
recommends="libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon-x11-0"

size=$(du -sk "$pkg/usr" | cut -f1)
cat > "$pkg/DEBIAN/control" <<EOF
Package: emu
Version: $version
Architecture: $arch
Maintainer: $maintainer
Installed-Size: $size
Depends: $depends
Recommends: $recommends
Section: otherosfs
Priority: optional
Description: retro PC emulator (PC-8801, PC-8001, PC-6001mkII, MZ-700, MZ-1500)
 Emulates Japanese 8-bit personal computers from machine definitions
 written in TOML. ROM images are not included: put your own in
 ~/.local/share/emu/<machine>/ROM.
EOF

mkdir -p dist
out="dist/emu_${version}_${arch}.deb"
dpkg-deb --build --root-owner-group "$pkg" "$out"
echo "$out"
