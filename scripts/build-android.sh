#!/usr/bin/env bash
# Build the Android app.
#
#   scripts/build-android.sh rust       only the Rust library and Kotlin bindings
#   scripts/build-android.sh [TASK...]  the above, then Gradle (default: debug APK,
#                                       unit tests, lint)
#
# Needs ANDROID_HOME with an NDK, JDK 17 or newer, and the Rust targets below.
# ABIS="arm64-v8a" builds for real phones only.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
export ANDROID_HOME
ndk=${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/28.2.13676358}
bin=$ndk/toolchains/llvm/prebuilt/$(uname -s | tr '[:upper:]' '[:lower:]')-x86_64/bin
api=28
gen=android-app/app/build/rust

for abi in ${ABIS:-arm64-v8a armeabi-v7a x86_64}; do
    case $abi in
    arm64-v8a) t=aarch64-linux-android c=aarch64-linux-android ;;
    armeabi-v7a) t=armv7-linux-androideabi c=armv7a-linux-androideabi ;;
    x86_64) t=x86_64-linux-android c=x86_64-linux-android ;;
    *) echo "unknown ABI $abi" >&2; exit 2 ;;
    esac
    v=$(tr 'a-z-' 'A-Z_' <<<"$t")
    export "CARGO_TARGET_${v}_LINKER=$bin/$c$api-clang"
    export "CC_${t//-/_}=$bin/$c$api-clang" "AR_${t//-/_}=$bin/llvm-ar"
    cargo build --locked --release --target "$t" -p sb-uniffi
    install -D "target/$t/release/libsensbridge.so" "$gen/jniLibs/$abi/libsensbridge.so"
done
# The bindings describe the API, which does not depend on the target. The app's
# tests on the PC load this library and start the daemon.
cargo build --locked -p sb-uniffi --features bindgen -p sensbridge-pi
target/debug/uniffi-bindgen generate --library target/debug/libsensbridge.so --language kotlin --no-format --out-dir "$gen/kotlin"

[ "${1:-}" = rust ] && exit
[ $# -gt 0 ] || set -- assembleDebug testDebugUnitTest lintDebug
# Binaries stay out of the repository; the wrapper's loader comes from Gradle's own.
jar=android-app/gradle/wrapper/gradle-wrapper.jar
sum=497c8c2a7e5031f6aa847f88104aa80a93532ec32ee17bdb8d1d2f67a194a9c7
if ! sha256sum --status -c - <<<"$sum  $jar" 2>/dev/null; then
    curl -fsSL -o "$jar.new" https://raw.githubusercontent.com/gradle/gradle/v9.6.1/gradle/wrapper/gradle-wrapper.jar
    sha256sum -c - <<<"$sum  $jar.new"
    mv "$jar.new" "$jar"
fi
exec android-app/gradlew -p android-app "$@"
