# SYNGET

Descargador de música para el terminal. Pegas un enlace de YouTube (o buscas
por nombre), eliges y el audio acaba en `~/Musica` en MP3 con carátula y
etiquetas, listo para que [SYN](https://github.com/h73212653-code/syn) lo reproduzca.

```
┌ SYNGET · descarga rápida                              ~/Musica ┐
│ Pega un enlace de YouTube o escribe para buscar…              │
│                                                               │
│ ● COQUETA - Fuerza Regida [Slowed + Reverb]                   │
│   ███████████████████░░░░░  78 %   2.1 MB/s   faltan 0:04     │
│   ✓ Baldi's Basics Song - Basics in Behavior.mp3              │
└ ^q Salir            ^o Carpeta                                   ┘
```

## Requisitos

- Python 3.11 o superior
- `ffmpeg` (conversión y carátula)
- `textual`, `yt-dlp` y `mutagen` (se instalan en el entorno virtual)

## Instalación

```bash
cd ~/synget
./install.sh
```

El script crea `.venv`, instala las dependencias y enlaza el lanzador en
`~/.local/bin/synget`. Comprueba que `~/.local/bin` está en el `PATH`.
Puedes ejecutarlo varias veces sin romper una instalación previa.

Si prefieres hacerlo a mano:

```bash
python3 -m venv .venv
.venv/bin/pip install -r requirements.txt
ln -s ~/synget/bin/synget ~/.local/bin/synget
```

## Uso

```bash
synget                          # abre la interfaz
synget "lofi hip hop"           # abre buscando eso
synget "https://youtu.be/..."   # descarga directa, sin interfaz
synget URL1 URL2 URL3           # varias descargas seguidas
synget -f opus -q 128 URL       # formato y calidad concretos
synget -o ~/Otra\ carpeta URL   # otra carpeta de destino
synget --doctor                 # diagnostica tu entorno
synget --version                # versión instalada
synget --help                   # ayuda completa
```

Opciones de la CLI:

| Opción | Descripción |
| :--- | :--- |
| `-f, --format` | `mp3`, `m4a` u `opus` |
| `-q, --quality` | kbps (32–320 para mp3); `0` = máxima calidad |
| `-o, --output-dir` | carpeta de destino (ignora `music_dir`) |
| `--cookies-from-browser` | `firefox`, `chrome`… si YouTube pide verificación |
| `--doctor` | comprueba Python, ffmpeg, configuración y permisos |
| `-V, --version` | versión |

En la interfaz:

| Tecla | Acción |
| :--- | :--- |
| `Enter` | Buscar, o descargar el enlace pegado |
| `Enter` en un resultado | Añadirlo a la cola |
| `Ctrl+X` | Cancelar la descarga activa (o el trabajo en cola) |
| `Ctrl+R` | Reintentar los trabajos fallados o cancelados |
| `Ctrl+W` | Quitar de la cola los trabajos ya terminados |
| `Ctrl+O` | Abrir la carpeta de música |
| `Ctrl+L` | Volver al cuadro de texto |
| `Esc` | Limpiar búsqueda |
| `Ctrl+Q` | Salir |

## La cola

Puedes pegar varios enlaces a la vez, separados por espacios o saltos de
línea. **Las descargas se hacen siempre de una en una**: es una decisión
intencional, más simple, más fiable y más amable con YouTube y con el disco;
además, con una sola descarga activa el progreso se lee mejor.

- Si pegas un enlace que **ya está en la cola o descargándose**, se ignora
  (nada de duplicados).
- `Ctrl+X` cancela la descarga activa en cuanto yt-dlp puede cortar la
  conexión; `Ctrl+R` reintenta los trabajos con error o cancelados;
  `Ctrl+W` limpia la lista de terminado.
- **Si el archivo ya existe, no se vuelve a descargar ni se sobrescribe**:
  el trabajo se marca como completado con el archivo viejo. Evita duplicados
  por títulos repetidos; borra el archivo si quieres forzar una nueva copia.

## Configuración

Copia `config.example.toml` a `$XDG_CONFIG_HOME/synget/config.toml` (por
defecto `~/.config/synget/config.toml` si no defines `XDG_CONFIG_HOME`):

```toml
music_dir = "~/Musica"
format = "mp3"      # mp3, m4a u opus
quality = "192"     # kbps para mp3; "0" = VBR de máxima calidad
cookies_from_browser = ""   # "firefox", "chrome"… si YouTube pide verificación
```

SYNGET valida la configuración al arrancar: un `format` no admitido, una
`quality` fuera de rango o una `music_dir` imposible producen un error claro
y el programa no continúa con valores inesperados.

Orden de prioridad, de menor a mayor:

1. Valores predeterminados.
2. El archivo `config.toml`.
3. Variables de entorno: `SYNGET_MUSIC_DIR`, `SYNGET_FORMAT`,
   `SYNGET_QUALITY`, `SYNGET_COOKIES_FROM_BROWSER`.
4. Opciones de la CLI (`--format`, `--quality`, `--output-dir`, …).

Ejecuta `synget --doctor` para ver la configuración resuelta y comprobar
Python, ffmpeg, dependencias y permisos de la carpeta de destino.

## Detalles

- **Una URL = una canción.** Los enlaces de playlist descargan solo el primer
  vídeo. Para varias canciones, pega varias URLs.
- El archivo se guarda con el título del vídeo y lleva carátula y metadatos
  incrustados (título, artista/canal).
- Los errores se clasifican (red, ffmpeg ausente, verificación de YouTube,
  conversión, permisos) y se muestra una pista concreta para resolverlos.
- Si YouTube pide verificación («Sign in to confirm you're not a bot»), pon
  `cookies_from_browser = "firefox"` (o tu navegador) en la configuración.
  Actualizar `yt-dlp` también suele resolverlo:
  `.venv/bin/pip install -U yt-dlp`.

## Compatibilidad y límites

- Probado en **Arch Linux** (rolling), **Ubuntu 22.04+** y **Fedora** con
  Python 3.11–3.13 y ffmpeg 6+. En otras distribuciones debería funcionar si
  cumples los requisitos; los bugs específicos de distro se aceptan con
  gusto (adjunta la salida de `synget --doctor`).
- Versiones mínimas: Python 3.11, ffmpeg 4.x (recomendado 6+), yt-dlp
  siempre actualizado: YouTube cambia con frecuencia y una versión vieja de
  yt-dlp puede dejar de funcionar aunque SYNGET esté perfecto.
- La descarga y la búsqueda dependen de **yt-dlp** y de que YouTube no bloquee
  tu IP o pida verificación; SYNGET no puede prometer nada al respecto.
- **Legal:** descarga únicamente contenido que tengas derecho a usar (propio,
  con licencia libre o con permiso del autor). El uso que hagas de SYNGET es
  tu responsabilidad.

## Desarrollo

```bash
./install.sh
.venv/bin/pip install -r requirements-dev.txt
.venv/bin/pytest          # pruebas (no tocan YouTube)
.venv/bin/ruff check synget tests
```

Ver [CONTRIBUTING.md](CONTRIBUTING.md) para contribuir y
[CHANGELOG.md](CHANGELOG.md) para el historial de versiones.
