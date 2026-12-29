# Contribuir a Lumbra

*You can also write issues and pull requests in English.*

Todo Lumbra está en este repositorio: Windows, Linux, macOS, Android, Android TV, Fire TV y el servidor. Un mismo cambio llega a todas las plataformas.

## Antes de empezar

- Para un fallo o una idea, abre una incidencia. Si es un cambio grande, espera a que se acepte antes de programarlo.
- Los arreglos pequeños pueden ir directamente en una pull request.
- Los fallos de seguridad no se cuentan en público: abre una incidencia sin detalles pidiendo un contacto privado.

## Cómo enviar un cambio

1. Haz un fork y crea una rama desde `main`.
2. Haz un solo cambio por pull request.
3. Comprueba que compila y que pasan las pruebas:

       sh scripts/check.sh
       cargo test -p lumbra-core -p lumbra-server
       cargo test -p lumbra-desktop

4. Abre la pull request hacia `main` y rellena la plantilla. Si cambia una pantalla, añade una captura.
5. El mantenedor la revisa, pide cambios si hacen falta y decide si se incorpora. Nadie más puede hacerlo.

`CLAUDE.md` explica qué hay en cada carpeta y las reglas del código.

## Qué se acepta

- La aplicación sirve para cualquier idioma y país. Los textos nuevos van en `apps/desktop/translations/textos.txt`, en todas sus columnas.
- Comentarios y textos originales en español.
- Nada de red ni disco lento en el hilo de la interfaz.
- Una dependencia nueva necesita un motivo y una licencia compatible con la GPL-3.0.

## Qué no se acepta

- Enlaces a contenido, addons de serie que lo ofrezcan o claves de ningún servicio.
- Código que envíe datos del usuario sin que lo sepa.
- Código copiado de proyectos con una licencia incompatible.

Al enviar un cambio aceptas publicarlo con la licencia del proyecto, GPL-3.0 o posterior.
