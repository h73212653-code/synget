#!/usr/bin/env bash
# Prueba de humo: instalación desde cero en un entorno limpio.
#
# Verifica que:
#   1. install.sh funciona en un HOME temporal sin instalaciones previas;
#   2. el binario instalado responde (--version, --help, --doctor);
#   3. ejecutar install.sh dos veces no rompe la instalación (idempotencia);
#   4. sin ffmpeg ni yt-dlp en el PATH, install.sh falla con un mensaje claro.
#
# Uso: bash tests/install_smoke.sh   (requiere cargo, ffmpeg y yt-dlp)
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

FAKE_HOME="$WORK/home"
mkdir -p "$FAKE_HOME/.local/bin"

# El HOME temporal evita ensuciar el home real, pero los shims de rustup
# buscan la toolchain bajo $HOME: con un HOME falsificado «cargo» falla con
# «no default is configured» (visto en CI de GitHub). Se conservan
# RUSTUP_HOME/CARGO_HOME explícitos para que la compilación funcione igual.
REAL_HOME="$HOME"
if [ -z "${RUSTUP_HOME:-}" ] && command -v rustup >/dev/null 2>&1; then
    RUSTUP_HOME="$(rustup show home 2>/dev/null || true)"
fi
RUSTUP_HOME="${RUSTUP_HOME:-$REAL_HOME/.rustup}"
CARGO_HOME="${CARGO_HOME:-$REAL_HOME/.cargo}"
export RUSTUP_HOME CARGO_HOME

echo "== 1. instalación limpia =="
HOME="$FAKE_HOME" bash "$REPO/install.sh"

LAUNCHER="$FAKE_HOME/.local/bin/synget"
if [ ! -x "$LAUNCHER" ]; then
    echo "FALLO: el binario no existe en ~/.local/bin" >&2
    exit 1
fi

echo "== 2. el binario funciona =="
VERSION_OUT="$("$LAUNCHER" --version)"
echo "   $VERSION_OUT"
case "$VERSION_OUT" in
    synget*) ;;
    *) echo "FALLO: --version no responde como se esperaba" >&2; exit 1 ;;
esac

"$LAUNCHER" --help >/dev/null

DOCTOR_HOME="$WORK/doctor-home"
mkdir -p "$DOCTOR_HOME"
# --doctor puede devolver 1 si falta algo del runner; lo crítico es que
# responda con su diagnóstico y no con un pánico de Rust.
DOCTOR_OUT="$(
    XDG_CONFIG_HOME="$DOCTOR_HOME/xdg" \
    SYNGET_MUSIC_DIR="$DOCTOR_HOME/musica" \
        "$LAUNCHER" --doctor 2>&1
)" || {
    if grep -qi "panicked" <<<"$DOCTOR_OUT"; then
        echo "FALLO: --doctor entró en pánico:" >&2
        echo "$DOCTOR_OUT" >&2
        exit 1
    fi
}

echo "== 3. reinstalación no rompe nada =="
HOME="$FAKE_HOME" bash "$REPO/install.sh" >/dev/null
"$LAUNCHER" --version >/dev/null

echo "== 4. sin ffmpeg ni yt-dlp, install.sh avisa =="
FAKE_BIN="$WORK/fakebin"
mkdir -p "$FAKE_BIN" "$WORK/home2"
# PATH mínimo: cargo sí está (el script compila), pero ni ffmpeg ni yt-dlp;
# el script debe fallar con un mensaje claro antes de compilar nada.
for tool in bash cargo dirname pwd install mkdir rm; do
    ln -s "$(command -v "$tool")" "$FAKE_BIN/$tool"
done
BASH="$(command -v bash)"  # ruta absoluta: el PATH restringido no la tiene
if PATH="$FAKE_BIN" HOME="$WORK/home2" "$BASH" "$REPO/install.sh" 2>"$WORK/err"; then
    echo "FALLO: install.sh no debería funcionar sin ffmpeg/yt-dlp" >&2
    exit 1
fi
grep -q "ffmpeg" "$WORK/err" || {
    echo "FALLO: el error no menciona ffmpeg" >&2
    exit 1
}

echo "OK: instalación desde cero verificada."
