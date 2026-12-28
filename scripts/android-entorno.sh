# Entorno para compilar para Android: `. scripts/android-entorno.sh [x86_64|arm64|arm]`. Deja en CARGO_ANDROID los argumentos de cargo.
SDK="$(cygpath -m "${ANDROID_HOME:-$LOCALAPPDATA/Android/Sdk}")"
NDK="$SDK/ndk/29.0.14206865"; BIN="$NDK/toolchains/llvm/prebuilt/windows-x86_64/bin"
case "${1:-arm64}" in
  x86_64) TARGET=x86_64-linux-android; CLANG=$TARGET; ABI=x86_64; LIKE=x86_64-unknown-linux-gnu ;;
  arm) TARGET=armv7-linux-androideabi; CLANG=armv7a-linux-androideabi; ABI=armeabi-v7a; LIKE=armv7-unknown-linux-gnueabihf ;;
  *) TARGET=aarch64-linux-android; CLANG=$TARGET; ABI=arm64-v8a; LIKE=aarch64-unknown-linux-gnu ;;
esac
U=$(echo $TARGET | tr - _)
export "CC_$U=$BIN/clang.exe" "CXX_$U=$BIN/clang++.exe" "AR_$U=$BIN/llvm-ar.exe" "CFLAGS_$U=--target=${CLANG}26" "CXXFLAGS_$U=--target=${CLANG}26"
export "CARGO_TARGET_$(echo $U | tr a-z A-Z)_LINKER=$BIN/${CLANG}26-clang.cmd" ANDROID_HOME="$SDK" ANDROID_NDK_ROOT="$NDK"
# rquickjs-sys no trae las declaraciones de Android; las de Linux con el mismo procesador son iguales.
FROM=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/rquickjs-sys-0.15.0 | head -1)
[ -d target/android/rquickjs-sys ] || { mkdir -p target/android; cp -r "$FROM" target/android/rquickjs-sys; }
cp -n "target/android/rquickjs-sys/src/bindings/$LIKE.rs" "target/android/rquickjs-sys/src/bindings/$TARGET.rs" 2>/dev/null || true
CARGO_ANDROID="--target $TARGET --config patch.crates-io.rquickjs-sys.path=\"$(cygpath -m "$PWD")/target/android/rquickjs-sys\""
