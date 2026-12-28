#!/bin/sh
# adb contra el emulador de pruebas, sin que Git Bash cambie las rutas del aparato.
export MSYS_NO_PATHCONV=1
exec "${ANDROID_HOME:-$LOCALAPPDATA/Android/Sdk}/platform-tools/adb.exe" -s "${APARATO:-emulator-5580}" "$@"
