#!/usr/bin/env bash
# Abre un programa en una pantalla virtual, comprueba que muestre su ventana, que no esté en
# blanco y que siga abierto, y guarda una captura.
# Uso: bash scripts/smoke-linux.sh <captura.png> <título de la ventana> <programa> [argumentos]
set -euo pipefail

if [ -z "${SMOKE_INNER:-}" ]; then
  export SMOKE_INNER=1
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- bash "$0" "$@"
fi

shot=$1
title=$2
shift 2
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1

"$@" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT

check_alive() {
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "Error: el programa se cerró solo." >&2
    exit 1
  fi
}

found=""
for _ in $(seq 40); do
  check_alive
  if xdotool search --onlyvisible --name "$title" >/dev/null 2>&1; then
    found=1
    break
  fi
  sleep 1
done
sleep 10 # tiempo para que dibuje su contenido
import -window root "$shot"
check_alive
if [ -z "$found" ]; then
  echo "Error: no apareció la ventana \"$title\"." >&2
  exit 1
fi

colors=$(identify -format %k "$shot")
echo "Ventana abierta. Colores en la captura: $colors."
if [ "$colors" -lt 16 ]; then
  echo "Error: la ventana está en blanco." >&2
  exit 1
fi
