#!/bin/sh
# Crea target/paquetes/Lumbra-<versión>-amd64.deb. Hace falta Debian o Ubuntu para crearlo, y Debian 12 o Ubuntu 23.04 en adelante para usarlo; libmpv la pone el sistema al instalar.
set -e
cd "$(dirname "$0")/.."
export LUMBRA_REPO="${LUMBRA_REPO:-xrndev/LumbraDesktop}"
# Sin esto, el programa lleva escrita la carpeta personal de quien lo compila.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~" CFLAGS="-ffile-prefix-map=$HOME=~"
cargo build --release --locked -p lumbra-desktop
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); ARCH=$(dpkg --print-architecture)
DIR=target/paquetes/deb; rm -rf "$DIR"
install -Dm755 target/release/lumbra "$DIR/usr/bin/lumbra"
install -Dm644 instalador/lumbra.desktop "$DIR/usr/share/applications/lumbra.desktop"
install -Dm644 apps/desktop/assets/icon.svg "$DIR/usr/share/icons/hicolor/scalable/apps/lumbra.svg"
install -Dm644 LICENSE "$DIR/usr/share/doc/lumbra/copyright"
install -Dm644 TERCEROS.md "$DIR/usr/share/doc/lumbra/TERCEROS.md"
mkdir -p "$DIR/DEBIAN"
cat > "$DIR/DEBIAN/control" <<FIN
Package: lumbra
Version: $VERSION
Architecture: $ARCH
Maintainer: Lumbra <noreply@users.noreply.github.com>
Section: video
Priority: optional
Homepage: https://github.com/$LUMBRA_REPO
Depends: libc6, libmpv2, libegl1, libgl1, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libx11-xcb1, libxcursor1, libxi6, libxrandr2
Recommends: fonts-noto-core, fonts-noto-cjk, xdg-desktop-portal, gnome-keyring | kwalletmanager | keepassxc
Description: Reproductor de películas y series
 Compatible con addons de Stremio y servicios debrid.
FIN
dpkg-deb --build --root-owner-group "$DIR" "target/paquetes/Lumbra-$VERSION-$ARCH.deb"
ls -l target/paquetes/*.deb
