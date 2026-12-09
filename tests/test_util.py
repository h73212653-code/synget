"""Pruebas de la detección de enlaces y formateo de duraciones."""

from __future__ import annotations

import pytest

from synget.util import format_duration, is_url


@pytest.mark.parametrize(
    "text",
    [
        "https://www.youtube.com/watch?v=abc",
        "http://youtu.be/abc",
        "www.youtube.com/watch?v=abc",
        "youtu.be/abc123",
        "mira esto: youtu.be/abc123",  # contiene youtu.be/
        "https://ejemplo.com/lofi",  # cualquier http(s) cuenta como enlace
    ],
)
def test_is_url_true(text):
    assert is_url(text)


@pytest.mark.parametrize(
    "text",
    [
        "",
        "lofi hip hop",
        "youtube.com/watch?v=x",  # sin esquema y sin youtu.be/
        "ftp://ejemplo.com/cancion",
        "coquette slowed reverb",
    ],
)
def test_is_url_false(text):
    assert not is_url(text)


def test_format_duration():
    assert format_duration(None) == ""
    assert format_duration(0) == ""
    assert format_duration(59) == "0:59"
    assert format_duration(60) == "1:00"
    assert format_duration(125) == "2:05"
    assert format_duration(3600) == "1:00:00"
    assert format_duration(3665) == "1:01:05"
