#!/usr/bin/env bash
# Firma una .app o un .dmg. Sin certificado usa una firma local (ad hoc), que macOS pide
# autorizar a mano. Con los secretos de Apple firma con Developer ID y notariza el .dmg.
# Uso: bash scripts/sign-mac.sh <App.app|archivo.dmg> [entitlements.plist]
#
# Secretos, con los mismos nombres que usa Tauri: APPLE_CERTIFICATE (.p12 en base64),
# APPLE_CERTIFICATE_PASSWORD, APPLE_SIGNING_IDENTITY, APPLE_ID, APPLE_PASSWORD (contraseña de
# app) y APPLE_TEAM_ID.
set -euo pipefail

target=$1
entitlements=${2:-}

if [ -z "${APPLE_CERTIFICATE:-}" ]; then
  if [ -d "$target" ]; then
    xattr -cr "$target"
    codesign --force --deep --sign - ${entitlements:+--entitlements "$entitlements"} "$target"
    codesign --verify --deep --strict "$target"
  fi
  echo "Firma local: no hay certificado de Apple."
  exit 0
fi

work=$(mktemp -d)
keychain="$work/signing.keychain-db"
password=$(uuidgen)
trap 'security delete-keychain "$keychain" 2>/dev/null || true; rm -rf "$work"' EXIT
printf '%s' "$APPLE_CERTIFICATE" | base64 --decode > "$work/certificate.p12"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/certificate.p12" -k "$keychain" -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
security list-keychains -d user -s "$keychain" $(security list-keychains -d user | tr -d '"')

if [ -d "$target" ]; then
  xattr -cr "$target"
  codesign --force --deep --options runtime --timestamp --sign "$APPLE_SIGNING_IDENTITY" \
    ${entitlements:+--entitlements "$entitlements"} "$target"
  codesign --verify --deep --strict "$target"
  exit 0
fi

codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$target"
xcrun notarytool submit "$target" --wait \
  --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID"
xcrun stapler staple "$target"
