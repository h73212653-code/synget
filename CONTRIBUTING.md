# Contribuir a SYNGET

¡Gracias por querer mejorar SYNGET! Este documento explica cómo preparar el
entorno, ejecutar las pruebas y el proceso para proponer cambios.

## Preparar el entorno

```bash
git clone https://github.com/h73212653-code/synget.git
cd synget
./install.sh                                    # crea .venv y el lanzador
.venv/bin/pip install -r requirements-dev.txt   # pytest + ruff
```

Comprueba que todo funciona:

```bash
.venv/bin/python -m pytest      # suite completa
.venv/bin/ruff check synget tests
.venv/bin/ruff format --check synget tests
synget --doctor                 # diagnóstico de tu entorno
```

Las pruebas **no dependen de YouTube ni de la red**: `yt-dlp` se simula con
dobles de prueba, así que puedes ejecutarlas sin conexión.

## Estructura del código

| Módulo | Responsabilidad |
| :--- | :--- |
| `synget/cli.py` | argparse, opciones CLI y modo descarga directa |
| `synget/app.py` | la TUI (textual) y la cola de trabajos |
| `synget/downloader.py` | búsqueda y descarga con yt-dlp |
| `synget/config.py` | carga (XDG), prioridad y validación |
| `synget/errors.py` | clasificación de errores y pistas |
| `synget/doctor.py` | `synget --doctor` |
| `synget/util.py` | funciones puras (detección de enlaces, duraciones) |

## Convenciones

- Python 3.11+; sigue el estilo que aplica `ruff` (línea de 95 columnas).
- Comentarios, mensajes de la interfaz, errores y commits **en español**.
- Añade pruebas por cada cambio de comportamiento: la suite vive en `tests/`.
- Mantén `CHANGELOG.md` actualizado en tus PR (sección «Sin publicar»).

## Reportar errores

Abre un issue con:

1. La salida de `synget --doctor`.
2. La salida de `synget --version`.
3. El comando exacto que ejecutaste y el mensaje completo del error.
4. Tu distribución y versión de Python (`python3 --version`).

Para problemas de descarga (vídeo que no encuentra, verificación constante),
adjunta también `.venv/bin/pip show yt-dlp`: YouTube cambia a menudo y suele
bastar con actualizar yt-dlp.

## Proponer cambios

1. Biforca el repo y crea una rama a partir de `main`.
2. Haz cambios pequeños y focados; un PR = una idea.
3. Ejecuta `pytest`, `ruff check` y `ruff format --check` antes de abrir el PR.
4. Describe qué hace el cambio y cómo lo probaste.

## Proceso de releases

El mantenedor publica versiones con `gh release`:

1. Actualiza `__version__` en `synget/__init__.py` y mueve el CHANGELOG a una
   sección con la nueva versión y su fecha.
2. Commit de release (p. ej. `v1.2.0`) y tag anotado: `git tag -a v1.2.0`.
3. `gh release create v1.2.0 --notes-file` con las notas de cambios.

## Código de conducta

Trata a las personas con respeto, asume buena fe y centra las críticas en el
código, no en quien lo escribió. SYNGET es un proyecto de tiempo libre.
