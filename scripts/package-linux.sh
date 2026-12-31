#!/usr/bin/env bash
# Arma el .deb y el AppImage con lo que ya compiló `cargo build --release`.
# Uso: bash scripts/package-linux.sh <binario> <salida, sin extensión>
# Lee packaging/linux/<binario>.desktop y [package.metadata.deb] de Cargo.toml. Necesita cargo-deb.
set -euo pipefail

binary=$1
output=$2
work=target/linux
rm -rf "$work"
mkdir -p "$work" "$(dirname "$output")"

cargo deb --no-build --locked --output "$output.deb"

tool="$work/linuxdeploy.AppImage"
curl -fsSL --retry 3 -o "$tool" \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
echo "c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  $tool" | sha256sum --check
chmod +x "$tool"
export APPIMAGE_EXTRACT_AND_RUN=1 LDAI_OUTPUT="$output.AppImage"
"$tool" --appdir "$work/AppDir" \
  --executable "target/release/$binary" \
  --desktop-file "packaging/linux/$binary.desktop" \
  --icon-file assets/logo/app-icon-256.png --icon-filename "$binary" \
  --output appimage
chmod +x "$output.AppImage"
