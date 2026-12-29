# Lumbra

Reproductor de películas y series rápido, oscuro y nativo. Está escrito en Rust.

- Catálogos, fichas, búsqueda, biblioteca, listas propias e historial, separados por perfil
- Inicio a tu gusto: ordena las filas, quita las que sobren y encuentra recomendaciones según lo que ves
- Calendario con los próximos episodios de tus series
- Busca por título, actor, director o género; en Android, también con la voz
- «¿Qué vemos?»: dos personas votan los mismos títulos y Lumbra enseña en cuáles coinciden
- Resumen del año de cada perfil: horas, géneros y lo que más has visto
- Lo más visto y lo recién añadido en las plataformas que elijas, y un explorador con filtros, con datos de JustWatch para tu país
- Reproduce sola la mejor fuente lista en tu idioma, salta introducciones y resúmenes y pasa al siguiente episodio, que ya tiene preparado
- Si una fuente falla o se corta, sigue con otra del mismo idioma en el mismo segundo
- Avisa de los episodios nuevos de tus series, con títulos y sinopsis en tu idioma
- Descargas para ver sin conexión. Puede tener siempre listos los siguientes episodios de una serie y borrar los vistos
- Envía el vídeo a la tele por DLNA o Chromecast
- Ventana flotante, velocidad de reproducción, tráileres y títulos parecidos
- Recuerda el audio y los subtítulos de cada serie
- Guía de inicio, y copia de un dispositivo a otro con un código QR por tu red
- Informe de errores sin claves ni direcciones
- Perfiles con PIN y modo infantil, copia de seguridad y sincronización con Trakt
- Addons de Stremio y repositorios de plugins de Nuvio
- Real-Debrid, TorBox, Premiumize y AllDebrid
- Reconoce más de 50 idiomas en audio y subtítulos. Separa variantes como el portugués de Brasil y el de Portugal o el español castellano y el latino, que también distingue por la voz sin enviar el audio a ningún sitio (descarga opcional)
- Filtros por idioma, resolución, tamaño y caché
- Vídeo con libmpv y decodificación por hardware
- Letra más grande, más contraste y lector de pantalla en Windows
- En español de España, español de Latinoamérica, inglés, portugués, francés, italiano y alemán

Lumbra no incluye ni aloja contenido. Trae de serie Cinemeta, OpenSubtitles y Public Domain Movies.

## Compilar en Windows

Hacen falta Rust y las herramientas de C++ de Visual Studio.

    powershell -File scripts/instalador.ps1

El instalador queda en `target/instalador`.

## Datos que salen del equipo

Las consultas a los addons, servicios y catálogos que uses. Para saltar introducciones, el identificador del episodio se envía a TheIntroDB e IntroDB si el archivo no trae capítulos; se desactiva en Ajustes.

Las recomendaciones y el resumen del año se calculan en tu aparato. Para hacerlos, Lumbra pide a JustWatch las fichas de títulos que has visto, sin decir quién eres. Al buscar, lo que escribes se consulta también en Wikidata para encontrar actores y directores.

Al enviar un vídeo a la tele, Lumbra lo sirve en tu red local en una dirección aleatoria y solo mientras se ve. Windows puede pedir permiso la primera vez.

La cuenta es opcional. Si la usas, el servidor guarda tu correo, perfiles, biblioteca, historial y ajustes. Los addons y las claves se cifran en tu aparato y el servidor no puede leerlos. La contraseña no se envía.

Con los avisos de episodios nuevos activados, Lumbra consulta Cinemeta cada seis horas aunque esté cerrada.

En Android, la cámara solo se usa para leer el código QR de otro dispositivo. Las imágenes no se guardan ni se envían. La búsqueda por voz la hace el reconocedor de tu aparato y Lumbra solo recibe el texto.

## Licencia

GPL-3.0 o posterior. Consulta [TERCEROS.md](TERCEROS.md).
