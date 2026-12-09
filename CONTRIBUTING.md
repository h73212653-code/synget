# Contribuir a SYNGET

¡Gracias por querer mejorar SYNGET! Este documento explica cómo preparar el
entorno, ejecutar las pruebas y el proceso para proponer cambios.

## Preparar el entorno

Necesitas el toolchain de Rust ([rustup](https://rustup.rs)) y, para probar
descargas de verdad, `ffmpeg` y `yt-dlp` en el PATH.

```bash
git clone https://github.com/h73212653-code/synget.git
cd synget
cargo build
```

Comprueba que todo funciona:

```bash
cargo test                 # suite completa (unitaria + integración)
cargo fmt --check          # formato
cargo clippy --all-targets -- -D warnings   # lints
synget --doctor            # diagnóstico de tu entorno
```

Las pruebas **no dependen de YouTube**: las unitarias no tocan la red y la
prueba de integración levanta un servidor HTTP local con un archivo de
prueba. Si `yt-dlp` o `ffmpeg` no están instalados, la integración se salta
con un aviso (en el CI de GitHub vienen preinstalados).

## Estructura del código

| Módulo | Responsabilidad |
| :--- | :--- |
| `src/main.rs` | punto de entrada del binario |
| `src/cli.rs` | clap: opciones CLI y modo descarga directa |
| `src/app.rs` | la TUI (ratatui + crossterm) y la cola de trabajos |
| `src/queue.rs` | la cola: estados, cancelación, reintentos |
| `src/downloader.rs` | búsqueda y descarga con yt-dlp (subprocess) |
| `src/config.rs` | carga (XDG), prioridad y validación |
| `src/errors.rs` | clasificación de errores y pistas |
| `src/doctor.rs` | `synget --doctor` |
| `src/util.rs` | funciones puras (detección de enlaces, duraciones) |

Las pruebas unitarias viven en cada módulo (`#[cfg(test)]`); la de
integración, en `tests/downloader_integration.rs`; el humo de instalación, en
`tests/install_smoke.sh`.

## Convenciones

- Edición 2021; el código debe pasar `cargo fmt` y `cargo clippy -D warnings`.
- Comentarios, mensajes de la interfaz, errores y commits **en español**.
- Añade pruebas por cada cambio de comportamiento.
- Mantén `CHANGELOG.md` actualizado en tus PR (sección «Sin publicar»).

## Reportar errores

Abre un issue con:

1. La salida de `synget --doctor`.
2. La salida de `synget --version`.
3. El comando exacto que ejecutaste y el mensaje completo del error.
4. Tu distribución y versión de ffmpeg y yt-dlp (`ffmpeg -version`,
   `yt-dlp --version`).

Para problemas de descarga (vídeo que no encuentra, verificación constante),
adjunta también esa versión de yt-dlp: YouTube cambia a menudo y suele bastar
con actualizarlo.

## Proponer cambios

1. Biforca el repo y crea una rama a partir de `main`.
2. Haz cambios pequeños y focados; un PR = una idea.
3. Ejecuta `cargo test`, `cargo fmt --check` y `cargo clippy --all-targets`
   antes de abrir el PR.
4. Describe qué hace el cambio y cómo lo probaste.

## Proceso de releases

El mantenedor publica versiones con `gh release`:

1. Actualiza `version` en `Cargo.toml` y mueve el CHANGELOG a una sección con
   la nueva versión y su fecha.
2. Commit de release (p. ej. `v2.1.0`) y tag anotado: `git tag -a v2.1.0`.
3. `gh release create v2.1.0 --notes-file` con las notas de cambios.

## Código de conducta

Trata a las personas con respeto, asume buena fe y centra las críticas en el
código, no en quien lo escribió. SYNGET es un proyecto de tiempo libre.
