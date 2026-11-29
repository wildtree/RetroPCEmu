#!/bin/sh
# Builds the Android app into dist/emu-<version>-android.apk: the browser version
# (packaging/web/build.sh) inside a WebView (src/emu/android/MainActivity.java).
#   sh packaging/android/build.sh [--font <ttf/otf>] [--data <folder>]
#
#   --font  Japanese interface font put in the APK. Without one, Japanese-language
#           devices use the system's Noto Sans CJK; others show English.
#   --data  folder laid out like the desktop data folder (<machine>/ROM/...) put
#           in the APK. ROM images are copyrighted: keep such an APK to yourself.
#
# Needs what packaging/web/build.sh needs, a JDK (javac, jar, keytool) and the Android
# SDK (build-tools and a platform, as Android Studio installs them; found through
# ANDROID_HOME, ANDROID_SDK_ROOT or the usual places). No Gradle. The APK is
# signed with the Android debug key (~/.android/debug.keystore, made if missing)
# unless EMU_ANDROID_KEYSTORE, EMU_ANDROID_KEY_ALIAS and EMU_ANDROID_KEY_PASS
# name another. Works in Linux shells and Git Bash on Windows.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

web_args=""
while [ $# -gt 0 ]; do
    case "$1" in
        --font|--data) web_args="$web_args $1 $2"; shift 2 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

min_api=24
target_api=35

version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
# 0.9.2 -> 902
code=$(echo "$version" | awk -F. '{ print $1 * 10000 + $2 * 100 + $3 }')

sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
if [ -z "$sdk" ]; then
    for d in "${LOCALAPPDATA:-}/Android/Sdk" "$HOME/Android/Sdk" "$HOME/Library/Android/sdk"; do
        if [ -d "$d/build-tools" ]; then sdk=$d; break; fi
    done
fi
if [ -z "$sdk" ] || [ ! -d "$sdk/build-tools" ]; then
    echo "Android SDK not found: set ANDROID_HOME" >&2
    exit 1
fi
bt=$(ls -d "$sdk"/build-tools/* | sort -V | tail -n 1)
platform=$(ls -d "$sdk"/platforms/android-* | sort -V | tail -n 1)
jar="$platform/android.jar"
if [ ! -f "$jar" ]; then
    echo "no Android platform in $sdk/platforms" >&2
    exit 1
fi
tool() {
    for x in "$bt/$1" "$bt/$1.exe" "$bt/$1.bat"; do
        if [ -f "$x" ]; then echo "$x"; return; fi
    done
    echo "$1 not found in $bt" >&2
    exit 1
}
aapt2=$(tool aapt2)
d8=$(tool d8)
zipalign=$(tool zipalign)
apksigner=$(tool apksigner)

# the page
# shellcheck disable=SC2086
sh packaging/web/build.sh $web_args

target=${CARGO_TARGET_DIR:-"$root/target"}
work="$target/android"
rm -rf "$work"
# pkg/ holds what goes into the APK besides the manifest and resources
mkdir -p "$work/classes" "$work/pkg/assets" "$work/res/mipmap-xxxhdpi"
cp packaging/icons/emu-192.png "$work/res/mipmap-xxxhdpi/ic_launcher.png"
cp -R dist/web "$work/pkg/assets/web"

# the activity
javac --release 11 -encoding UTF-8 -Xlint:-options -cp "$jar" -d "$work/classes" $(find packaging/android/src -name '*.java')
"$d8" --release --min-api "$min_api" --lib "$jar" --output "$work/pkg" $(find "$work/classes" -name '*.class')

# the package
"$aapt2" compile --dir "$work/res" -o "$work/res.zip"
"$aapt2" link -I "$jar" --manifest packaging/android/AndroidManifest.xml \
    --min-sdk-version "$min_api" --target-sdk-version "$target_api" \
    --version-code "$code" --version-name "$version" \
    -o "$work/unsigned.apk" "$work/res.zip"
# the JDK's jar names entries with "/" (aapt2 -A uses "\" on Windows)
jar --update --no-manifest --file "$work/unsigned.apk" -C "$work/pkg" .
"$zipalign" -p -f 4 "$work/unsigned.apk" "$work/aligned.apk"

ks=${EMU_ANDROID_KEYSTORE:-"$HOME/.android/debug.keystore"}
alias=${EMU_ANDROID_KEY_ALIAS:-androiddebugkey}
pass=${EMU_ANDROID_KEY_PASS:-android}
if [ ! -f "$ks" ] && [ -z "${EMU_ANDROID_KEYSTORE:-}" ]; then
    mkdir -p "$(dirname "$ks")"
    keytool -genkeypair -keystore "$ks" -storepass android -keypass android -alias androiddebugkey \
        -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
fi
out="$root/dist/emu-$version-android.apk"
"$apksigner" sign --ks "$ks" --ks-pass "pass:$pass" --key-pass "pass:$pass" --ks-key-alias "$alias" --out "$out" "$work/aligned.apk"
rm -f "$out.idsig"
echo "$out"
