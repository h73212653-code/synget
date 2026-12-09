"""Pruebas de la CLI: argparse, --version, --help y errores de config."""

from __future__ import annotations

import pytest

from synget import __version__
from synget.cli import build_config, build_parser, main
from synget.config import ConfigError


def test_parser_defaults():
    args = build_parser().parse_args([])
    assert args.query == []
    assert args.format is None
    assert args.quality is None
    assert args.output_dir is None
    assert args.doctor is False


def test_parser_options():
    args = build_parser().parse_args(
        [
            "-f",
            "opus",
            "-q",
            "128",
            "-o",
            "/tmp/x",
            "--cookies-from-browser",
            "firefox",
            "lofi",
        ]
    )
    assert args.format == "opus"
    assert args.quality == "128"
    assert args.output_dir == "/tmp/x"
    assert args.cookies_from_browser == "firefox"
    assert args.query == ["lofi"]


def test_parser_rejects_unknown_format():
    with pytest.raises(SystemExit):
        build_parser().parse_args(["--format", "flac"])


def test_version_flag(capsys):
    with pytest.raises(SystemExit) as excinfo:
        main(["--version"])
    assert excinfo.value.code == 0
    assert __version__ in capsys.readouterr().out


def test_help_flag_mentions_options(capsys):
    with pytest.raises(SystemExit) as excinfo:
        main(["--help"])
    assert excinfo.value.code == 0
    out = capsys.readouterr().out
    for expected in ("--doctor", "--output-dir", "--format", "--quality", "--version"):
        assert expected in out


def test_build_config_cli_wins(monkeypatch):
    monkeypatch.setenv("SYNGET_FORMAT", "opus")
    monkeypatch.setenv("SYNGET_QUALITY", "256")
    args = build_parser().parse_args(["-f", "mp3", "-q", "0"])
    config = build_config(args)
    assert config.format == "mp3"
    assert config.quality == "0"


def test_bad_env_config_exits_2(monkeypatch, capsys):
    monkeypatch.setenv("SYNGET_FORMAT", "flac")
    code = main(["https://youtu.be/x"])  # no debe llegar a descargar
    assert code == 2
    err = capsys.readouterr().err
    assert "Error de configuración" in err
    assert "no es admitido" in err


def test_cli_quality_out_of_range_raises():
    args = build_parser().parse_args(["-q", "9999"])
    with pytest.raises(ConfigError, match="fuera de rango"):
        build_config(args)


def test_cli_output_dir_overrides_music_dir(tmp_path):
    args = build_parser().parse_args(["-o", str(tmp_path / "descargas")])
    config = build_config(args)
    assert config.music_dir == tmp_path / "descargas"
