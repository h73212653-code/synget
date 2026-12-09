"""Pruebas del parseo, la prioridad y la validación de la configuración."""

from __future__ import annotations

import os
from pathlib import Path

import pytest

from synget.config import (
    ConfigError,
    apply_cli,
    config_path,
    load_config,
    validate_format,
    validate_music_dir,
    validate_quality,
)


def write_config(tmp_path: Path, text: str) -> Path:
    path = tmp_path / "config.toml"
    path.write_text(text, encoding="utf-8")
    return path


# ------------------------------------------------------------ rutas estándar


def test_config_path_respects_xdg(tmp_path, monkeypatch):
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "xdg"))
    assert config_path() == tmp_path / "xdg" / "synget" / "config.toml"


def test_config_path_uses_xdg_when_set_but_empty(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_CONFIG_HOME", "   ")
    assert ".config" in str(config_path())


def test_config_path_falls_back_to_home(tmp_path, monkeypatch):
    monkeypatch.delenv("XDG_CONFIG_HOME", raising=False)
    monkeypatch.setenv("HOME", str(tmp_path))
    assert config_path() == tmp_path / ".config" / "synget" / "config.toml"


# --------------------------------------------------------------- valores base


def test_defaults_without_file(tmp_path):
    config = load_config(tmp_path / "no-existe.toml")
    assert config.music_dir == Path.home() / "Musica"
    assert config.format == "mp3"
    assert config.quality == "192"
    assert config.cookies_from_browser == ""
    assert config.config_file is None


def test_file_overrides_defaults(tmp_path):
    path = write_config(
        tmp_path,
        'music_dir = "~/Otra"\nformat = "opus"\nquality = "0"\n',
    )
    config = load_config(path)
    assert config.music_dir == Path.home() / "Otra"
    assert config.format == "opus"
    assert config.quality == "0"
    assert config.config_file == path


def test_env_overrides_file(tmp_path, monkeypatch):
    path = write_config(tmp_path, 'format = "opus"\nmusic_dir = "~/A"\n')
    monkeypatch.setenv("SYNGET_FORMAT", "m4a")
    monkeypatch.setenv("SYNGET_MUSIC_DIR", str(tmp_path / "B"))
    config = load_config(path, env=os.environ)
    assert config.format == "m4a"
    assert config.music_dir == tmp_path / "B"


def test_apply_cli_wins_over_everything(tmp_path, monkeypatch):
    path = write_config(tmp_path, 'format = "opus"\nquality = "256"\n')
    monkeypatch.setenv("SYNGET_QUALITY", "128")
    config = load_config(path, env=os.environ)
    final = apply_cli(config, fmt="mp3", quality="192", output_dir=str(tmp_path / "C"))
    assert final.format == "mp3"
    assert final.quality == "192"
    assert final.music_dir == tmp_path / "C"


# ----------------------------------------------------------------- validación


def test_invalid_format_is_rejected(tmp_path):
    path = write_config(tmp_path, 'format = "flac"\n')
    with pytest.raises(ConfigError, match="no es admitido"):
        load_config(path)


def test_invalid_quality_rejected():
    with pytest.raises(ConfigError, match="no es un número"):
        validate_quality("mp3", "abc")
    with pytest.raises(ConfigError, match="fuera de rango"):
        validate_quality("mp3", "999")
    with pytest.raises(ConfigError, match="fuera de rango"):
        validate_quality("mp3", "-5")
    assert validate_quality("mp3", "0") == "0"
    assert validate_quality("opus", "512") == "512"


def test_empty_quality_rejected():
    with pytest.raises(ConfigError, match="vacío"):
        validate_quality("mp3", "  ")


def test_invalid_music_dir_rejected():
    with pytest.raises(ConfigError, match="vacío"):
        validate_music_dir("   ")


def test_music_dir_pointing_to_file_is_rejected(tmp_path):
    file = tmp_path / "soy-un-archivo"
    file.write_text("x", encoding="utf-8")
    with pytest.raises(ConfigError, match="no es una carpeta"):
        validate_music_dir(str(file))


def test_malformed_toml_reports_path(tmp_path):
    path = write_config(tmp_path, "music_dir = [rotas\n")
    with pytest.raises(ConfigError) as excinfo:
        load_config(path)
    assert str(path) in str(excinfo.value)


def test_unreadable_config_reports_path(tmp_path):
    folder = tmp_path / "config.toml"
    folder.mkdir()
    with pytest.raises(ConfigError, match="no se pudo leer"):
        load_config(folder)


def test_unknown_keys_warn_but_do_not_fail(tmp_path):
    path = write_config(tmp_path, 'format = "mp3"\nformato = "mp3"\n')
    warnings: list[str] = []
    config = load_config(path, on_warning=warnings.append)
    assert config.format == "mp3"
    assert len(warnings) == 1
    assert "formato" in warnings[0]


def test_cookies_must_be_text(tmp_path):
    path = write_config(tmp_path, "cookies_from_browser = 42\n")
    with pytest.raises(ConfigError, match="cookies_from_browser"):
        load_config(path)


def test_validate_format_accepts_case_and_spaces():
    assert validate_format(" MP3 ") == "mp3"
    with pytest.raises(ConfigError):
        validate_format(192)
