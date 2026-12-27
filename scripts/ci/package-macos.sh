#!/bin/bash
# Run only on an ephemeral macOS runner. Package the exact app used in the launch tests.
set -euo pipefail
umask 077
app="${1:?missing Tauri app}"
out="${2:?missing destination DMG}"
mode="${3:?missing signing mode}"
test -d "$app/Contents/MacOS"
test ! -e "$out"
mkdir -p "$(dirname "$out")"
temp="$(mktemp -d "${RUNNER_TEMP:?}/gravity-sign.XXXXXX")"
keychain="$temp/gravity.keychain-db"
cleanup() {
  if [[ -f "$keychain" ]]; then
    security delete-keychain "$keychain" || true
  fi
  rm -rf -- "$temp"
}
trap cleanup EXIT
mkdir "$temp/image"
bundle="$temp/image/GRAVITY.app"
ditto "$app" "$bundle"
ln -s /Applications "$temp/image/Applications"

case "$mode" in
  test)
    # Both native architectures need a consistent resource seal on the final bundle.
    codesign --force --sign - --timestamp=none "$bundle"
    ;;
  distribution)
    : "${APPLE_CERTIFICATE:?missing Developer ID Application P12}"
    : "${APPLE_CERTIFICATE_PASSWORD:?missing P12 password}"
    : "${APPLE_API_KEY_B64:?missing App Store Connect team key}"
    : "${APPLE_API_KEY_ID:?missing App Store Connect key ID}"
    : "${APPLE_API_ISSUER:?missing App Store Connect issuer ID}"
    printf '%s' "$APPLE_CERTIFICATE" | base64 -D > "$temp/developer.p12"
    printf '%s' "$APPLE_API_KEY_B64" | base64 -D > "$temp/notary.p8"
    keypass="$(openssl rand -hex 32)"
    security create-keychain -p "$keypass" "$keychain"
    security set-keychain-settings -lut 3600 "$keychain"
    security unlock-keychain -p "$keypass" "$keychain"
    security import "$temp/developer.p12" -k "$keychain" -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
    security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$keypass" "$keychain" >/dev/null
    unset APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_API_KEY_B64 keypass
    identity="$(security find-identity -v -p codesigning "$keychain" | awk '/"Developer ID Application: / {print $2}')"
    [[ "$identity" =~ ^[0-9a-fA-F]{40}$ ]] || { echo "Expected one valid Developer ID Application identity" >&2; exit 1; }
    sign() {
      codesign --keychain "$keychain" --force --sign "$identity" --timestamp "$@"
    }
    notarize() {
      xcrun notarytool submit "$1" --key "$temp/notary.p8" --key-id "$APPLE_API_KEY_ID" \
        --issuer "$APPLE_API_ISSUER" --wait --timeout 30m --output-format json > "$temp/status.json"
      result="$(plutil -extract status raw -o - "$temp/status.json")"
      echo "Apple notarization status $result"
      test "$result" = Accepted
      xcrun stapler staple "$2"
      xcrun stapler validate "$2"
    }
    sign --options runtime "$bundle"
    codesign --verify --strict --deep --verbose=2 "$bundle"
    ditto -c -k --keepParent "$bundle" "$temp/GRAVITY.zip"
    notarize "$temp/GRAVITY.zip" "$bundle"
    spctl --assess --type execute --verbose=4 "$bundle"
    ;;
  *) echo "Invalid signing mode" >&2; exit 1 ;;
esac
codesign --verify --strict --deep --verbose=2 "$bundle"
hdiutil create -volname GRAVITY -srcfolder "$temp/image" -fs HFS+ -format UDZO "$out"
if [[ "$mode" = distribution ]]; then
  sign "$out"
  notarize "$out" "$out"
  codesign --verify --strict --verbose=2 "$out"
  spctl --assess --type open --context context:primary-signature --verbose=4 "$out"
fi
hdiutil verify "$out"
(cd "$(dirname "$out")" && shasum -a 256 "$(basename "$out")" > "$(basename "$out").sha256")
