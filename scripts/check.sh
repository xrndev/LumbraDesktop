#!/bin/sh
# Comprobación rápida de la app con los errores resumidos (interfaz y Rust).
cd "$(dirname "$0")/.." || exit 1
cargo check -p lumbra-desktop --features guion --tests --message-format short 2>&1 \
  | grep -E '(error|warning)|slint:[0-9]+:|Finished' | grep -v CompileError | sed -E 's#[A-Z]:\\.*\\(ui|src)\\#\1/#' | cut -c1-230 | head -"${1:-60}"
