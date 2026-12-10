# SYNGET

Descargador de música para el terminal. Pegas un enlace de YouTube (o buscas
por nombre), eliges y el audio acaba en `~/Musica` en MP3 con carátula y
etiquetas, listo para que [SYN](https://github.com/h73212653-code/syn) lo reproduzca.

Desde la versión 2.0.0 está escrito en **Rust**: un solo binario, sin Python
ni entorno virtual.

```
┌ SYNGET · descarga rápida                              ~/Musica ┐
│ Pega un enlace de YouTube o escribe para buscar…              │
│                                                               │
│ ● COQUETA - Fuerza Regida [Slowed + Reverb]                   │
│   ███████████████████░░░░░  78 %   2.1 MB/s   faltan 0:04     │
│   ✓ Baldi's Basics Song - Basics in Behavior.mp3              │
└ Ctrl+Q Salir · Ctrl+O Carpeta · Ctrl+X Cancelar · Ctrl+R…     ┘
```

## Requisitos

Para **usar** SYNGET solo necesitas:

- `ffmpeg` (conversión y carátula)
- `yt-dlp` (si YouTube pide cookies o verificación: `--cookies-from-browser`)
- recomendable: un runtime de JavaScript (`node` o `deno`) — yt-dlp lo usa
  para descifrar las firmas actuales de YouTube; sin él puede perder formatos
  (`synget --doctor` comprueba este punto)

Para **instalarlo** desde el código también necesitas el toolchain de Rust
([rustup](https://rustup.rs); probado con la 1.100).

## Instalación

**Binarios oficiales** (recomendado): descarga el archivo de tu plataforma
del [release más reciente](https://github.com/h73212653-code/synget/releases)
(`synget-<versión>-<target>.tar.gz` o `.zip`) y copia el binario a tu `PATH`:

```bash
tar xzf synget-2.4.0-x86_64-unknown-linux-gnu.tar.gz
install -m 0755 synget-2.4.0-x86_64-unknown-linux-gnu ~/.local/bin/synget
```

Cada release trae `SHA256SUMS.txt` (verificación con `sha256sum -c`) y
atestaciones de procedencia de GitHub
(`gh attestation verify <archivo> --owner h73212653-code`). La matriz de
plataformas, dependencias y política de mantenimiento está en
[SUPPORT.md](SUPPORT.md).

**Desde el código** (necesita Rust, probado con la 1.100):

```bash
cd ~/synget
./install.sh
```

El script comprueba que tengas `cargo`, `ffmpeg` y `yt-dlp`, compila en modo
release, copia el binario a `~/.local/bin/synget` e instala los **scripts de
completado** para bash, zsh y fish en las rutas donde cada shell los busca
(`~/.local/share/bash-completion/completions/`, `~/.zfunc/`,
`~/.config/fish/completions/`); si tu `$SHELL` es bash o zsh añade además,
una sola vez y con marca `# synget`, la línea que los carga en tu
`~/.bashrc`/`~/.zshrc`. Comprueba que `~/.local/bin` está en el `PATH`.
Puedes ejecutarlo varias veces sin romper una instalación previa.

Para quitarlo:

```bash
./install.sh --uninstall   # borra binario, completados y líneas de rc; tus
                           # datos (~/.config/synget) se conservan
./install.sh --purge       # lo mismo y además borra la configuración
```

**AUR (Arch Linux)**: el PKGBUILD vive en [`packaging/aur/`](packaging/aur):
compila desde el tag del release, respeta `Cargo.lock` sin red en el build,
ejecuta `cargo test` y deja los completados en las rutas del sistema. En
cuanto esté publicado en el AUR basta con:

```bash
yay -S synget     # o: paru -S synget
```

Mientras tanto puedes construirlo localmente desde esa carpeta con
`makepkg -sri`.

Si prefieres hacerlo a mano:

```bash
cargo build --release
install -m 0755 target/release/synget ~/.local/bin/synget
```

## Uso

```bash
synget                          # abre la interfaz
synget "lofi hip hop"           # abre buscando eso
synget "https://youtu.be/..."   # descarga directa, sin interfaz
synget URL1 URL2 URL3           # varias descargas seguidas
synget -f opus -q 128 URL       # formato y calidad concretos
synget -o ~/Otra\ carpeta URL   # otra carpeta de destino
synget --proxy socks5://127.0.0.1:9050 URL   # sale por tu proxy (Tor p. ej.)
synget --ascii                  # interfaz sin Unicode (terminales simples)
synget --doctor                 # diagnostica tu entorno
synget --generate-completion bash   # script de completado para tu shell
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
| `--proxy` | envía el tráfico de yt-dlp por un proxy (`http://`, `https://`, `socks4://`, `socks5://`, `socks5h://`) |
| `--ascii` | interfaz sin glifos Unicode: barras con `#` y `-`, recuadros con `+`; para terminales o fuentes simples |
| `--doctor` | comprueba yt-dlp, ffmpeg, su configuración (incluido el runtime JS de yt-dlp) y permisos (`--json` para salida JSON) |
| `--generate-completion` | vuelca el script de completado (`bash`, `zsh`, `fish`, `powershell`, `elvish`) |
| `-V, --version` | versión |

En la interfaz:

| Tecla | Acción |
| :--- | :--- |
| `Enter` | Buscar, o descargar el enlace pegado |
| `Enter` en un resultado | Añadirlo a la cola |
| `Ctrl+X` | Cancelar la descarga activa (o el trabajo en cola) |
| `Ctrl+P` | Pausar / reanudar: con descarga activa, unix congela yt-dlp y todo su árbol; donde no hay señales de parada (Windows) la pausa es «lógica» (termina el trabajo en curso y la cola espera). Sin descarga activa, pone la cola entera en pausa |
| `Ctrl+R` | Reintentar los trabajos fallados o cancelados |
| `Ctrl+W` | Quitar de la cola los trabajos ya terminados |
| `Ctrl+O` | Abrir la carpeta de música (explorador nativo: xdg-open/gio, open, start) |
| `Ctrl+L` | Volver al cuadro de texto |
| `Esc` | Limpiar búsqueda; cierra la lista de resultados y la ayuda |
| `?` | Abrir/cerrar la ayuda superpuesta con todas las teclas (con la caja vacía; `Alt+?` siempre) |
| `Ctrl+Q` | Salir |

Edición tipo readline en la caja de entrada:

| Tecla | Acción |
| :--- | :--- |
| `Ctrl+A` / `Ctrl+E` | Ir al inicio / al final |
| `Alt+B` / `Alt+F` | Saltar a la palabra anterior / siguiente |
| `Ctrl+K` | Cortar hasta el final |
| `Ctrl+U` | Borrar hasta el principio |

Todos los atajos se muestran siempre en el pie de la interfaz (dos líneas).

Al pegar (Ctrl+V y la pegadura del terminal), SYNGET usa *bracketed paste*:
si lo pegado son enlaces, se encolan directamente sin pulsar Enter; si es
otro texto, se inserta limpio (sin caracteres de control ni secuencias ANSI).

## La cola

Puedes pegar varios enlaces a la vez, separados por espacios o saltos de
línea. **Las descargas se hacen siempre de una en una**: es una decisión
intencional, más simple, más fiable y más amable con YouTube y con el disco;
además, con una sola descarga activa el progreso se lee mejor.

- Si pegas un enlace que **ya está en la cola o descargándose**, se ignora
  (nada de duplicados).
- `Ctrl+P` pausa y reanuda la descarga activa: en unix se detiene yt-dlp **y
  todo su árbol de procesos** con `SIGSTOP` (sin conexiones colgadas ni hijos
  huérfanos) y se reanuda con `SIGCONT` desde donde iba. Donde no existen las
  señales de parada (Windows) la pausa es **«lógica»**: el trabajo en curso
  termina y la cola no arranca ninguno nuevo hasta que vuelvas a pulsar
  `Ctrl+P`.
- **Sin descarga activa, `Ctrl+P` pone la cola entera en pausa**: puedes ir
  enlazando canciones y quedan encoladas sin descargarse; al reanudar arranca
  la primera pendiente.
- `Ctrl+X` cancela la descarga activa en cuanto yt-dlp puede cortar la
  conexión (mata el árbol de procesos completo); `Ctrl+R` reintenta los
  trabajos con error o cancelados; `Ctrl+W` limpia la lista de terminado.
- **Si el archivo ya existe, no se vuelve a descargar ni se sobrescribe**:
  el trabajo se marca como completado con el archivo viejo. Evita duplicados
  por títulos repetidos; borra el archivo si quieres forzar una nueva copia.
- **La cola sobrevive a cerrar SYNGET**: los trabajos pendientes se guardan
  en `~/.config/synget/estado.toml` y se reanudan solos al reabrir (con un
  aviso en la interfaz). Cada descarga terminada, fallida o cancelada queda
  anotada en `~/.config/synget/historial.jsonl`. Se puede desactivar con
  `persist = false`.

## Configuración

Copia `config.example.toml` a `$XDG_CONFIG_HOME/synget/config.toml` (por
defecto `~/.config/synget/config.toml` si no defines `XDG_CONFIG_HOME`):

```toml
music_dir = "~/Musica"
format = "mp3"      # mp3, m4a u opus
quality = "192"     # kbps para mp3; "0" = VBR de máxima calidad
cookies_from_browser = ""   # "firefox", "chrome"… si YouTube pide verificación
proxy = ""          # p. ej. "socks5h://127.0.0.1:9050"; vacío = conexión directa
persist = true      # guardar la cola y el historial entre sesiones
retries = 3         # reintentos de yt-dlp (0–10) al cortar la conexión
```

SYNGET valida la configuración al arrancar: un `format` no admitido, una
`quality` fuera de rango o una `music_dir` imposible producen un error claro
y el programa no continúa con valores inesperados.

Orden de prioridad, de menor a mayor:

1. Valores predeterminados.
2. El archivo `config.toml`.
3. Variables de entorno: `SYNGET_MUSIC_DIR`, `SYNGET_FORMAT`,
   `SYNGET_QUALITY`, `SYNGET_COOKIES_FROM_BROWSER`, `SYNGET_PROXY`,
   `SYNGET_PERSIST`, `SYNGET_RETRIES`.
4. Opciones de la CLI (`--format`, `--quality`, `--output-dir`, …).

Ejecuta `synget --doctor` para ver la configuración resuelta y comprobar
yt-dlp, ffmpeg, la configuración y los permisos de la carpeta de destino
(`--doctor --json` lo mismo, en JSON, solo con datos técnicos).

## Detalles

- **Una URL = una canción.** Los enlaces de playlist descargan solo el primer
  vídeo. Para varias canciones, pega varias URLs.
- El archivo se guarda con el título del vídeo y lleva carátula y metadatos
  incrustados (título, artista/canal).
- Los errores se clasifican (red, dependencias, verificación de YouTube,
  conversión, permisos) y se muestra una pista concreta para resolverlos.
- Si YouTube pide verificación («Sign in to confirm you're not a bot»), pon
  `cookies_from_browser = "firefox"` (o tu navegador) en la configuración.
  Actualizar `yt-dlp` también suele resolverlo (p. ej. `pipx upgrade yt-dlp`;
  en [SUPPORT.md](SUPPORT.md) hay órdenes para cada gestor de paquetes).
- YouTube cifra sus firmas con JavaScript: yt-dlp lo descifra con `node` o
  `deno`. Si no tienes ninguno, `--doctor` te avisa; instala uno (en Arch,
  `sudo pacman -S nodejs`).
- ¿Saliendo por proxy? `--proxy` (o `SYNGET_PROXY`, o `proxy` en el config)
  vale para la búsqueda y la descarga. Con `socks5h://` hasta las consultas
  DNS salen del proxy.

## Compatibilidad y límites

- Probado en **Arch Linux** (rolling), **Ubuntu 22.04+** y **Fedora** con
  ffmpeg 6+. El binario es estático en cuanto a dependencias de Python (ya
  no hay ninguna); en otras distribuciones debería funcionar si cumples los
  requisitos; los bugs específicos de distro se aceptan con gusto (adjunta la
  salida de `synget --doctor`).
- Versiones mínimas: ffmpeg 4.x (recomendado 6+), yt-dlp siempre
  actualizado: YouTube cambia con frecuencia y una versión vieja de yt-dlp
  puede dejar de funcionar aunque SYNGET esté perfecto.
- La descarga y la búsqueda dependen de **yt-dlp** y de que YouTube no bloquee
  tu IP o pida verificación; SYNGET no puede prometer nada al respecto.
- **Legal:** descarga únicamente contenido que tengas derecho a usar (propio,
  con licencia libre o con permiso del autor). El uso que hagas de SYNGET es
  tu responsabilidad.

## Desarrollo

```bash
cargo test          # pruebas unitarias + integración (no tocan YouTube)
cargo fmt           # formato
cargo clippy        # lints
```

Ver [CONTRIBUTING.md](CONTRIBUTING.md) para contribuir y
[CHANGELOG.md](CHANGELOG.md) para el historial de versiones.
