#!/usr/bin/env bash
# Builds the core for the Android app: stripped release libraries for both ABIs in
# OUT_DIR/jniLibs, and the Kotlin bindings in OUT_DIR/kotlin.
#
#   android/build-core.sh OUT_DIR [kotlin|jniLibs]
#
# Needs cargo-ndk and the Android NDK (ANDROID_NDK_HOME, else ANDROID_HOME/ndk/29.0.14206865).
set -euo pipefail

out=${1:?usage: android/build-core.sh OUT_DIR [kotlin|jniLibs]}
component=${2:-all}
case "$component" in
    kotlin|jniLibs|all) ;;
    *) echo "Unknown core component: $component" >&2; exit 2 ;;
esac
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
source "$root/scripts/cargo-env.sh"
canopy_cargo_env "$root" android
mkdir -p -- "$out"
out=$(cd -- "$out" && pwd)
: "${ANDROID_HOME:=$HOME/Android/Sdk}"
: "${ANDROID_NDK_HOME:=$ANDROID_HOME/ndk/29.0.14206865}"
export ANDROID_HOME ANDROID_NDK_HOME
cd -- "$root"

if [[ $component != kotlin ]]; then
    CARGO_PROFILE_RELEASE_STRIP=symbols cargo ndk -t arm64-v8a -t x86_64 --platform 26 \
        -o "$out/jniLibs" build --locked --release -p canopy-android --features sync,blocking --lib

    # Android 15 devices with 16 KB pages refuse libraries whose LOAD segments are not aligned.
    readelf=$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -name llvm-readelf | head -n 1)
    [ -x "$readelf" ] || { echo "llvm-readelf is missing from $ANDROID_NDK_HOME" >&2; exit 1; }
    for abi in arm64-v8a x86_64; do
        lib=$out/jniLibs/$abi/libcanopy_android.so
        loads=$("$readelf" -lW "$lib" | awk '$1 == "LOAD"')
        misaligned=$(awk '$NF != "0x4000"' <<<"$loads")
        if [ -n "$misaligned" ]; then
            printf '%s: LOAD segments not aligned to 0x4000:\n%s\n' "$lib" "$misaligned" >&2
            exit 1
        fi
        printf '%s: %s LOAD segments aligned to 0x4000, %s bytes\n' \
            "$abi" "$(wc -l <<<"$loads")" "$(stat -c %s "$lib")"
    done
fi
[[ $component != jniLibs ]] || exit 0

# The release libraries are stripped, so the bindings come from a host build's metadata.
cargo build --locked -p canopy-android --features bindgen,sync,blocking --lib
rm -rf -- "$out/kotlin"
cargo run --locked -p canopy-android --features bindgen,sync,blocking --bin uniffi-bindgen -- \
    generate --language kotlin --no-format --out-dir "$out/kotlin" \
    "$CARGO_TARGET_DIR/debug/libcanopy_android.so"
find "$out/kotlin" -name '*.kt' -printf 'kotlin: %P, %s bytes\n'
