# Software de terceros

- **libmpv / FFmpeg** (GPL-2.0 o posterior): compilación de https://github.com/zhongfly/mpv-winbuild; código en https://github.com/mpv-player/mpv y https://github.com/FFmpeg/FFmpeg
- En macOS, **mpv** y las bibliotecas que necesita van dentro de la aplicación, tal como las compila Homebrew: https://github.com/Homebrew/homebrew-core. En Linux las pone el sistema.
- **Slint** (GPL-3.0): https://github.com/slint-ui/slint
- **cheerio** y **crypto-js** (MIT): licencias en `crates/lumbra-core/src/plugin_libs/`
- **whisper.cpp** y modelo **Whisper** (MIT): descarga opcional desde https://github.com/ggml-org/whisper.cpp y https://huggingface.co/ggerganov/whisper.cpp
- **QuickJS** (MIT), **SQLite** (dominio público) y el resto de crates de `Cargo.lock`, con sus propias licencias
- **circle-flags** (MIT): banderas de los idiomas, con su licencia en `apps/desktop/banderas/`
