#!/usr/bin/env bash
# Builds build/embed-harness.apk from the PI_LINUX_DIR artifact (scripts/build-embed-artifact.sh)
# plus pi-env at pi-mobile's asset path, so the S24 run uses exactly what pi-mobile ships.
# Usage: scripts/build-embed-harness.sh ARTIFACT PI_ENV_BINARY
set -euo pipefail
artifact=${1:?usage: build-embed-harness.sh ARTIFACT PI_ENV_BINARY}
pi_env=${2:?usage: build-embed-harness.sh ARTIFACT PI_ENV_BINARY}
artifact=$(cd "$artifact" && pwd)
pi_env=$(cd "$(dirname "$pi_env")" && pwd)/$(basename "$pi_env")
cd "$(dirname "$0")/.."
sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}
tools=$sdk/build-tools/36.0.0
api=$sdk/platforms/android-36/android.jar
if [[ -z ${JAVA_HOME:-} && -d /opt/homebrew/opt/openjdk@21 ]]; then
    export JAVA_HOME=/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home
fi
if [[ -n ${JAVA_HOME:-} ]]; then export PATH="$JAVA_HOME/bin:$PATH"; fi
out=$PWD/build/embed-harness.apk
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/classes" "$work/apk/lib" "$work/apk/assets/public/pi-env"
cp -R "$artifact/jniLibs/arm64-v8a" "$work/apk/lib/"
cp -R "$artifact/assets/pi-linux" "$work/apk/assets/"
gzip -9c "$pi_env" > "$work/apk/assets/public/pi-env/linux-arm64.bin.gzip"
javac --release 17 -Xlint:all -Werror -cp "$api" -d "$work/classes" $(find embed/harness/src -name '*.java')
"$tools/d8" --min-api 34 --lib "$api" --output "$work/apk" $(find "$work/classes" -name '*.class')
"$tools/aapt2" link -I "$api" --manifest embed/harness/AndroidManifest.xml -o "$work/base.apk"
cp "$work/base.apk" "$work/unsigned.apk"
(cd "$work/apk" && zip -q -0 ../unsigned.apk classes.dex lib/arm64-v8a/*.so && zip -q -9 ../unsigned.apk -r assets)
"$tools/zipalign" -f -P 16 4 "$work/unsigned.apk" "$work/aligned.apk"
# App-local build identity only, as the step 3 test app's.
key=build/embed-harness.keystore
if [[ ! -f $key ]]; then
    keytool -genkeypair -noprompt -storetype PKCS12 -keystore "$key" -storepass android -alias embed \
        -keyalg RSA -keysize 2048 -validity 3650 -dname 'CN=pi-linux embed test' >/dev/null
fi
"$tools/apksigner" sign --ks "$key" --ks-pass pass:android --v4-signing-enabled false \
    --out "$out" "$work/aligned.apk"
"$tools/apksigner" verify "$out"
wc -c "$out"
