"""Pruebas del lanzador ``bin/synget`` y de las comprobaciones de install.sh.

No instalan dependencias: usan un venv falso y un PATH reducido. La
instalación completa desde cero la cubre ``tests/install_smoke.sh`` (CI).
"""

from __future__ import annotations

import os
import shutil
import stat
import subprocess
import sys
from pathlib import Path

import pytest

from synget import __version__

REPO = Path(__file__).resolve().parents[1]
LAUNCHER_SRC = REPO / "bin" / "synget"
INSTALL_SH = REPO / "install.sh"
# bash con ruta absoluta: las pruebas de install.sh usan un PATH mínimo.
BASH = shutil.which("bash") or "/bin/bash"


@pytest.fixture
def fake_repo(tmp_path):
    """Copia mínima del repo con un venv falso que apunta al python actual."""
    root = tmp_path / "synget"
    (root / "bin").mkdir(parents=True)
    shutil.copy(LAUNCHER_SRC, root / "bin" / "synget")
    shutil.copytree(REPO / "synget", root / "synget")
    venv_bin = root / ".venv" / "bin"
    venv_bin.mkdir(parents=True)
    (venv_bin / "python").symlink_to(sys.executable)
    return root


def run_launcher(root: Path, *args: str, env: dict | None = None):
    return subprocess.run(
        [str(root / "bin" / "synget"), *args],
        capture_output=True,
        text=True,
        env=env,
        timeout=60,
    )


def test_launcher_prints_version(fake_repo):
    result = run_launcher(fake_repo, "--version")
    assert result.returncode == 0, result.stderr
    assert __version__ in result.stdout


def test_launcher_help(fake_repo):
    result = run_launcher(fake_repo, "--help")
    assert result.returncode == 0, result.stderr
    assert "Uso:" in result.stdout or "usage:" in result.stdout.lower()
    assert "--doctor" in result.stdout


def test_launcher_doctor_isolated(fake_repo, tmp_path):
    env = {
        **os.environ,
        "XDG_CONFIG_HOME": str(tmp_path / "xdg"),
        "SYNGET_MUSIC_DIR": str(tmp_path / "musica"),
    }
    result = run_launcher(fake_repo, "--doctor", env=env)
    # 0 o 1 según el entorno, pero nunca debe explotar
    assert result.returncode in (0, 1), result.stderr
    assert "diagnóstico" in result.stdout


def make_minimal_bin(tmp_path: Path, *extra: str) -> Path:
    """PATH mínimo con ``dirname`` (lo usa install.sh) y extras opcionales."""
    fakebin = tmp_path / "fakebin"
    fakebin.mkdir(exist_ok=True)
    for name in ("dirname", *extra):
        target = shutil.which(name)
        if target:
            (fakebin / name).symlink_to(target)
    return fakebin


def test_install_sh_requires_ffmpeg(tmp_path):
    """Sin ffmpeg en el PATH, install.sh debe fallar con explicación."""
    fakebin = make_minimal_bin(tmp_path)
    env = {"PATH": str(fakebin), "HOME": str(tmp_path / "home")}
    result = subprocess.run(
        [BASH, str(INSTALL_SH)], env=env, capture_output=True, text=True, timeout=60
    )
    assert result.returncode == 1
    assert "ffmpeg" in result.stderr
    assert "sudo" in result.stderr  # pistas de instalación por distro


def test_install_sh_rejects_old_python(tmp_path):
    """Un python3 que falla la comprobación de versión debe bloquear."""
    fakebin = make_minimal_bin(tmp_path)
    ffmpeg = fakebin / "ffmpeg"
    ffmpeg.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    ffmpeg.chmod(ffmpeg.stat().st_mode | stat.S_IXUSR)
    python3 = fakebin / "python3"
    python3.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
    python3.chmod(python3.stat().st_mode | stat.S_IXUSR)
    env = {"PATH": str(fakebin), "HOME": str(tmp_path / "home")}
    result = subprocess.run(
        [BASH, str(INSTALL_SH)], env=env, capture_output=True, text=True, timeout=60
    )
    assert result.returncode == 1
    assert "3.11" in result.stderr
