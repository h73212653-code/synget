"""Pruebas de ``synget --doctor``: entorno sano, ffmpeg ausente, config rota."""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

import pytest

from synget import doctor as doctor_module
from synget.doctor import run_doctor


def write_config(xdg_root: Path, text: str) -> Path:
    path = xdg_root / "synget" / "config.toml"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


@pytest.fixture
def fake_ffmpeg(monkeypatch):
    """Finge que ffmpeg existe y responde correctamente."""
    monkeypatch.setattr(doctor_module.shutil, "which", lambda name: "/usr/bin/ffmpeg")
    completed = SimpleNamespace(returncode=0, stdout="ffmpeg version 7.0\n", stderr="")
    monkeypatch.setattr(doctor_module.subprocess, "run", lambda *a, **k: completed)


def test_doctor_ok(tmp_path, fake_ffmpeg, capsys):
    music = tmp_path / "musica"
    write_config(tmp_path / "xdg", f'music_dir = "{music}"\n')
    assert run_doctor() == 0
    out = capsys.readouterr().out
    assert "todo listo" in out
    assert music.is_dir()  # la carpeta se crea si falta


def test_doctor_missing_ffmpeg(tmp_path, monkeypatch, capsys):
    monkeypatch.setattr(doctor_module.shutil, "which", lambda name: None)
    monkeypatch.setenv("SYNGET_MUSIC_DIR", str(tmp_path / "musica"))
    assert run_doctor() == 1
    out = capsys.readouterr().out
    assert "ffmpeg no está en el PATH" in out
    assert "pacman" in out  # pistas de instalación


def test_doctor_broken_config(tmp_path, fake_ffmpeg, capsys):
    write_config(tmp_path / "xdg", 'format = "flac"\n')
    assert run_doctor() == 1
    assert "no es admitido" in capsys.readouterr().out


def test_doctor_without_config_warns(tmp_path, monkeypatch, fake_ffmpeg, capsys):
    monkeypatch.setenv("SYNGET_MUSIC_DIR", str(tmp_path / "musica"))
    assert run_doctor() == 0
    out = capsys.readouterr().out
    assert "predeterminados" in out


def test_doctor_music_dir_is_file(tmp_path, fake_ffmpeg, capsys):
    file = tmp_path / "soy-un-archivo"
    file.write_text("x", encoding="utf-8")
    write_config(tmp_path / "xdg", f'music_dir = "{file}"\n')
    assert run_doctor() == 1
    assert "no es una carpeta" in capsys.readouterr().out


def test_doctor_ffmpeg_broken(tmp_path, monkeypatch, capsys):
    monkeypatch.setattr(doctor_module.shutil, "which", lambda name: "/usr/bin/ffmpeg")
    completed = SimpleNamespace(returncode=1, stdout="", stderr="daño")
    monkeypatch.setattr(doctor_module.subprocess, "run", lambda *a, **k: completed)
    assert run_doctor() == 1
    assert "ffmpeg responde con error" in capsys.readouterr().out


def test_doctor_reports_dependencies(tmp_path, monkeypatch, fake_ffmpeg, capsys):
    monkeypatch.setenv("SYNGET_MUSIC_DIR", str(tmp_path / "musica"))
    assert run_doctor() in (0, 1)
    out = capsys.readouterr().out
    for dep in ("yt_dlp", "textual", "mutagen"):
        assert dep in out
