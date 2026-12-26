---
name: nuevo-proveedor-debrid
description: Añade un servicio debrid nuevo a Lumbra. Úsala cuando se pida compatibilidad con otro servicio, como Debrid-Link, EasyDebrid u Offcloud.
---
# Nuevo servicio debrid

1. Lee la documentación oficial de su API. Apunta cómo se autentica, si permite consultar la caché, cómo se añade un torrent y cómo se obtiene el enlace.
2. En `crates/lumbra-core/src/debrid.rs`, añade la variante a `Service` y complétala en `ALL`, `name`, `base` y `can_check_cache`. El compilador señala el resto.
3. Si no estaba en caché, borra de la cuenta el torrent añadido.
4. En una serie, elige el archivo por temporada y episodio, no el más grande.
5. Añade pruebas con el servidor simulado: flujo normal, sin caché y clave incorrecta.
6. Comprueba que aparece en Ajustes y que la clave se guarda con `keyring`.

Dile al usuario si no se ha probado con una cuenta real.
