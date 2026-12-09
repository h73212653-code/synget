#!/usr/bin/env bash
# Prueba de humo: instalación desde cero en un entorno limpio.
#
# Verifica que:
#   1. install.sh funciona en un HOME temporal sin instalaciones previas;
#   2. el lanzador enlazado responde (--version, --help, --doctor);
#   3. ejecutar install.sh dos veces no rompe la instalación (idempotencia);
#   4. sin ffmpeg en el PATH, install.sh falla con un mensaje claro.
#
# Uso: bash tests/install_smoke.sh   (requiere ffmpeg y python3 >= 3.11)
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

FAKE_HOME="$WORK/home"
mkdir -p "$FAKE_HOME/.local/bin"

echo "== 1. instalación limpia =="
HOME="$FAKE_HOME" bash "$REPO/install.sh"

LAUNCHER="$FAKE_HOME/.local/bin/synget"
if [ ! -x "$LAUNCHER" ]; then
    echo "FALLO: el lanzador no existe en ~/.local/bin" >&2
    exit 1
fi

echo "== 2. el lanzador funciona =="
VERSION_OUT="$("$LAUNCHER" --version)"
echo "   $VERSION_OUT"
case "$VERSION_OUT" in
    synget*) ;;
    *) echo "FALLO: --version no responde como se esperaba" >&2; exit 1 ;;
esac

"$LAUNCHER" --help >/dev/null

DOCTOR_HOME="$WORK/doctor-home"
mkdir -p "$DOCTOR_HOME"
# --doctor puede devolver 1 si falta algo del runner; lo crítico es que no
# lance una traza de Python.
DOCTOR_OUT="$(
    XDG_CONFIG_HOME="$DOCTOR_HOME/xdg" \
    SYNGET_MUSIC_DIR="$DOCTOR_HOME/musica" \
        "$LAUNCHER" --doctor 2>&1
)" || {
    if grep -q "Traceback" <<<"$DOCTOR_OUT"; then
        echo "FALLO: --doctor lanzó una traza:" >&2
        echo "$DOCTOR_OUT" >&2
        exit 1
    fi
}

echo "== 3. reinstalación no rompe nada =="
HOME="$FAKE_HOME" bash "$REPO/install.sh" >/dev/null
"$LAUNCHER" --version >/dev/null

echo "== 4. sin ffmpeg, install.sh avisa =="
FAKE_BIN="$WORK/fakebin"
mkdir -p "$FAKE_BIN" "$WORK/home2"
ln -s "$(command -v dirname)" "$FAKE_BIN/dirname"
BASH="$(command -v bash)"  # ruta absoluta: el PATH restringido no la tiene
if PATH="$FAKE_BIN" HOME="$WORK/home2" "$BASH" "$REPO/install.sh" 2>"$WORK/err"; then
    echo "FALLO: install.sh no debería funcionar sin ffmpeg" >&2
    exit 1
fi
grep -q "ffmpeg" "$WORK/err" || {
    echo "FALLO: el error no menciona ffmpeg" >&2
    exit 1
}

echo "OK: instalación desde cero verificada."
