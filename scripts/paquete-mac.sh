#!/bin/sh
# Crea target/paquetes/Lumbra-<versión>-macos-<procesador>.zip con Lumbra.app y libmpv dentro. Uso previo: brew install mpv dylibbundler
# La firma es local: sin cuenta de desarrollador de Apple, la primera vez hay que abrirla desde Ajustes › Privacidad y seguridad.
set -e
cd "$(dirname "$0")/.."
export LUMBRA_REPO="${LUMBRA_REPO:-xrndev/LumbraDesktop}" MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-$(sw_vers -productVersion | cut -d. -f1).0}"
# Sin esto, el programa lleva escrita la carpeta personal de quien lo compila.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~" CFLAGS="-ffile-prefix-map=$HOME=~"
cargo build --release --locked -p lumbra-desktop
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); ARCH=$(uname -m)
APP=target/paquetes/Lumbra.app; rm -rf "$APP"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/libs"
cp target/release/lumbra "$APP/Contents/MacOS/lumbra"
cp "$(brew --prefix mpv)/lib/libmpv.2.dylib" "$APP/Contents/MacOS/libmpv.2.dylib"
chmod u+w "$APP/Contents/MacOS/libmpv.2.dylib"
# Copia todo lo que necesita libmpv y cambia las rutas para que lo busque dentro.
dylibbundler -of -b -x "$APP/Contents/MacOS/libmpv.2.dylib" -d "$APP/Contents/libs" -p @executable_path/../libs/ > target/paquetes/bibliotecas.txt
# dylibbundler puede repetir la ruta de búsqueda, y macOS no carga una biblioteca que la lleve dos veces.
for f in "$APP"/Contents/MacOS/*.dylib "$APP"/Contents/libs/*; do
  otool -l "$f" | awk '/LC_RPATH/ { r = 1 } r && $1 == "path" { print $2; r = 0 }' | sort | uniq -d | while read -r ruta; do
    while [ "$(otool -l "$f" | grep -cF "path $ruta (")" -gt 1 ]; do install_name_tool -delete_rpath "$ruta" "$f"; done
  done
done
ICON=target/paquetes/lumbra.iconset; rm -rf "$ICON"; mkdir -p "$ICON"
sips -s format png apps/desktop/assets/icon.ico --out target/paquetes/icono.png > /dev/null
for n in 16 32 128 256; do sips -z $n $n target/paquetes/icono.png --out "$ICON/icon_${n}x${n}.png" > /dev/null; done
iconutil -c icns "$ICON" -o "$APP/Contents/Resources/lumbra.icns"
cp LICENSE TERCEROS.md "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<FIN
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Lumbra</string>
<key>CFBundleIdentifier</key><string>app.lumbra</string>
<key>CFBundleExecutable</key><string>lumbra</string>
<key>CFBundleIconFile</key><string>lumbra</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoads</key><true/></dict>
<key>NSLocalNetworkUsageDescription</key><string>Para enviar vídeo a la tele y usar el mando desde el móvil.</string>
</dict></plist>
FIN
codesign --force --deep --sign - "$APP"
codesign --verify --deep "$APP"
ditto -c -k --keepParent "$APP" "target/paquetes/Lumbra-$VERSION-macos-$ARCH.zip"
ls -l target/paquetes/*.zip
