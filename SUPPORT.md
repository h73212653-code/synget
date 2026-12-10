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
| Pausa / reanudación (Ctrl+P) | ✅ SIGSTOP real | ✅ SIGSTOP real | ⚠️ pausa «lógica» |
| PEGADO inteligente y edición readline | ✅ | ✅ | ✅ |
| Completado de shell | bash · zsh · fish · elvish | bash · zsh · fish · elvish | powershell · elvish¹ |
| `--ascii` (interfaz sin Unicode) | ✅ | ✅ | ✅ |
| Ayuda superpuesta (`?`) | ✅ | ✅ | ✅ |
| `--doctor` / `--doctor --json` | ✅ | ✅ | ✅ |

¹ El completado se genera con `synget --generate-completion <shell>`; en
Windows usa PowerShell 5+ o elvish. En unix, `install.sh` ya los instala
solo (bash/zsh/fish) y `install.sh --uninstall` los quita sin dejar rastro;
el paquete de AUR los coloca en `/usr/share/...` según las convenciones de
Arch.

## Empaquetado por distribución

| Método | Dónde | Notas |
| :--- | :--- | :--- |
| Binarios oficiales | [releases](https://github.com/h73212653-code/synget/releases) | 5 targets + `SHA256SUMS.txt` + atestaciones |
| AUR (Arch) | `synget` en el AUR / [`packaging/aur/PKGBUILD`](packaging/aur) | compila desde el tag, `cargo test` incluido; `yay -S synget` |
| install.sh | raíz del repositorio | binario a `~/.local/bin` + completados; `--uninstall` / `--purge` |
| `cargo install --path .` | desde el código | para BSD u otros targets sin binario oficial |

Un PKGBUILD para otra distribución se escribe en dos minutos sobre el de AUR
(compila con `cargo build --release --locked --offline` tras un
`cargo fetch --locked` en `prepare()`).

**Por qué Windows no congela la descarga**: la pausa real se implementa
enviando `SIGSTOP` al grupo de procesos de yt-dlp; Windows no tiene señales de
parada de procesos. Allí `Ctrl+P` aplica una **pausa «lógica»**: el trabajo en
curso termina de verdad y la cola no arranca ninguno nuevo hasta volver a
pulsar `Ctrl+P` (el aviso de la interfaz lo recuerda). Sin descarga activa,
`Ctrl+P` pausa la cola también en Windows. La cancelación sí es total en
todas las plataformas: cada descarga vive en un *job object* con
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

## Actualizar yt-dlp de forma controlada

`yt-dlp` es la pieza que YouTube rompe con más frecuencia; cuando descargas
fallas que antes funcionaban, actualizarlo es el primer remedio. SYNGET no
lo toca: decide tú cuándo. Verifica después con `yt-dlp --version` o con el
apartado yt-dlp de `synget --doctor` (avisa si está antiguo).

| Gestor | Actualizar | Fijar / retroceder versión |
| :--- | :--- | :--- |
| Arch (pacman) | `sudo pacman -Syu yt-dlp` | `sudo pacman -U /var/cache/pacman/pkg/yt-dlp-<versión>-*.pkg.tar.zst` |
| Debian/Ubuntu (apt) | `sudo apt install --only-upgrade yt-dlp` | el paquete de la distribución suele ser viejo; para la última, `uv tool install yt-dlp` |
| uv | `uv tool upgrade yt-dlp` | `uv tool install "yt-dlp==<versión>"` |
| pipx | `pipx upgrade yt-dlp` | `pipx install "yt-dlp==<versión>"` |
| pip de usuario | `python3 -m pip install --user -U yt-dlp` | `python3 -m pip install --user "yt-dlp==<versión>"` |
| Homebrew | `brew upgrade yt-dlp` | reinstalar la fórmula `yt-dlp` con la versión guardada en `brew` |

Si YouTube cambia el descifrado y pide el plugin decodificador, se añade al
mismo sitio donde vive yt-dlp: `uv tool install yt-dlp --with yt-dlp-ejs`
(o `pipx inject yt-dlp yt-dlp-ejs`). El runtime JavaScript (`node` o `deno`)
también cuenta: `--doctor` comprueba ambos.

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
- **Dependencias externas**: `yt-dlp` y `ffmpeg` se actualizan por tu parte
  (arriba tienes las órdenes por gestor); SYNGET los invoca como subprocess
  y no los vendor. Los releases de SYNGET no incluyen ni actualizan yt-dlp
  (evita sorpresas y decisiones por ti).
- **Rollback**: cada versión queda publicada con su tag, su release con
  binarios y su paquete. Según cómo la instalaras:

  ```bash
  # binario oficial: el archivo de la versión anterior, verificado igual que
  # arriba (SHA-256 y atestación)
  gh release download v2.3.0 --pattern 'synget-2.3.0-*x86_64-unknown-linux-gnu*'
  gh release download v2.3.0 --pattern 'SHA256SUMS.txt'
  sha256sum -c SHA256SUMS.txt
  install -m 0755 synget-2.3.0-x86_64-unknown-linux-gnu ~/.local/bin/synget

  # desde el código: el tag antiguo, con install.sh (los completados viajan)
  git checkout v2.3.0 && ./install.sh

  # AUR (yay): reaprovecha el paquete ya construido en su caché
  ls ~/.cache/yay/synget/            # versiones construidas en esta máquina
  sudo pacman -U ~/.cache/yay/synget/synget-2.3.0-*.pkg.tar.zst
  # (si no hay caché: edita pkgver + tag en el PKGBUILD y makepkg -si)
  ```

  Desinstalar por completo antes de cambiar de método:
  `install.sh --uninstall` (o `--purge` si quieres borrar también
  `~/.config/synget`). Con `persist`, la cola y el historial se conservan
  entre versiones: un formato escrito por una versión antigua se lee igual.

## Contribución

- Rust estable; `cargo fmt` y `cargo clippy --all-targets` limpios.
- Las pruebas **no tocan YouTube ni la red real**: se usa un yt-dlp falso o
  un servidor HTTP local (ver `tests/`).
- Cambios de comportamiento se acompañan de pruebas unitarias o de
  integración y de su entrada en el CHANGELOG.
- Commits, código y documentación en español, como el resto del proyecto.