---
name: medir-rendimiento
description: Mide fps, memoria, arranque y vídeo de Lumbra con la app real y saca capturas. Úsala tras cambios de interfaz o reproductor, o si algo va lento.
---
# Medir rendimiento

`sh scripts/ui.sh <carpeta> "<guion>" [vídeo]` compila, abre la app con datos aparte y ejecuta el guion.

Ejemplo de navegación:

    sh scripts/ui.sh /ruta/salida "wait 5000; reset; key Right x15; key Down x4; report navegar; shot inicio"

- `key`, `text` y `wait` manejan la app. Con más de un perfil, lo primero que sale es el selector.
- `reset` y `report nombre` miden los fotogramas entre ambos. A 60 fps el límite es 16,7 ms.
- `shot nombre` captura la interfaz; `frame nombre`, también el vídeo.
- `stats` da el decodificador y los fotogramas perdidos.
- `CAPTURA=1` mide la memoria cuando aparece `marca.png` (orden `shot marca`).

Para fuentes falsas con vídeo real: `node tools/addon-prueba/servidor.mjs <vídeo>` y añade `http://127.0.0.1:7999` en Addons.

Para varios recorridos a la vez, `sh scripts/ui.sh --build` y luego cada uno con `SIN_COMPILAR=1`. Los números de velocidad se toman con una sola instancia.
