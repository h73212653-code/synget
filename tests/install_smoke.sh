#!/usr/bin/env bash
# Prueba de humo: instalación desde cero en un entorno limpio.
#
# Verifica que:
#   1. install.sh funciona en un HOME temporal sin instalaciones previas;
#   2. el binario instalado responde (--version, --help, --doctor);
#   3. los completados de bash/zsh/fish se instalan y sus scripts son válidos
#      (bash -n, zsh -n y fish -n cuando esos shells existen en el runner);
#   4. ejecutar install.sh dos veces no rompe la instalación (idempotencia,
#      incluidas las líneas de .bashrc/.zshrc: nunca se duplican);
#   5. sin ffmpeg ni yt-dlp en el PATH, install.sh falla con un mensaje claro;
#   6. --uninstall quita binario, completados y líneas de rc, y respeta
#      ~/.config/synget; --purge lo borra. Desinstalar no necesita cargo.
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

fail() { echo "FALLO: $*" >&2; exit 1; }

echo "== 1. instalación limpia =="
HOME="$FAKE_HOME" SHELL=/bin/bash bash "$REPO/install.sh"

LAUNCHER="$FAKE_HOME/.local/bin/synget"
[ -x "$LAUNCHER" ] || fail "el binario no existe en ~/.local/bin"

echo "== 2. el binario funciona =="
VERSION_OUT="$("$LAUNCHER" --version)"
echo "   $VERSION_OUT"
case "$VERSION_OUT" in
    synget*) ;;
    *) fail "--version no responde como se esperaba" ;;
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

echo "== 3. completados instalados y sintaxis válida =="
BASH_COMP="$FAKE_HOME/.local/share/bash-completion/completions/synget"
ZSH_COMP="$FAKE_HOME/.zfunc/_synget"
FISH_COMP="$FAKE_HOME/.config/fish/completions/synget.fish"
[ -s "$BASH_COMP" ] || fail "falta el completado de bash"
[ -s "$ZSH_COMP" ] || fail "falta el completado de zsh"
[ -s "$FISH_COMP" ] || fail "falta el completado de fish"

# Que el fichero generado sea válido para su shell (no solo que exista).
bash -n "$BASH_COMP" || fail "el script de completado de bash no pasa bash -n"
head -1 "$ZSH_COMP" | grep -q "#compdef synget" || fail "el zsh::_synget debe declarar #compdef synget"
grep -q "complete -c synget" "$FISH_COMP" || fail "el fish no menciona synget"
if command -v zsh >/dev/null 2>&1; then
    zsh -n "$ZSH_COMP" || fail "el script de completado de zsh no pasa zsh -n"
else
    echo "   (zsh no está en el PATH: se omite zsh -n)"
fi
if command -v fish >/dev/null 2>&1; then
    fish -n "$FISH_COMP" || fail "el script de completado de fish no pasa fish -n"
else
    echo "   (fish no está en el PATH: se omite fish -n)"
fi
# La línea guardada de ~/.bashrc debe ser sintaxis bash válida.
grep -q "synget" "$FAKE_HOME/.bashrc" || fail ".bashrc no carga el completado"
bash -n "$FAKE_HOME/.bashrc" || fail ".bashrc quedó sintácticamente roto"

echo "== 4. reinstalación no rompe nada ni duplica líneas =="
HOME="$FAKE_HOME" SHELL=/bin/bash bash "$REPO/install.sh" >/dev/null
"$LAUNCHER" --version >/dev/null
[ -s "$BASH_COMP" ] && [ -s "$ZSH_COMP" ] && [ -s "$FISH_COMP" ] || fail "se perdieron completados"
n_bashrc="$(grep -c "synget" "$FAKE_HOME/.bashrc")"
[ "$n_bashrc" = 1 ] || fail ".bashrc duplicó la línea de synget ($n_bashrc)"

# Con SHELL=zsh también se configura ~/.zshrc una sola vez.
HOME="$FAKE_HOME" SHELL=/usr/bin/zsh bash "$REPO/install.sh" >/dev/null
HOME="$FAKE_HOME" SHELL=/usr/bin/zsh bash "$REPO/install.sh" >/dev/null
grep -q "zfunc" "$FAKE_HOME/.zshrc" || fail ".zshrc no añade fpath hacia ~/.zfunc"
n_zshrc="$(grep -c "synget" "$FAKE_HOME/.zshrc")"
[ "$n_zshrc" = 1 ] || fail ".zshrc duplicó la línea de synget ($n_zshrc)"
if command -v zsh >/dev/null 2>&1; then
    zsh -n "$FAKE_HOME/.zshrc" || fail ".zshrc quedó sintácticamente roto"
fi

echo "== 5. sin ffmpeg ni yt-dlp, install.sh avisa =="
FAKE_BIN="$WORK/fakebin"
mkdir -p "$FAKE_BIN" "$WORK/home2"
# PATH mínimo: cargo sí está (el script compila), pero ni ffmpeg ni yt-dlp;
# el script debe fallar con un mensaje claro antes de compilar nada.
for tool in bash cargo dirname pwd install mkdir rm; do
    ln -s "$(command -v "$tool")" "$FAKE_BIN/$tool"
done
BASH="$(command -v bash)"  # ruta absoluta: el PATH restringido no la tiene
if PATH="$FAKE_BIN" HOME="$WORK/home2" "$BASH" "$REPO/install.sh" 2>"$WORK/err"; then
    fail "install.sh no debería funcionar sin ffmpeg/yt-dlp"
fi
grep -q "ffmpeg" "$WORK/err" || fail "el error no menciona ffmpeg"

echo "== 6. --uninstall limpia todo y respeta los datos =="
# Datos que el usuario tiene derecho a conservar entre versiones.
mkdir -p "$FAKE_HOME/.config/synget"
echo "persist = false" > "$FAKE_HOME/.config/synget/config.toml"
# Desinstalar no debe necesitar cargo ni ffmpeg: PATH pelado.
if ! PATH="/usr/bin:/bin" HOME="$FAKE_HOME" "$BASH" "$REPO/install.sh" --uninstall >"$WORK/uninstall.out" 2>&1; then
    cat "$WORK/uninstall.out" >&2
    fail "--uninstall falló sin cadena de dependencias a mano"
fi
[ ! -e "$LAUNCHER" ] || fail "el binario sigue ahí tras --uninstall"
[ ! -e "$BASH_COMP" ] || fail "queda el completado de bash"
[ ! -e "$ZSH_COMP" ] || fail "queda el completado de zsh"
[ ! -e "$FISH_COMP" ] || fail "queda el completado de fish"
[ ! -e "$FAKE_HOME/.zfunc" ] || fail "queda la carpeta ~/.zfunc vacía"
if grep -q "synget" "$FAKE_HOME/.bashrc"; then fail "--uninstall no quitó la línea de .bashrc"; fi
if grep -q "synget" "$FAKE_HOME/.zshrc"; then fail "--uninstall no quitó la línea de .zshrc"; fi
grep -q "persist = false" "$FAKE_HOME/.config/synget/config.toml" || fail "--uninstall borró datos del usuario"

echo "== 7. --purge borra también la configuración =="
PATH="/usr/bin:/bin" HOME="$FAKE_HOME" "$BASH" "$REPO/install.sh" --purge >/dev/null
[ ! -e "$FAKE_HOME/.config/synget" ] || fail "--purge no borró ~/.config/synget"

echo "OK: instalación, completados, desinstalación y purga verificados."
