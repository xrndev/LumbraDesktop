---
name: probar-idioma-fuentes
description: Comprueba y corrige cómo Lumbra distingue español castellano, español latino y español sin aclarar en los nombres de las fuentes. Úsala cuando una fuente salga con el idioma equivocado.
---
# Idioma de las fuentes

La detección está en `crates/lumbra-core/src/lang.rs`.

1. Copia el nombre exacto de la fuente en una prueba y escribe el resultado correcto. Tiene que fallar.
2. Corrige la regla y ejecuta `cargo test -p lumbra-core lang`.
3. Comprueba que no cambia ningún otro caso.

- `ES` castellano, `LAT` latino, `ES?` español sin aclarar.
- "Spanish", "SPA" o una bandera española sola no bastan para decir castellano si no hay más indicios.
- Los idiomas de los subtítulos no cuentan como audio.
- `clue` reúne las pistas por web, grupo y forma de escribir. Añade una solo con varios nombres reales que la confirmen.
- `deduce_spanish` mira las pistas del archivo abierto. La app recuerda el resultado y lo que marque el usuario.
- `ES?` se sigue mostrando al filtrar por una variante, después de las confirmadas.
