#!/usr/bin/env bash
# Instala SYNGET: compila con cargo y copia el binario a ~/.local/bin.
# Se puede ejecutar varias veces sin romper una instalación previa.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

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
install -m 0755 "$ROOT/target/release/synget" "$HOME/.local/bin/synget"

echo "SYNGET instalado en ~/.local/bin/synget"
echo "Ejecuta: synget"
echo "Comprueba tu entorno con: synget --doctor"
echo "Si «synget» no aparece, añade ~/.local/bin al PATH."
