"""Fixtures compartidas: cada prueba vive en un entorno aislado."""

from __future__ import annotations

import pytest

SYNGET_ENV_VARS = (
    "SYNGET_MUSIC_DIR",
    "SYNGET_FORMAT",
    "SYNGET_QUALITY",
    "SYNGET_COOKIES_FROM_BROWSER",
)


@pytest.fixture(autouse=True)
def isolate_env(tmp_path, monkeypatch):
    """Ninguna prueba debe leer la configuración ni el entorno reales."""
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "xdg"))
    for var in SYNGET_ENV_VARS:
        monkeypatch.delenv(var, raising=False)
