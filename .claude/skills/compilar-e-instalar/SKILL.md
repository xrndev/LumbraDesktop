---
name: compilar-e-instalar
description: Compila Lumbra y crea su instalador de Windows. Úsala para preparar una versión, abrir la app compilada o resolver errores de compilación.
---
# Compilar e instalar

1. La primera vez: `powershell -File scripts/fetch-libmpv.ps1` descarga libmpv con hash fijado.
2. Errores rápidos: `sh scripts/check.sh`.
3. Pruebas: `cargo test -p lumbra-core` y `cargo test -p lumbra-desktop`.
4. Instalador: `powershell -File scripts/instalador.ps1`. Sale en `target/instalador`.

- El ejecutable necesita `libmpv-2.dll` a su lado.
- El perfil `rapido` sirve para probar; `release`, para publicar y medir.
- Para no tocar los datos del usuario, abre la app con `LUMBRA_DATA` apuntando a otra carpeta.
- La característica `guion` no va nunca en una versión publicada.
- Actualizaciones: el instalador se compila con `LUMBRA_REPO=xrndev/LumbraDesktop`. Publica en GitHub una versión con etiqueta `vX.Y.Z` y el instalador `-x64.exe`. El repositorio tiene que ser público para que la app las vea.
- Donaciones: con `LUMBRA_DONATE=https://…` aparece el botón en Ajustes; sin ella no existe.
