# Soporte de SYNGET

Este documento describe qué versiones y plataformas están soportadas, qué
funciona en cada una y cómo se mantiene el proyecto.

## Matriz de plataformas

Binarios oficiales publicados en cada [release](https://github.com/h73212653-code/synget/releases)
(archivo `synget-<versión>-<target>.tar.gz` / `.zip` + `SHA256SUMS.txt`):

| Plataforma | Target | Estado |
| :--- | :--- | :--- |
| Linux x86_64 (glibc) | `x86_64-unknown-linux-gnu` | ✅ probado en CI |
| Linux ARM64 (glibc) | `aarch64-unknown-linux-gnu` | ✅ probado en CI |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | ✅ compilado en CI |
| macOS (Intel) | `x86_64-apple-darwin` | ✅ compilado en CI |
| Windows x86_64 | `x86_64-pc-windows-msvc` | ✅ compilado en CI |
| BSD, otras arquitecturas | — | ⚠️ desde el código (`cargo install --path .`) |

- **Linux**: probado en Ubuntu 24.04 (x86_64 y ARM64); debería correr en
  cualquier distribución con glibc ≥ 2.35 (Ubuntu 22.04+, Debian 12+,
  Fedora 35+…).
- **macOS**: el binario se compila con el toolchain estable de Rust; se
  espera que funcione en macOS 12 (Monterey) o posterior.
- **Windows**: Windows 10 o posterior, x86_64. La interfaz y las descargas
  funcionan igual; las limitaciones están en la tabla siguiente.

## Matriz de funcionalidades por plataforma

| Funcionalidad | Linux | macOS | Windows |
| :--- | :---: | :---: | :---: |
| Cola, descargas, etiquetas y carátula | ✅ | ✅ | ✅ |
| Persistencia de sesión (`estado.toml` / `historial.jsonl`) | ✅ | ✅ | ✅ |
| Cancelación sin procesos residuales (Ctrl+X) | ✅ grupo | ✅ grupo | ✅ job object |
| Pausa / reanudación (Ctrl+P) | ✅ SIGSTOP | ✅ SIGSTOP | ❌ no hay parada de procesos |
| PEGADO inteligente y edición readline | ✅ | ✅ | ✅ |
| Completado de shell | bash · zsh · fish · elvish | bash · zsh · fish · elvish | powershell · elvish¹ |
| `--doctor` / `--doctor --json` | ✅ | ✅ | ✅ |

¹ El completado se genera con `synget --generate-completion <shell>`; en
Windows usa PowerShell 5+ o elvish.

**Por qué Windows no pausa**: la pausa se implementa enviando `SIGSTOP` al
grupo de procesos de yt-dlp; Windows no tiene señales de parada de procesos.
En Windows `Ctrl+P` avisa de que no está disponible; la cancelación sí es
total: cada descarga vive en un *job object* con
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, así que cancelar (o que SYNGET muera)
lleva consigo a yt-dlp y a ffmpeg sin dejar huérfanos.

## Dependencias y versiones mínimas

| Dependencia | Mínimo | Notas |
| :--- | :--- | :--- |
| `ffmpeg` | 4.x | conversión, carátula y etiquetas |
| `yt-dlp` | 2023.10.13 | si YouTube pide verificación: `--cookies-from-browser` |
| Rust (solo compilar) | estable actual (probado con 1.100) | edition 2021 |

`synget --doctor` comprueba las dependencias y avisa si `yt-dlp` está
antiguo (descargas fallidas por cambios de YouTube se arreglan casi siempre
actualizándolo: `pipx upgrade yt-dlp` o el gestor de tu distribución).

## Verificación de los binarios

Cada release incluye:

1. **SHA-256** por archivo y un `SHA256SUMS.txt` global:

   ```bash
   sha256sum -c SHA256SUMS.txt
   ```

2. **Atestaciones de procedencia** (firma keyless de GitHub Actions):

   ```bash
   gh attestation verify synget-<versión>-<target>.tar.gz \
     --owner h73212653-code
   ```

   Confirma que el archivo se construyó desde el código de este repositorio
   en el workflow de release correspondiente.

## Política de mantenimiento

- **Versiones soportadas**: la última minor (`2.x`) recibe correcciones; las
  anteriores reciben arreglos de seguridad hasta la siguiente minor estable.
- **Cambios mayores**: solo con sección «Cambiado»/«Eliminado» en el
  CHANGELOG y avance de versión en el release.
- **Seguridad**: los fallos se reportan por
  [GitHub Issues](https://github.com/h73212653-code/synget/issues) (o por
  mensaje privado al mantenedor si exponen datos privados). SYNGET no
  almacena credenciales: solo configuración propia y el historial local.
- **Dependencias externas**: `yt-dlp` y `ffmpeg` se actualizan por tu parte;
  SYNGET los invoca como subprocess y no los vendors. Los releases de SYNGET
  no incluyen ni actualizan yt-dlp (evita sorpresas y decisiones por ti).
- **Rollback**: cada versión está etiquetada; para volver a una anterior,
  descarga su archivo del release correspondiente o compila desde el tag:

  ```bash
  git checkout v2.2.0 && cargo build --release
  ```

## Contribución

- Rust estable; `cargo fmt` y `cargo clippy --all-targets` limpios.
- Las pruebas **no tocan YouTube ni la red real**: se usa un yt-dlp falso o
  un servidor HTTP local (ver `tests/`).
- Cambios de comportamiento se acompañan de pruebas unitarias o de
  integración y de su entrada en el CHANGELOG.
- Commits, código y documentación en español, como el resto del proyecto.