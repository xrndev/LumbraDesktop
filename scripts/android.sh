#!/bin/sh
# Crea target/android/Lumbra-<versión>-<procesador>.apk. Uso: scripts/android.sh [arm64|arm|x86_64] [rapido|release]
cd "$(dirname "$0")/.." || exit 1
. scripts/android-entorno.sh "${1:-arm64}"
PROFILE="${2:-rapido}"; OUT=target/android; TOOLS="$SDK/build-tools/36.0.0"; JAR="$SDK/platforms/android-36/android.jar"
AAR="$OUT/descargas/libmpv-1.1.0.aar"; mkdir -p "$OUT/descargas"
[ -f "$AAR" ] || curl -sfL -o "$AAR" https://repo1.maven.org/maven2/dev/jdtech/mpv/libmpv/1.1.0/libmpv-1.1.0.aar
echo "20fd972e70d8e73bf8900d911f3ae0eeae354606baeb0fe58caa1a6380e196aa  $AAR" | sha256sum -c --quiet || exit 1
# El sustituto de rquickjs-sys no debe quedar escrito en Cargo.lock.
cp Cargo.lock "$OUT/Cargo.lock.antes"
# Slint deja que la página robe el gesto a una fila que se mueve de lado: se compila con el arreglo.
FROM=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/i-slint-core-1.19.1 | head -1)
[ -d "$OUT/i-slint-core" ] || { cp -r "$FROM" "$OUT/i-slint-core.a" && patch -s -p1 -d "$OUT/i-slint-core.a" < scripts/slint-gestos.patch && mv "$OUT/i-slint-core.a" "$OUT/i-slint-core" || exit 1; }
CARGO_ANDROID="$CARGO_ANDROID --config patch.crates-io.i-slint-core.path=\"$(cygpath -m "$PWD")/$OUT/i-slint-core\""
# Slint tampoco atiende las teclas de vídeo de los mandos: se pasan como F13 a F19, que recogen el reproductor y las pantallas.
# Skia no se publica para 32 bits: ahí se dibuja con FemtoVG, como en Windows. LUMBRA_DIBUJO=femtovg lo prueba en los demás.
[ "$ABI" = armeabi-v7a ] && LUMBRA_DIBUJO=femtovg
KEYS="$OUT/i-slint-backend-android-activity${LUMBRA_DIBUJO:+-$LUMBRA_DIBUJO}"
[ -d "$KEYS" ] || { cp -r "${FROM%/*}/i-slint-backend-android-activity-1.19.1" "$KEYS.a" && for k in MediaPlayPause:F13 MediaRewind:F14 MediaSkipBackward:F14 MediaFastForward:F15 MediaSkipForward:F15 MediaNext:F16 Search:F17 MediaPlay:F18 MediaPause:F19 MediaStop:Back ButtonA:Return ButtonB:Back; do
  sed -i "s/Keycode::${k%:*} => None,/Keycode::${k%:*} => Some(Key::${k#*:}.into()),/" "$KEYS.a/androidwindowadapter.rs"; done
  [ -z "$LUMBRA_DIBUJO" ] || { cp scripts/android-femtovg.rs "$KEYS.a/femtovg.rs" && patch -s -p1 -d "$KEYS.a" < scripts/android-femtovg.patch || exit 1; }
  mv "$KEYS.a" "$KEYS" || exit 1; }
