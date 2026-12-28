#!/bin/sh
# Crea target/android/Lumbra-<versión>-<procesador>.apk, firmado con una clave de pruebas. Uso: scripts/android.sh [arm64|arm|x86_64] [rapido|release]
cd "$(dirname "$0")/.." || exit 1
. scripts/android-entorno.sh "${1:-arm64}"
PROFILE="${2:-rapido}"; OUT=target/android; TOOLS="$SDK/build-tools/36.0.0"; JAR="$SDK/platforms/android-36/android.jar"
AAR="$OUT/descargas/libmpv-1.1.0.aar"; mkdir -p "$OUT/descargas"
[ -f "$AAR" ] || curl -sfL -o "$AAR" https://repo1.maven.org/maven2/dev/jdtech/mpv/libmpv/1.1.0/libmpv-1.1.0.aar
echo "20fd972e70d8e73bf8900d911f3ae0eeae354606baeb0fe58caa1a6380e196aa  $AAR" | sha256sum -c --quiet || exit 1
# El sustituto de rquickjs-sys no debe quedar escrito en Cargo.lock.
cp Cargo.lock "$OUT/Cargo.lock.antes"
FEATURES=; [ "$PROFILE" = rapido ] && FEATURES="--features prueba"
cargo build -p lumbra-android $FEATURES --profile "$PROFILE" $CARGO_ANDROID --message-format short 2>&1 | grep -E "error|warning|Finished"
cp "$OUT/Cargo.lock.antes" Cargo.lock
LIB="target/$TARGET/$PROFILE/liblumbra.so"; [ -f "$LIB" ] || exit 1
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); CODE=$(echo "$VERSION" | awk -F. '{print $1*10000+$2*100+$3}')
DIR="$OUT/apk-$ABI"; mkdir -p "$DIR/lib/$ABI"
"$BIN/llvm-strip.exe" -o "$DIR/lib/$ABI/liblumbra.so" "$LIB"
unzip -qoj "$AAR" "jni/$ABI/*" -x "jni/$ABI/libplayer.so" -d "$DIR/lib/$ABI"
"$TOOLS/aapt2.exe" compile --dir apps/android/res -o "$DIR/res.zip" || exit 1
"$TOOLS/aapt2.exe" link -o "$DIR/base.apk" -I "$JAR" --manifest apps/android/AndroidManifest.xml --min-sdk-version 26 --target-sdk-version 35 --version-name "$VERSION" --version-code "$CODE" "$DIR/res.zip" || exit 1
(cd "$DIR" && "${JAVA_HOME:+$JAVA_HOME/bin/}jar" uf base.apk lib) || exit 1
"$TOOLS/zipalign.exe" -f -P 16 4 "$DIR/base.apk" "$DIR/alineado.apk" || exit 1
KEY="$OUT/pruebas.keystore"
[ -f "$KEY" ] || "${JAVA_HOME:+$JAVA_HOME/bin/}keytool" -genkeypair -keystore "$KEY" -storepass android -alias pruebas -keyalg RSA -keysize 2048 -validity 10000 -dname CN=Lumbra >/dev/null 2>&1
APK="$OUT/Lumbra-$VERSION-$ABI.apk"
"${JAVA_HOME:+$JAVA_HOME/bin/}java" -jar "$TOOLS/lib/apksigner.jar" sign --ks "$KEY" --ks-pass pass:android --out "$APK" "$DIR/alineado.apk" && ls -la "$APK"
