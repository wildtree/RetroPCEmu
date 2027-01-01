#!/bin/sh
# Builds the browser version into dist/web/, a folder any static web server can
# serve (open index.html through http(s), not as a file).
#   sh packaging/web/build.sh [--font <ttf/otf>] [--data <folder>] [--site <toml>]
#                             [--name <name>] [--zip]
#
#   --font  Japanese UI font copied to fonts/ui.ttf (e.g. NotoSansJP, IPAexGothic).
#           Without one the menus are in English.
#   --data  folder laid out like the desktop data folder (<machine>/ROM/...),
#           copied to data/ so the page finds ROMs on the server; disk, tape and
#           cartridge images in <machine>/DISK, TAPE, SLOT (hard disks: HDD) are offered in the media
#           panels (see packaging/web/media.toml). ROM images are
#           copyrighted: only put them on a server that you alone can reach.
#   --site  site.toml for the page: which machines it offers and whether visitors
#           may open their own definitions (see packaging/web/site.toml). It can
#           also be put next to index.html later; without it every machine is offered.
#   --name  the app's name: what an installed app (PWA) is called and the page's
#           title (manifest.webmanifest "name" / "short_name"; default "emu").
#           The site's manifest.webmanifest can also be edited later.
#   --zip   also pack the folder as dist/emu-<version>-web.zip
#
# Needs the wasm32-unknown-unknown target and wasm-bindgen-cli of the same
# version as the wasm-bindgen crate in Cargo.lock; wasm-opt (binaryen) is used
# when installed. Works in Linux shells and Git Bash on Windows.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

font=""
data=""
site=""
name=""
zip=0
while [ $# -gt 0 ]; do
    case "$1" in
        --font) font=$2; shift 2 ;;
        --data) data=$2; shift 2 ;;
        --site) site=$2; shift 2 ;;
        --name) name=$2; shift 2 ;;
        --zip) zip=1; shift ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
target=${CARGO_TARGET_DIR:-"$root/target"}
out="$root/dist/web"

want=$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"/\1/p;}' Cargo.lock | tr -d '\r')
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')
if [ "$have" != "$want" ]; then
    echo "wasm-bindgen-cli $want is needed (found: ${have:-none}):" >&2
    echo "  cargo install wasm-bindgen-cli --version $want --locked" >&2
    exit 1
fi

cargo build -p emu-web --release --target wasm32-unknown-unknown

rm -rf "$out"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-dir "$out" "$target/wasm32-unknown-unknown/release/emu_web.wasm"
if command -v wasm-opt >/dev/null 2>&1; then
    wasm-opt -O2 --enable-bulk-memory --enable-nontrapping-float-to-int "$out/emu_web_bg.wasm" -o "$out/emu_web_bg.wasm.opt"
    mv "$out/emu_web_bg.wasm.opt" "$out/emu_web_bg.wasm"
fi
cp packaging/web/index.html "$out/index.html"
for f in emu.svg emu-32.png emu-192.png emu-512.png; do
    cp "packaging/icons/$f" "$out/$f"
done
# for browsers and tools that ask the site root for /favicon.ico without reading the page
cp packaging/icons/emu.ico "$out/favicon.ico"
# (the program shows these too, in its About window)
cp LICENSE "$out/LICENSE.txt"
cp THIRD-PARTY-NOTICES.txt "$out/THIRD-PARTY-NOTICES.txt"
if [ -n "$name" ]; then
    # the name as a JSON string, in the "name" and "short_name" lines
    EMU_NAME=$name awk '
        BEGIN { n = ENVIRON["EMU_NAME"]; gsub(/\\/, "\\\\", n); gsub(/"/, "\\\"", n) }
        /^  "(name|short_name)": "/ { k = $0; sub(/:.*/, "", k); print k ": \"" n "\","; next }
        { print }
    ' packaging/web/manifest.webmanifest > "$out/manifest.webmanifest"
else
    cp packaging/web/manifest.webmanifest "$out/manifest.webmanifest"
fi
if [ -n "$font" ]; then
    mkdir -p "$out/fonts"
    cp "$font" "$out/fonts/ui.ttf"
fi
if [ -n "$site" ]; then
    cp "$site" "$out/site.toml"
fi
mkdir -p "$out/data"
if [ -n "$data" ]; then
    cp -R "$data"/. "$out/data/"
fi
# the images in data/<machine>/DISK, TAPE, SLOT and HDD, for the media panels
sh "$root/packaging/web/list_media.sh" "$out/data" >/dev/null
cat > "$out/data/README.txt" <<'EOF'
ROM images for the browser version, one folder per machine as on the desktop:
  data/<machine name>/ROM/<file>      e.g. data/PC-8801FH/ROM/n88.rom
The page also accepts ROM files from each user (kept in their browser), so this
folder can stay empty. ROM images are copyrighted: only put them on a server
that you alone can reach.
EOF
echo "emu $version" > "$out/VERSION"

# the service worker: keeps the page's files (offline, installed app); a build
# whose files differ is a new version, which the open page offers to switch to.
# site.toml and manifest.webmanifest stay out: the site may change them at any
# time (they are read from the server, the last copy kept for offline use). The
# license texts stay out too: the program has them
files=$(cd "$out" && find . -type f ! -path './data/*' ! -name sw.js ! -name site.toml ! -name manifest.webmanifest ! -name LICENSE.txt ! -name THIRD-PARTY-NOTICES.txt |sed 's|^\./||' | LC_ALL=C sort)
# shellcheck disable=SC2086
build=$(cd "$out" && cat $files | cksum | awk '{print $1}')
list=$(for f in ./ $files; do printf "'%s', " "$f"; done | sed 's/, $//')
sed -e "s|@VERSION@|$version|" -e "s|@BUILD@|$version-$build|" -e "s|@FILES@|$list|" packaging/web/sw.js > "$out/sw.js"

if [ "$zip" = 1 ]; then
    z="$root/dist/emu-$version-web.zip"
    rm -f "$z"
    if command -v zip >/dev/null 2>&1; then
        (cd "$out" && zip -qr "$z" .)
    elif command -v powershell.exe >/dev/null 2>&1; then
        powershell.exe -NoProfile -Command "Compress-Archive -Path '$(cygpath -w "$out")\\*' -DestinationPath '$(cygpath -w "$z")'"
    else
        echo "no zip tool found; skipped the zip" >&2
    fi
fi
echo "$out"
