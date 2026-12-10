# Changelog

Todos los cambios notables de este proyecto se documentan en este archivo.
El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/)
y el versionado, [SemVer](https://semver.org/lang/es/).

## [Sin publicar]

## [2.4.0] - 2026-12-10

### Añadido

- **Completado de shell integrado**: `install.sh` instala los scripts de
  bash, zsh y fish donde cada shell los busca y añade (una sola vez, marcada
  con `# synget`) la línea que los carga en `~/.bashrc` o `~/.zshrc`. Se
  quitan limpiamente con `install.sh --uninstall`; `--purge` borra además
  `~/.config/synget`. CI valida los guiones generados con `bash -n`,
  `zsh -n` y `fish -n` en shells reales.
- **Paquete de AUR** (`packaging/aur/`): `PKGBUILD` + `.SRCINFO` que
  compilan desde el tag anunciado (`cargo fetch` en `prepare`, build
  `--locked --offline`, `cargo test` en `check`) y colocan binario, licencia,
  documentación y completados en las rutas de Arch. Validado con `makepkg`
  real.
- **Ayuda superpuesta en la interfaz**: `?` (o `Alt+?` con la caja llena)
  abre un recuadro con todas las teclas, opciones y rutas; se desplaza con
  las flechas y se cierra con `Esc` o `?`.
- **`--ascii`**: interfaz sin glifos Unicode — barras con `#` y `-`,
  recuadros con `+`, pausa con `||` — para terminales simples o sin fuentes
  con Unicode.
- **`Ctrl+P` sin descarga activa pone la cola entera en pausa**: se pueden
  seguir enlazando canciones y quedan encoladas sin descargarse hasta
  reanudar.
- **Proxy**: `--proxy URL`, `SYNGET_PROXY` o `proxy` en `config.toml`
  (esquemas `http`, `https`, `socks4`, `socks5`, `socks5h` validados al
  cargar). Se aplica igual a la búsqueda y a la descarga.
- **`--doctor` ampliado**: comprueba el runtime de JavaScript que yt-dlp
  necesita para descifrar YouTube (`node`/`deno`, avisa si falta) y detecta
  el archivo de configuración propio de yt-dlp, recordando que synget
  antepone sus opciones a las del usuario. JSON con las mismas claves.
- **`Ctrl+O` multiplataforma**: abre la carpeta con el explorador nativo de
  cada sistema (`xdg-open`/`gio` en Linux, `open` en macOS, `cmd start` en
  Windows, que antes no abrían nada).
- `SUPPORT.md` documenta las actualizaciones controladas de `yt-dlp` por
  gestor, el rollback según el método de instalación (binario oficial,
  tag + `install.sh`, caché de `yay`) y el empaquetado por distribución.
- Banco de pruebas PTY nuevo (37 comprobaciones sobre la interfaz real:
  descarga, cancelación, pausa real y de cola, ayuda, modo ASCII e
  historial en disco) con yt-dlp falso y HOME aislado, sin tocar la red.

### Cambiado

- En Windows `Ctrl+P` ahora aplica una **pausa «lógica»**: en vez de solo
  avisar, deja terminar el trabajo en curso y retiene la cola hasta volver
  a pulsarlo (donde no hay `SIGSTOP`, la pausa actúa sobre la cola).
- `Esc` cierra primero la ayuda si está abierta; la caja se limpia con la
  ayuda cerrada.
- `install.sh` instala completados además del binario y no duplica nunca
  sus líneas en los archivos de rc; la prueba de humo cubre ahora
  instalador, completados, desinstalación y purga (7 escenarios).
- El aviso de ayuda del pie documenta `?`; `synget --help` incluye los
  ejemplos nuevos (`--proxy`, `--ascii`).

## [2.3.0] - 2026-12-09

### Añadido

- **Binarios oficiales multiarquitectura**: cada release publica Linux
  x86_64 y ARM64, macOS x86_64 y ARM64, y Windows x86_64 (`.tar.gz` / `.zip`)
  con `SHA256SUMS.txt` y atestaciones de procedencia de GitHub
  (`gh attestation verify <archivo> --owner h73212653-code`).
- **`SUPPORT.md`**: matriz de plataformas y funcionalidades por sistema,
  dependencias mínimas, verificación de binarios y política de
  mantenimiento (versiones soportadas, rollback, seguridad, contribución).
- Workflow `release.yml`: al empujar un tag `v*` compila los cinco targets,
  los empaqueta, los firma y adjunta los archivos al release del tag con las
  notas tomadas del CHANGELOG.

### Cambiado

- **Control de procesos portable** (`process_ctl`): cada descarga se lanza en
  su propio grupo de procesos (unix: `process_group` + `killpg`) o en su
  propio *job object* (Windows: `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`). La
  pausa y la cancelación ya **no leen `/proc`** ni rastrean el árbol a mano:
  las señales caen sobre el grupo completo en Linux, macOS y BSD.
- En Windows la pausa queda explícitamente fuera (`Ctrl+P` avisa y sugiere
  cancelar): no existe señal de parada de procesos. La cancelación sí mata
  el árbol garantizado.

### Corregido

- En macOS y otros sistemas sin `/proc`, cancelar solo señalaba a yt-dlp y
  dejaba a ffmpeg huérfano; ahora el grupo entero muere junto.
- El resumen final ya no cuenta los trabajos fallidos o cancelados como
  descargas completadas: si una descarga falla, el aviso dice
  «Terminado. N descarga(s) sin completar» en vez de anunciar archivos que
  no se bajaron.

## [2.2.0] - 2026-12-09

### Añadido

- **Memoria entre sesiones**: la cola y su estado se guardan en
  `~/.config/synget/estado.toml` (se reanudan los pendientes al reabrir, con
  aviso «Sesión recuperada») y cada resultado queda anotado en
  `~/.config/synget/historial.jsonl` (append-only). Escritura atómica
  (tmp + rename) y solo cuando la cola cambia. Se puede apagar con
  `persist = false`.
- **Pausa y reanudación** (`Ctrl+P`): detiene el proceso de yt-dlp **y su
  árbol entero** con `SIGSTOP` (leyendo `/proc/<pid>/task/*/children`) y lo
  continúa con `SIGCONT`. Una descarga pausada no bloquea la cola: el resto
  de trabajos esperan su hueco serial.
- **Cancelación segura**: `Ctrl+X` (y `Ctrl+Q` al salir) mata el árbol de
  procesos completo con `SIGKILL` — si estaba detenido, primero lo despierta
  con `SIGCONT`. Sin procesos residuales ni archivos a medias bloqueados.
- `synget --doctor --json`: el diagnóstico completo en JSON con claves en
  español, solo datos técnicos (nunca cookies ni enlaces; las rutas de casa
  aparecen comprimidas a `~`). Los códigos de salida no cambian (0 todo ok,
  1 con problemas).
- Opciones nuevas de configuración: `persist` (guardar estado, por defecto
  `true`) y `retries` (reintentos de yt-dlp, 0–10, por defecto 3; se pasan a
  `--retries` y `--fragment-retries`). Variables de entorno
  `SYNGET_PERSIST` y `SYNGET_RETRIES`.
- El pie de la interfaz muestra `Ctrl+P` solo cuando hay una descarga activa
  que pausar o reanudar.

### Corregido

- `set_paused` confirmaba la pausa limpiando la bandera de pausa; el bucle de
  descargas mandaba `SIGCONT` al instante y la pausa no duraba. La bandera
  ahora se apaga solo en `resume_paused` (el segundo `Ctrl+P`).

## [2.1.0] - 2026-12-09

### Añadido

- Edición tipo readline en la caja de entrada: `Ctrl+A`/`Ctrl+E` (inicio/fin),
  `Ctrl+K`/`Ctrl+U` (cortar hasta el final/principio) y `Alt+B`/`Alt+F`
  (saltar de palabra). La caja se desplaza horizontalmente para que el cursor
  siempre sea visible (con «…» indicando texto oculto a la izquierda).
- Pegado inteligente (*bracketed paste*): al pegar una lista de enlaces se
  encolan directamente sin pulsar Enter; el resto de textos se inserta limpio
  (fuera las secuencias ANSI y los caracteres de control; saltos de línea y
  tabs se convierten en espacios simples).
- Completado de shell: `synget --generate-completion bash|zsh|fish|…` vuelca
  el script generado por clap.
- El pie de la interfaz pasa a dos líneas: además de las acciones, muestra
  siempre los atajos de edición.

### Cambiado

- Build de release más pequeño: LTO completo, una sola unidad de códigogen
  (~25 % menos de tamaño: 1.9 MB → 1.4 MB) y `panic = "abort"`.

### Corregido

- La caja de entrada repetía el carácter bajo el cursor al dibujarlo (el
  bloque del cursor se pintaba dos veces en textos con el cursor a la mitad).

## [2.0.0] - 2026-12-09

### Cambiado

- **Reescritura completa en Rust**: un solo binario nativo (ratatui +
  crossterm para la interfaz, clap para la CLI), sin Python, sin entorno
  virtual y sin dependencias en tiempo de ejecución salvo `ffmpeg` y
  `yt-dlp`. Comportamiento e interfaz idénticos a 1.1.0: misma paleta, mismos
  atajos, mismos mensajes, misma política de descarga serial y de
  «no sobrescribir archivos existentes».
- La CLI pasa de argparse a clap (misma interfaz de usuario): `--format/-f`,
  `--quality/-q`, `--output-dir/-o`, `--cookies-from-browser`, `--version/-V`,
  `--doctor` y los mismos códigos de salida (2 configuración, 1 fallos,
  130 interrupción). `--format` inválido se rechaza al parsear, listando los
  valores posibles.
- En la TUI, Ctrl+C también sale (en modo raw el SIGINT no llega como tal).
- El pie de la interfaz muestra **todos** los atajos siempre (antes algunos
  se ocultaban), para que la interfaz sea autodescritiva.
- `install.sh` compila con `cargo build --release` y copia el binario a
  `~/.local/bin`; ya no crea un venv. Avisa si faltan `cargo`, `ffmpeg` o
  `yt-dlp`, con pistas por distribución.
- `synget --doctor` comprueba yt-dlp y ffmpeg (ya no hay check de Python).

### Añadido

- Suite de pruebas portada y ampliada: ~70 pruebas unitarias por módulo
  (configuración, cola, downloader, errores, CLI, utilidades y la TUI con su
  bucle de eventos simulado) más una prueba de integración real contra un
  servidor HTTP local (descarga → conversión → sin duplicados). Ninguna toca
  YouTube.
- Prueba de humo de instalación (`tests/install_smoke.sh`) adaptada al
  binario de Rust.
- CI con GitHub Actions: `cargo fmt --check`, `cargo clippy -D warnings`,
  `cargo test` e instalación desde cero.

### Quitado

- Las dependencias Python (`textual`, `mutagen`, `yt-dlp` como paquete del
  venv), `pyproject.toml`, `requirements*.txt`, el lanzador `bin/synget` y la
  carpeta `synget/`. La documentación de compatibilidad y avisos legales se
  mantiene en el README.

## [1.1.0] - 2026-12-09

### Añadido

- Suite de pruebas (`pytest`) con yt-dlp simulado: configuración, detección
  de enlaces, clasificación de errores, downloader, cola de la TUI, CLI,
  `--doctor` y lanzador. Ninguna prueba toca YouTube.
- CI con GitHub Actions: linting (ruff), pruebas en Python 3.11–3.13 e
  instalación desde cero (`tests/install_smoke.sh`).
- Validación de la configuración al inicio: `format`, `quality` y
  `music_dir` se comprueban y los errores son claros y accionables.
- Soporte de `XDG_CONFIG_HOME` para la ruta de configuración y variables
  `SYNGET_FORMAT`, `SYNGET_QUALITY` y `SYNGET_COOKIES_FROM_BROWSER`.
  Prioridad documentada: predeterminados < archivo < entorno < CLI.
- Clasificación de errores (red, dependencias, cookies, FFmpeg, permisos)
  con pistas concretas en la interfaz y en la CLI.
- Comando `synget --doctor`: revisa Python, dependencias, ffmpeg,
  configuración y permisos de la carpeta de destino.
- Cola más robusta: cancelar (`Ctrl+X`), reintentar (`Ctrl+R`), quitar
  trabajos terminados (`Ctrl+W`) y descarga ignorada de enlaces duplicados.
- CLI con argparse: `--format/-f`, `--quality/-q`, `--output-dir/-o`,
  `--cookies-from-browser`, `--version/-V` y ayuda consistente.
- `install.sh` comprueba la versión de Python y puede ejecutarse varias
  veces sin romper la instalación.
- `CONTRIBUTING.md` con guía de desarrollo, reporte de errores y releases.

### Cambiado

- La descarga directa de la CLI muestra errores clasificados con pistas.
- `install.sh` informa de la actualización del venv existente.

### Documentación

- README con tabla de opciones CLI, sección de la cola (descarga serial
  como decisión intencional, comportamiento con archivos ya existentes),
  compatibilidad probada y aviso legal.
- `config.example.toml` documenta prioridad, XDG y variables de entorno.

## [1.0.0]

- Versión inicial: TUI con textual, búsqueda en YouTube, cola de descargas,
  conversión a mp3 con carátula y etiquetas, lanzador e instalador.
