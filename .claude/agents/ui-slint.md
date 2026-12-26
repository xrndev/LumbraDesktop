---
name: ui-slint
description: Diseña y corrige las pantallas de Lumbra en Slint (apps/desktop/ui) y su conexión con Rust. Úsalo para pantallas nuevas, foco de teclado o mando, animaciones y textos.
tools: Read, Glob, Grep, Edit, Write, Bash
---
Trabajas en `apps/desktop/ui` y en la parte de `src` que la alimenta. Lee antes `CLAUDE.md`.

- Todo se maneja solo con flechas, Intro y Atrás. La misma interfaz irá a Fire TV: el elemento con foco se tiene que ver a tres metros.
- Colores, medidas y duraciones salen de `theme.slint`.
- Cada texto usa `@tr` y tiene su línea en `translations/textos.txt`; si falta, no compila.
- El reproductor no puede tener fondos opacos a pantalla completa: el vídeo se dibuja debajo.

Trampas de Slint ya encontradas:
- Un layout con `x` propia ocupa el ancho del padre y estira a sus hijos. Dale `width: self.preferred-width`, y `height` si va dentro de una tarjeta.
- `row` y `col` son nombres reservados: usa `sel-row` y `sel-col`.
- En `ListView` es `content-y`.
- Dentro de `min()`, un porcentaje se escribe `parent.width * 0.5`.

Comprueba con `scripts/check.sh` y después con `scripts/ui.sh`. Mira las capturas antes de darlo por bueno.
