#!/usr/bin/env bash
# Instala la app desde el .dmg, revisa su firma y que sirva en los dos tipos de Mac, la abre y
# comprueba que siga abierta. Guarda una captura.
# Uso: bash scripts/smoke-mac.sh <archivo.dmg> <captura.png> [argumentos de la app]
set -euo pipefail

dmg=$1
shot=$2
shift 2
volume=$(mktemp -d)
hdiutil attach "$dmg" -nobrowse -readonly -mountpoint "$volume"
source_app=$(find "$volume" -maxdepth 1 -name '*.app' -print -quit)
app="/Applications/$(basename "$source_app")"
rm -rf "$app"
ditto "$source_app" "$app"
hdiutil detach "$volume"

codesign --verify --deep --strict --verbose=2 "$app"
binary="$app/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")"
lipo "$binary" -verify_arch arm64 x86_64

open "$app" ${@+--args "$@"}
sleep 20
screencapture -x "$shot" || echo "Aviso: no se pudo guardar la captura."
if ! pgrep -f "$binary" >/dev/null; then
  echo "Error: la app se cerró sola." >&2
  find "$HOME/Library/Logs/DiagnosticReports" -name '*.ips' -mmin -5 -exec head -c 6000 {} \; 2>/dev/null || true
  exit 1
fi
echo "La app sigue abierta."
pkill -f "$binary"
