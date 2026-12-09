# Changelog

Todos los cambios notables de este proyecto se documentan en este archivo.
El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/)
y el versionado, [SemVer](https://semver.org/lang/es/).

## [Sin publicar]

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
