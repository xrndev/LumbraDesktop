# Lumbra

Reproductor de películas y series rápido, oscuro y nativo. Está escrito en Rust.

- Catálogos, fichas, búsqueda, biblioteca, listas propias e historial, separados por perfil
- Inicio a tu gusto: ordena las filas, quita las que sobren y encuentra recomendaciones según lo que ves
- Calendario con los próximos episodios de tus series
- Nota de IMDb en las carátulas, y reparto con fotos en cada ficha: pulsa a alguien para ver en qué más sale
- «Me gusta» y «No me gusta» para afinar las recomendaciones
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
- Recuerda de cada serie el audio, los subtítulos, su aspecto y retraso, y la clase de fuente que te funcionó
- Banderas con los idiomas de audio y subtítulos de cada fuente
- Modo noche: sube las voces y baja las explosiones
- Widget «Seguir viendo» en Android
- Teles con Android TV y Fire TV, también las de 32 bits, con el mando
- Ver a la vez con otra persona, cada una en su casa (necesita un servidor de cuentas propio)
- Guía de inicio, y copia de un dispositivo a otro con un código QR por tu red
- Informe de errores sin claves ni direcciones
- Perfiles con PIN y modo infantil, copia de seguridad y sincronización con Trakt
- Addons de Stremio y repositorios de plugins de Nuvio, con un buscador para instalarlos sin copiar direcciones
- Mando a distancia desde el móvil, también para escribir, y paso de lo que ves de un aparato a otro en el mismo segundo, todo por tu red
- «Seguir viendo» en la portada de Android TV y Google TV
- Subtítulos que se ajustan solos al audio, dos idiomas a la vez y traducción con tu clave de DeepL
- Pantalla a los fotogramas del vídeo, para que las películas no vayan a tirones
- Sagas de cine en orden
- Trae lo guardado y lo visto de Stremio, IMDb y Letterboxd
- Límite de tiempo diario en los perfiles infantiles
- Real-Debrid, TorBox, Premiumize y AllDebrid
- Reconoce más de 50 idiomas en audio y subtítulos. Separa variantes como el portugués de Brasil y el de Portugal o el español castellano y el latino, que también distingue por la voz sin enviar el audio a ningún sitio (descarga opcional)
- Filtros por idioma, resolución, tamaño y caché
- Vídeo con libmpv y decodificación por hardware
- Letra más grande, más contraste y lector de pantalla en Windows
- En español de España y de Latinoamérica, inglés, portugués, francés, italiano, alemán, polaco, neerlandés, turco, ruso, árabe, hindi y japonés

Lumbra no incluye ni aloja contenido. Trae de serie Cinemeta, OpenSubtitles y Public Domain Movies.

## Compilar en Windows

Hacen falta Rust y las herramientas de C++ de Visual Studio.

    powershell -File scripts/instalador.ps1

El instalador queda en `target/instalador`.

## Compilar en Linux y macOS

En Debian o Ubuntu, con Rust, `libfontconfig1-dev` y `libxkbcommon-dev`:

    sh scripts/paquete-linux.sh

En un Mac, tras `brew install mpv dylibbundler`:

    sh scripts/paquete-mac.sh

Los paquetes quedan en `target/paquetes`, y también se crean en Actions › Paquetes. Estas versiones son nuevas y solo se han probado en máquinas virtuales. La de Mac no lleva firma de Apple: la primera vez se abre desde Ajustes › Privacidad y seguridad. En las dos faltan el motor de voz, los avisos con Lumbra cerrada y el ajuste de la pantalla a los fotogramas.

## Datos que salen del equipo

Las consultas a los addons, servicios y catálogos que uses. Para saltar introducciones, el identificador del episodio se envía a TheIntroDB e IntroDB si el archivo no trae capítulos; se desactiva en Ajustes.

Las recomendaciones y el resumen del año se calculan en tu aparato. Para hacerlos, Lumbra pide a JustWatch las fichas de títulos que has visto, sin decir quién eres. Las fotos del reparto vienen de TVmaze o Wikidata. Al buscar, lo que escribes se consulta también en Wikidata para encontrar actores y directores.

Las sagas salen de Wikidata y la lista de addons, de Stremio. Si traduces subtítulos, su texto se envía a DeepL con tu clave. Para ajustarlos al audio no se envía nada.

El mando y el paso entre aparatos van cifrados por tu red local, y solo entre los que hayas emparejado. Al traer tus datos de Stremio, el correo y la contraseña se usan para esa consulta y no se guardan.

Al enviar un vídeo a la tele, Lumbra lo sirve en tu red local en una dirección aleatoria y solo mientras se ve. Windows puede pedir permiso la primera vez.

La cuenta es opcional. Si la usas, el servidor guarda tu correo, perfiles, biblioteca, historial y ajustes. Los addons y las claves se cifran en tu aparato y el servidor no puede leerlos. La contraseña no se envía. Al ver algo a la vez con otra persona, el servidor solo pasa entre los aparatos un estado cifrado, y lo olvida al acabar.

Con los avisos de episodios nuevos activados, Lumbra consulta Cinemeta cada seis horas aunque esté cerrada.

En Android, la cámara solo se usa para leer el código QR de otro dispositivo. Las imágenes no se guardan ni se envían. La búsqueda por voz la hace el reconocedor de tu aparato y Lumbra solo recibe el texto.

## Licencia

GPL-3.0 o posterior. Consulta [TERCEROS.md](TERCEROS.md).
