---
name: nuevo-idioma
description: Añade un idioma a la interfaz de Lumbra o cambia textos traducidos. Úsala al traducir, corregir un texto o cuando la compilación diga "sin traducir".
---
# Idiomas

Todos los textos están en `apps/desktop/translations/textos.txt`: una línea por texto y una columna por idioma.

Para un idioma nuevo:
1. Añade su código a la línea de cabecera y una columna a cada fila. `=` significa igual que el original.
2. Conserva los `{}`.
3. Añádelo a la lista de idiomas de `apps/desktop/src/settings.rs`.
4. `sh scripts/check.sh` falla si falta algo.
5. Mira el menú lateral y los ajustes con `scripts/ui.sh`: el menú solo admite unos 10 caracteres.

`es` es español de España y `es_419` el de Latinoamérica. Son columnas distintas.
