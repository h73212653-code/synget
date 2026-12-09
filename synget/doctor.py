"""``synget --doctor``: comprueba que el entorno pueda descargar música.

Revisa Python, las dependencias, ffmpeg, el archivo de configuración y los
permisos de la carpeta de destino. Devuelve 0 si todo es correcto y 1 si hay
algo que arreglar; cada problema imprime una pista concreta.
"""

from __future__ import annotations

import importlib.metadata
import shutil
import subprocess
import sys
from pathlib import Path

from .config import Config, ConfigError, config_path, load_config

MIN_PYTHON = (3, 11)
_DEPENDENCIES = ("yt_dlp", "textual", "mutagen")


class _Doctor:
    def __init__(self) -> None:
        self.failures = 0
        self.warnings = 0

    def ok(self, text: str) -> None:
        print(f"  \033[32m✓\033[0m {text}")

    def fail(self, text: str, hint: str = "") -> None:
        self.failures += 1
        print(f"  \033[31m✗\033[0m {text}")
        if hint:
            for line in hint.splitlines():
                print(f"    {line}")

    def warn(self, text: str) -> None:
        self.warnings += 1
        print(f"  \033[33m!\033[0m {text}")

    def section(self, title: str) -> None:
        print(f"\n{title}")


def _check_python(doctor: _Doctor) -> None:
    doctor.section("Python")
    current = sys.version_info[:3]
    if current >= MIN_PYTHON:
        doctor.ok(f"Python {'.'.join(map(str, current))}")
    else:
        doctor.fail(
            f"Python {'.'.join(map(str, current))} es demasiado antiguo",
            f"SYNGET necesita Python {'.'.join(map(str, MIN_PYTHON))} o superior.",
        )


def _check_dependencies(doctor: _Doctor) -> None:
    doctor.section("Dependencias")
    for name in _DEPENDENCIES:
        try:
            version = importlib.metadata.version(name)
        except importlib.metadata.PackageNotFoundError:
            doctor.fail(
                f"falta el paquete «{name}»",
                "reinstala SYNGET con ./install.sh o ejecuta "
                ".venv/bin/pip install -r requirements.txt",
            )
        else:
            doctor.ok(f"{name} {version}")


def _check_ffmpeg(doctor: _Doctor) -> None:
    doctor.section("FFmpeg")
    binary = shutil.which("ffmpeg")
    if not binary:
        doctor.fail(
            "ffmpeg no está en el PATH",
            "SYNGET lo usa para convertir el audio y añadir la carátula.\n"
            "Arch: sudo pacman -S ffmpeg · Debian: sudo apt install ffmpeg\n"
            "Fedora: sudo dnf install ffmpeg",
        )
        return
    doctor.ok(f"ffmpeg en {binary}")
    try:
        result = subprocess.run(
            [binary, "-version"], capture_output=True, text=True, timeout=10
        )
        first_line = result.stdout.splitlines()[0] if result.stdout else ""
        if result.returncode == 0:
            doctor.ok(first_line[:70])
        else:
            doctor.fail("ffmpeg responde con error", first_line[:120])
    except (OSError, subprocess.SubprocessError) as exc:
        doctor.fail(f"no pude ejecutar ffmpeg ({exc})")


def _check_config(doctor: _Doctor) -> Config | None:
    doctor.section("Configuración")
    path = config_path()
    if path.exists():
        doctor.ok(f"archivo encontrado: {path}")
    else:
        doctor.warn(
            f"no existe {path}; se usan los valores predeterminados "
            "(copia config.example.toml para personalizar)"
        )
    try:
        config = load_config()
    except ConfigError as exc:
        doctor.fail(str(exc), "corrige el archivo y vuelve a ejecutar synget --doctor")
        return None
    doctor.ok(
        f"music_dir={config.music_dir} · format={config.format} · "
        f"quality={config.quality} · cookies_from_browser="
        f"{config.cookies_from_browser or '(vacío)'}"
    )
    return config


def _check_music_dir(doctor: _Doctor, config: Config | None) -> None:
    doctor.section("Carpeta de destino")
    if config is None:
        doctor.warn("sin configuración válida no puedo comprobar la carpeta")
        return
    directory = config.music_dir
    try:
        if not directory.exists():
            directory.mkdir(parents=True, exist_ok=True)
            doctor.ok(f"creada: {directory}")
        elif directory.is_file():
            doctor.fail(
                f"{directory} existe pero es un archivo",
                "elige otra ruta en music_dir de la configuración",
            )
            return
        else:
            doctor.ok(f"existe: {directory}")
        if directory.resolve() == Path.home():
            doctor.warn(f"{directory} es tu carpeta personal; ¿seguro que la quieres?")
        probe = directory / ".synget-write-test"
        probe.write_text("ok", encoding="utf-8")
        probe.unlink()
        doctor.ok("se puede escribir en la carpeta")
    except PermissionError:
        doctor.fail(
            f"sin permiso de escritura en {directory}",
            "revisa la propiedad (ls -ld) y ajústala con chmod/chown,\n"
            "o cambia music_dir en la configuración",
        )
    except OSError as exc:
        doctor.fail(f"no pude comprobar {directory} ({exc})")


def run_doctor() -> int:
    """Ejecuta todas las comprobaciones; devuelve 0 si todo está bien."""
    print("SYNGET · diagnóstico del entorno")
    doctor = _Doctor()
    _check_python(doctor)
    _check_dependencies(doctor)
    _check_ffmpeg(doctor)
    config = _check_config(doctor)
    _check_music_dir(doctor, config)

    print()
    if doctor.failures:
        print(f"Resultado: {doctor.failures} problema(s) que arreglar.")
        return 1
    if doctor.warnings:
        print(f"Resultado: todo funciona, con {doctor.warnings} aviso(s).")
    else:
        print("Resultado: todo listo. ¡A descargar!")
    return 0
