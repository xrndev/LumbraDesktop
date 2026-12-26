#!/bin/sh
# Ejecuta un guión en la app real. Uso: scripts/ui.sh <carpeta-salida> "<guión>" [vídeo]
# Datos en <carpeta-salida>/datos, nunca en los del usuario. Órdenes del guión: apps/desktop/src/guion.rs
# Varios a la vez: compilar una vez con "scripts/ui.sh --build" y lanzar cada uno con SIN_COMPILAR=1.
# Orden "frame nombre": fotograma con el vídeo incluido ("shot" solo recoge la interfaz). CAPTURA=1: mide la memoria al aparecer marca.png.
cd "$(dirname "$0")/.." || exit 1
if [ -z "$SIN_COMPILAR" ]; then
  LOG=$(cargo build --profile rapido -p lumbra-desktop --features guion --message-format short 2>&1) || { echo "$LOG" | grep -E "error|-->" | head -20; echo "NO COMPILA"; exit 1; }
  cp -u third_party/libmpv/libmpv-2.dll target/rapido/
fi
[ "$1" = --build ] && exit 0
OUT="$1"; mkdir -p "$OUT/datos"; rm -f "$OUT/marca.png" "$OUT/pid.txt" "$OUT/guion.txt"
if [ -n "$CAPTURA" ]; then
  ( n=0; while [ ! -f "$OUT/marca.png" ] && [ $n -lt 160 ]; do sleep 0.5; n=$((n+1)); done
    powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/captura.ps1 -Out "$OUT/ventana.png" -Id "$(cat "$OUT/pid.txt")" ) &
fi
LUMBRA_DATA="$OUT/datos" LUMBRA_OUT="$OUT" LUMBRA_GUION="$2; quit" timeout 90 target/rapido/lumbra.exe ${3:+"$3"} 2> "$OUT/errores.txt"
echo "salida: $?"; wait; cat "$OUT/guion.txt"; head -20 "$OUT/errores.txt"