CARGO_ANDROID="$CARGO_ANDROID --config patch.crates-io.i-slint-backend-android-activity.path=\"$(cygpath -m "$PWD")/$KEYS\""
# Donde la aplicación busca versiones nuevas. LUMBRA_CUENTAS, si está, es el servidor de cuentas.
export LUMBRA_REPO="${LUMBRA_REPO:-xrndev/LumbraDesktop}"
# Sin esto, el programa lleva escrita la carpeta personal de quien lo compila.
[ "$PROFILE" = release ] && export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$(cygpath -w "$HOME")=~" && export "CFLAGS_$U=--target=${CLANG}26 -ffile-prefix-map=$(cygpath -m "$HOME")=~" "CXXFLAGS_$U=--target=${CLANG}26 -ffile-prefix-map=$(cygpath -m "$HOME")=~"
FEATURES=; [ "$PROFILE" = rapido ] && FEATURES="--features prueba"
cargo build -p lumbra-android $FEATURES --profile "$PROFILE" $CARGO_ANDROID --message-format short 2>&1 | grep -E "error|warning|Finished"
cp "$OUT/Cargo.lock.antes" Cargo.lock
LIB="target/$TARGET/$PROFILE/liblumbra.so"; [ -f "$LIB" ] || exit 1
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); CODE=$(echo "$VERSION" | awk -F. '{print $1*10000+$2*100+$3}')
DIR="$OUT/apk-$ABI"; mkdir -p "$DIR/lib/$ABI"
"$BIN/llvm-strip.exe" -o "$DIR/lib/$ABI/liblumbra.so" "$LIB"
unzip -qoj "$AAR" "jni/$ABI/*" -x "jni/$ABI/libplayer.so" -d "$DIR/lib/$ABI"
"$TOOLS/aapt2.exe" compile --dir apps/android/res -o "$DIR/res.zip" || exit 1
# El paquete de pruebas deja entrar en sus datos con `adb shell run-as app.lumbra`.
DEBUG=; [ "$PROFILE" = rapido ] && DEBUG=--debug-mode
"$TOOLS/aapt2.exe" link $DEBUG -o "$DIR/base.apk" -I "$JAR" --manifest apps/android/AndroidManifest.xml --min-sdk-version 26 --target-sdk-version 35 --version-name "$VERSION" --version-code "$CODE" "$DIR/res.zip" || exit 1
# El poco Java que hace falta: ventana flotante, brillo y aviso de descargas.
rm -rf "$DIR/clases"; mkdir -p "$DIR/clases"
"${JAVA_HOME:+$JAVA_HOME/bin/}javac" -nowarn --release 11 -encoding UTF-8 -cp "$JAR" -d "$DIR/clases" apps/android/java/app/lumbra/*.java 2>&1 | grep -v "^Note"
"${JAVA_HOME:+$JAVA_HOME/bin/}java" -cp "$TOOLS/lib/d8.jar" com.android.tools.r8.D8 --release --min-api 26 --lib "$JAR" --output "$DIR" "$DIR"/clases/app/lumbra/*.class || exit 1
(cd "$DIR" && "${JAVA_HOME:+$JAVA_HOME/bin/}jar" uf base.apk lib classes.dex) || exit 1
"$TOOLS/zipalign.exe" -f -P 16 4 "$DIR/base.apk" "$DIR/alineado.apk" || exit 1
# La firma definitiva vive fuera del repositorio. Sin ella no se podrían publicar más actualizaciones: hay que tener copia.
FIRMA="${LUMBRA_FIRMA:-$HOME/.lumbra-firma}"
if [ -f "$FIRMA/lumbra.keystore" ]; then KEY="$FIRMA/lumbra.keystore"; PASS="file:$(cygpath -m "$FIRMA/clave.txt")"
else
  echo "AVISO: firmado con una clave de pruebas; no sirve para publicar"
  KEY="$OUT/pruebas.keystore"; PASS=pass:android
  [ -f "$KEY" ] || "${JAVA_HOME:+$JAVA_HOME/bin/}keytool" -genkeypair -keystore "$KEY" -storepass android -alias pruebas -keyalg RSA -keysize 2048 -validity 10000 -dname CN=Lumbra >/dev/null 2>&1
fi
APK="$OUT/Lumbra-$VERSION-$ABI.apk"
"${JAVA_HOME:+$JAVA_HOME/bin/}java" -jar "$TOOLS/lib/apksigner.jar" sign --ks "$(cygpath -m "$KEY")" --ks-pass "$PASS" --out "$APK" "$DIR/alineado.apk" && ls -la "$APK"
