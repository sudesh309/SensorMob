#!/usr/bin/env bash
# Sign an APK.
#
#   KEYSTORE_BASE64=... KEYSTORE_PASSWORD=... scripts/sign-apk.sh IN.apk OUT.apk
#   scripts/sign-apk.sh --throwaway IN.apk OUT.apk      with a key used only once
#
# The key comes from the environment, not from a file or argument, so that it
# leaves no trace here. docs/BUILD_GUIDE.md explains how to create one.
set -euo pipefail
throwaway=false
if [ "${1:-}" = --throwaway ]; then throwaway=true; shift; fi
[ $# = 2 ] || { sed -n '2,8s/^# \{0,1\}//p' "$0"; exit 2; }
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
key=$dir/key.p12
if [ $throwaway = true ]; then
    KEYSTORE_PASSWORD=$(head -c 24 /dev/urandom | base64)
    export KEYSTORE_PASSWORD
    "${JAVA_HOME:+$JAVA_HOME/bin/}keytool" -genkeypair -keystore "$key" -storetype PKCS12 -storepass:env KEYSTORE_PASSWORD -alias sensbridge \
        -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=SensBridge throwaway" 2>/dev/null
else
    : "${KEYSTORE_BASE64:?is missing}" "${KEYSTORE_PASSWORD:?is missing}"
    tr -d '[:space:]' <<<"$KEYSTORE_BASE64" | base64 --decode >"$key" || { echo "KEYSTORE_BASE64 is not valid Base64" >&2; exit 1; }
    unset KEYSTORE_BASE64
fi
tools=$(printf '%s\n' "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"/build-tools/36.*/ | sort -V | tail -1)
"$tools/zipalign" -c -P 16 4 "$1" || { echo "$1 is not aligned" >&2; exit 1; }
"$tools/apksigner" sign --ks "$key" --ks-type PKCS12 --ks-key-alias sensbridge --ks-pass env:KEYSTORE_PASSWORD \
    --v4-signing-enabled false --out "$2" "$1"
"$tools/apksigner" verify --print-certs "$2" | sed -n 's/^.*certificate SHA-256 digest: /Signing key (SHA-256): /p'
