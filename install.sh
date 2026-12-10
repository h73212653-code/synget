#!/usr/bin/env bash
# Instala SYNGET: compila con cargo, copia el binario a ~/.local/bin y deja
# listos los scripts de completado para bash, zsh y fish.
#
#   install.sh               instalar (o actualizar sobre lo ya instalado)
#   install.sh --uninstall   quitar binario y completados (tus datos se quedan)
#   install.sh --purge       --uninstall y además borra ~/.config/synget
#
# Se puede ejecutar varias veces sin romper una instalación previa.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN="$HOME/.local/bin/synget"

# Rutas de completado (las tres se instalan siempre: ocupan unos KB y así el
# usuario cambia de shell sin reinstalar nada).
BASH_COMP="$HOME/.local/share/bash-completion/completions/synget"
ZSH_COMP_DIR="$HOME/.zfunc"
ZSH_COMP="$ZSH_COMP_DIR/_synget"
FISH_COMP="$HOME/.config/fish/completions/synget.fish"
# Las líneas que metemos en los rc van marcadas para poder quitarlas limpiamente.
MARK="# synget"

do_uninstall=0
do_purge=0
for arg in "$@"; do
    case "$arg" in
        --uninstall) do_uninstall=1 ;;
        --purge)     do_uninstall=1; do_purge=1 ;;
        *)
            echo "Opción desconocida: $arg" >&2
            echo "Uso: install.sh [--uninstall | --purge]" >&2
            exit 2
            ;;
    esac
done

if [ "$do_uninstall" = 1 ]; then
    rm -f "$BIN" "$BASH_COMP" "$ZSH_COMP" "$FISH_COMP"
    # Las líneas de rc que añadió este script se borran por su marca.
    for rc in "$HOME/.bashrc" "$HOME/.zshrc"; do
        if [ -f "$rc" ] && grep -q "$MARK" "$rc"; then
            grep -v "$MARK" "$rc" > "$rc.synget-tmp" || true
            mv "$rc.synget-tmp" "$rc"
        fi
    done
    # La carpeta .zfunc se queda vacía: se quita solo si lo está.
    rmdir "$ZSH_COMP_DIR" 2>/dev/null || true
    echo "SYNGET desinstalado (el binario y los completados ya no están)."
    if [ "$do_purge" = 1 ]; then
        rm -rf "$HOME/.config/synget"
        echo "También se ha borrado ~/.config/synget (config, cola e historial)."
    else
        echo "Tus datos siguen en ~/.config/synget (usar --purge para borrarlos)."
    fi
    exit 0
fi

if ! command -v cargo >/dev/null 2>&1; then
    echo "Falta cargo (Rust): instálalo antes de usar SYNGET." >&2
    echo "  Rustup (recomendado): https://rustup.rs" >&2
    echo "  Arch:   sudo pacman -S rust" >&2
    echo "  Debian: sudo apt install cargo" >&2
    echo "  Fedora: sudo dnf install cargo" >&2
    exit 1
fi

if ! command -v ffmpeg >/dev/null 2>&1; then
    echo "Falta ffmpeg: instálalo antes de usar SYNGET." >&2
    echo "  Arch:   sudo pacman -S ffmpeg" >&2
    echo "  Debian: sudo apt install ffmpeg" >&2
    echo "  Fedora: sudo dnf install ffmpeg" >&2
    exit 1
fi

if ! command -v yt-dlp >/dev/null 2>&1; then
    echo "Falta yt-dlp: instálalo antes de usar SYNGET." >&2
    echo "  Arch:   sudo pacman -S yt-dlp" >&2
    echo "  Debian: sudo apt install yt-dlp  (o pipx install yt-dlp)" >&2
    echo "  Fedora: sudo dnf install yt-dlp  (o pipx install yt-dlp)" >&2
    echo "  pipx:   python3 -m pip install --user pipx && pipx install yt-dlp" >&2
    exit 1
fi

echo "Compilando SYNGET (release)…"
cargo build --release --manifest-path "$ROOT/Cargo.toml"

mkdir -p "$HOME/.local/bin"
install -m 0755 "$ROOT/target/release/synget" "$BIN"

# --------------------------------------------------------------- completados
# Se generan con el propio binario recién instalado y se colocan donde cada
# shell los busca por sí solo.
echo "Instalando completados para bash, zsh y fish…"
mkdir -p "$(dirname "$BASH_COMP")" "$ZSH_COMP_DIR" "$(dirname "$FISH_COMP")"
"$BIN" --generate-completion bash > "$BASH_COMP"
"$BIN" --generate-completion zsh  > "$ZSH_COMP"
"$BIN" --generate-completion fish > "$FISH_COMP"

SHELL_NAME="${SHELL##*/}"

# zsh no mira ~/.zfunc salvo que se lo digas: se añade fpath una sola vez.
if [ "$SHELL_NAME" = zsh ]; then
    if ! grep -q "$MARK" "$HOME/.zshrc" 2>/dev/null; then
        printf '\nfpath=("$HOME/.zfunc" $fpath) %s\n' "$MARK" >> "$HOME/.zshrc"
        echo "  añadido: fpath hacia ~/.zfunc en ~/.zshrc"
    fi
fi

# bash solo autocarga completados si tienes el paquete bash-completion; la
# línea guardada hace lo mismo donde ese paquete no exista.
if [ "$SHELL_NAME" = bash ]; then
    if ! grep -q "$MARK" "$HOME/.bashrc" 2>/dev/null; then
        printf '\n[ -r "$HOME/.local/share/bash-completion/completions/synget" ] && . "$HOME/.local/share/bash-completion/completions/synget" %s\n' "$MARK" >> "$HOME/.bashrc"
        echo "  añadido: carga del completado de bash en ~/.bashrc"
    fi
fi

echo "SYNGET instalado en ~/.local/bin/synget"
echo "Completados: $BASH_COMP · $ZSH_COMP · $FISH_COMP"
echo "Ejecuta: synget"
echo "Comprueba tu entorno con: synget --doctor"
echo "Si «synget» no aparece, añade ~/.local/bin al PATH."
echo "Desinstalar: bash $ROOT/install.sh --uninstall   (tus datos no se tocan)"
