# Lumbra

Reproductor de películas y series en Rust con interfaz Slint y vídeo con libmpv. Compatible con addons de Stremio, plugins de Nuvio y servicios debrid. GPL-3.0. Los textos y comentarios van en español.

Etapa actual: Windows y Android en uso; Linux y macOS compilan y se empaquetan en GitHub, sin probar en aparatos reales.

## Partes
- `crates/lumbra-core`: lógica sin interfaz.
- `crates/lumbra-mpv`: envoltorio de libmpv.
- `apps/desktop`: aplicación completa, también para Android. `ui/` son las pantallas (`touch.slint` y `touchplayer.slint` para móviles; el resto, escritorio y teles) y `src/` el estado.
- `apps/desktop/src/discover.rs`: orden del inicio, recomendaciones, calendario, búsqueda por persona, «¿Qué vemos?», resumen del año y descargas automáticas. Una fila nueva del inicio se añade en `App::all_feeds`.
- `apps/desktop/src/remote.rs` y `lumbra-core/src/link.rs`: mando desde el móvil y paso entre aparatos de casa. Los móviles nunca escuchan.
- `captions.rs` (segundo subtítulo, ajuste al audio y traducción), `rate.rs` (fotogramas de la pantalla), `limit.rs` (tiempo infantil), `sagas.rs`, `market.rs` (tienda de addons) e `import.rs`, cada uno con su lógica en `lumbra-core` si no toca pantallas.
- `apps/desktop/src/room.rs`, `lumbra-core/src/together.rs` y `apps/server/src/rooms.rs`: ver a la vez con otra persona. Solo aparece si hay servidor (`LUMBRA_CUENTAS`).
- `apps/desktop/src/going.rs`: lo que enseñan el widget de Android y la portada de Android TV (`Siguiente.java`).
- `apps/desktop/banderas`: una bandera por idioma, con el nombre de `Lang::label`.
- `apps/server`: cuentas y sincronización (axum y SQLite); se despliega con su `Dockerfile` y `compose.yml`.
- `apps/android`: arranque en Android y, en `java/`, lo poco que exige Java (ventana flotante, brillo, volumen, controles externos, lector de QR, dictado y los servicios de descargas y de avisos, cada uno en su proceso). Se llama desde `device.rs`.
- `web/`: página de presentación, un solo HTML. Precios y enlaces están en `CONFIG`; los títulos y carteles son inventados.
- `scripts/slint-gestos.patch`: arreglo de Slint que solo aplica `android.sh`, para que deslizar una fila no mueva la página. Rehacerlo al cambiar de versión de Slint. Ese guion también pasa las teclas de vídeo de los mandos como F13 a F19.
- `scripts/android-femtovg.rs` y `.patch`: dibujan con FemtoVG en 32 bits, donde Skia no existe. `LUMBRA_DIBUJO=femtovg` lo prueba en el emulador.
- `tools/addon-prueba`: addon local con fuentes inventadas y tele DLNA simulada (`tele.mjs`). `FALLA=2` y `CORTA=2` estropean esas fuentes, y `SRT=fichero` pone los subtítulos en inglés.

## Comandos
- `sh scripts/check.sh`: errores de compilación.
- `cargo test -p lumbra-core`, `-p lumbra-desktop` y `-p lumbra-server`
- `sh scripts/ui.sh <carpeta> "<guion>"`: maneja la app real y saca capturas. Con `LUMBRA_MOVIL=1` abre las pantallas de móvil.
- `powershell -File scripts/instalador.ps1`: instalador de Windows. `scripts/paquete-linux.sh` y `paquete-mac.sh`: los otros, que crea `.github/workflows/paquetes.yml` al subir una rama `paquetes/…`.
- `sh scripts/android.sh arm64|arm|x86_64 rapido|release`: APK. `scripts/adb.sh`: adb contra el emulador. No lanzar otro cargo a la vez: cambia `Cargo.lock` mientras compila.

## Reglas
- Nada de red ni disco lento en el hilo de la interfaz.
- La aplicación es para cualquier idioma y país: nada se da por hecho en español. Castellano y latino no se mezclan ni se adivinan; un español sin aclarar solo lleva la bandera de España, una vez.
- No leer ni cambiar `st` dentro de un `if let` que lo tenga prestado: cierra la app.
- Biblioteca, historial y ajustes son de cada perfil; addons y claves debrid se comparten.
- Un addon o plugin nunca abre ficheros locales: solo `begin` desde descargas o la línea de órdenes.
- Los fallos se escriben con `note!`, no con `eprintln!`: así llegan al informe de errores, que pasa por `report::redact`.
- Las claves van al almacén del sistema, nunca al repositorio ni a los plugins.
- El servidor nunca ve la contraseña, los addons ni las claves: se cifran en el aparato.
- La cola de descargas vive en la base de datos (`download::work`); la interfaz solo la escribe y la lee.
- La firma de Android está en `~/.lumbra-firma`, nunca en el repositorio.
- Los cambios de base de datos se añaden al final de `MIGRATIONS`.
- Las pruebas usan `LUMBRA_DATA` y la característica `guion`, que guarda las claves aparte (`LUMBRA_APARATO` separa varios aparatos de prueba): nunca los datos ni las claves reales del usuario.
