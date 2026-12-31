#!/usr/bin/env bash
# Arma la .app universal y su .dmg con lo que ya compiló cargo para los dos tipos de Mac.
# Uso: bash scripts/package-mac.sh <binario> <Nombre de la app> <salida.dmg>
# Lee packaging/mac/Info.plist (y entitlements.plist, si existe).
set -euo pipefail

binary=$1
name=$2
output=$3
version=$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"(.*)".*/\1/')
work=target/mac
app="$work/dmg/$name.app"

rm -rf "$work"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/AppIcon.iconset" "$(dirname "$output")"

lipo -create -output "$app/Contents/MacOS/$binary" \
  "target/aarch64-apple-darwin/release/$binary" \
  "target/x86_64-apple-darwin/release/$binary"
sed "s/@VERSION@/$version/g" packaging/mac/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

for size in 16 32 128 256 512; do
  sips -z $size $size assets/logo/app-icon-1024.png --out "$work/AppIcon.iconset/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) assets/logo/app-icon-1024.png --out "$work/AppIcon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/AppIcon.iconset" -o "$app/Contents/Resources/AppIcon.icns"

entitlements=packaging/mac/entitlements.plist
if [ -f "$entitlements" ]; then
  bash scripts/sign-mac.sh "$app" "$entitlements"
else
  bash scripts/sign-mac.sh "$app"
fi

ln -s /Applications "$work/dmg/Applications"
# hdiutil falla a veces con «Resource busy» en los equipos de GitHub.
for attempt in 1 2 3; do
  hdiutil create -volname "$name" -srcfolder "$work/dmg" -ov -format UDZO "$output" && break
  [ "$attempt" -lt 3 ] || exit 1
  sleep 5
done
bash scripts/sign-mac.sh "$output"
