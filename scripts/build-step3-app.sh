#!/usr/bin/env bash
set -euo pipefail
archive=${1:-}
if [[ -n $archive && $archive != /* ]]; then archive="$PWD/$archive"; fi
cd "$(dirname "$0")/.."
sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}
ndk=${NDK:-$sdk/ndk/30.0.16248370}
tools=$sdk/build-tools/36.0.0
api=$sdk/platforms/android-36/android.jar
if [[ -z ${JAVA_HOME:-} && -d /opt/homebrew/opt/openjdk@21 ]]; then
    export JAVA_HOME=/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home
fi
if [[ -n ${JAVA_HOME:-} ]]; then export PATH="$JAVA_HOME/bin:$PATH"; fi
out=$PWD/build/step3-app
mkdir -p "$out"
work=$(mktemp -d "$out/work.XXXXXX")
trap 'rm -rf "$work"' EXIT

make NDK="$ndk" build/libpilinux.so build/android/libxlat.a
clang=("$ndk"/toolchains/llvm/prebuilt/*/bin/aarch64-linux-android34-clang)
strip="$(dirname "${clang[0]}")/llvm-strip"
mkdir -p "$work/classes" "$work/lib/arm64-v8a" "$work/assets"
lib=$work/lib/arm64-v8a
"$strip" --strip-unneeded -o "$lib/libpilinux.so" build/libpilinux.so
"${clang[0]}" -shared -O2 -Wall -Wextra -Werror -fvisibility=hidden -Iinclude \
    -Wl,-z,max-page-size=16384,-soname,libpilinux_jni.so -L"$lib" \
    app/jni.c app/jni-store.c app/jni-network.c app/jni-measure.c -lpilinux -llog -landroid -o "$lib/libpilinux_jni.so"
"$strip" --strip-unneeded "$lib/libpilinux_jni.so"
"${clang[0]}" -shared -O2 -Wall -Wextra -Werror -fvisibility=hidden -Ixlat/include \
    -D_GNU_SOURCE -DXL_APP_TEST -DXL_TEST_HOOKS \
    -Wl,-z,max-page-size=16384,-soname,libpilinux_oracle.so,--exclude-libs,ALL \
    app/jni-oracle.c tests/t1.c tests/t1-native.S tests/xlat-shared.c tests/counter-native.c \
    xlat/cache.c xlat/table.c xlat/page.c xlat/emit.c build/android/libxlat.a -o "$lib/libpilinux_oracle.so"
"$strip" --strip-unneeded "$lib/libpilinux_oracle.so"
javac --release 17 -Xlint:all -Werror -cp "$api" -d "$work/classes" app/src/*.java
"$tools/d8" --min-api 34 --lib "$api" --output "$work" \
    $(find "$work/classes" -name '*.class')
"$tools/aapt2" link -I "$api" --manifest app/AndroidManifest.xml -o "$work/base.apk"
# App-local build identity only. The key is not used by other apps or checkouts.
key=$out/test.keystore
if [[ ! -f $key ]]; then
    keytool -genkeypair -noprompt -storetype PKCS12 -keystore "$work/test.keystore" \
        -storepass android -alias step3 -keyalg RSA -keysize 2048 -validity 3650 -dname 'CN=pi-linux test'
    ln "$work/test.keystore" "$key" 2>/dev/null || test -f "$key"
fi
build_apk() {
    local name=$1; shift
    cp "$work/base.apk" "$work/$name.apk"
    (cd "$work" && zip -q -0 "$name.apk" classes.dex lib/arm64-v8a/*.so "$@")
    if [[ $name == embedded ]]; then
        (cd "$work" && zip -q -9 "$name.apk" assets/bin/busybox assets/lib/ld-musl-aarch64.so.1)
    fi
    "$tools/zipalign" -f -P 16 4 "$work/$name.apk" "$work/$name-aligned.apk"
    "$tools/apksigner" sign --ks "$key" --ks-pass pass:android --v4-signing-enabled false \
        --out "$work/$name-signed.apk" "$work/$name-aligned.apk"
    "$tools/apksigner" verify "$work/$name-signed.apk"
    "$tools/zipalign" -c -P 16 4 "$work/$name-signed.apk"
    mv "$work/$name-signed.apk" "$out/$name.apk"
    wc -c "$out/$name.apk"
}
build_apk download
if [[ -n $archive ]]; then
    cp "$archive" "$work/assets/rootfs.tar.gz"
    # The writable bootstrap seeds BusyBox and its loader before guest tar.
    for file in bin/busybox lib/ld-musl-aarch64.so.1; do
        mkdir -p "$work/assets/${file%/*}"
        tar -xOzf "$archive" "./$file" > "$work/assets/$file"
        test -s "$work/assets/$file"
    done
    build_apk embedded assets/rootfs.tar.gz
fi
