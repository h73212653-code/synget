"""Pruebas del diagnóstico de errores (red, ffmpeg, cookies, permisos…)."""

from __future__ import annotations

import errno
import urllib.error

import yt_dlp.utils

from synget.errors import (
    ErrorKind,
    classify_error,
    clean_error,
    describe_error,
    diagnose,
)


def download_error(message: str, cause: BaseException | None = None):
    exc = yt_dlp.utils.DownloadError(message)
    if cause is not None:
        exc.__cause__ = cause
    return exc


def test_cookies_verification():
    exc = download_error("ERROR: Sign in to confirm you're not a bot")
    assert classify_error(exc) is ErrorKind.COOKIES
    assert "cookies" in describe_error(exc).lower()


def test_network_urllib():
    cause = urllib.error.URLError("getaddrinfo failed")
    exc = download_error("Unable to download webpage", cause=cause)
    assert classify_error(exc) is ErrorKind.NETWORK


def test_network_timeout():
    exc = download_error("ERROR: timed out")
    assert classify_error(exc) is ErrorKind.NETWORK
    assert classify_error(TimeoutError()) is ErrorKind.NETWORK


def test_missing_ffmpeg_dependency():
    exc = download_error("ERROR: ffmpeg not found. Please install ffmpeg")
    assert classify_error(exc) is ErrorKind.DEPENDENCY
    assert "ffmpeg" in describe_error(exc)


def test_ffmpeg_conversion_failure():
    exc = yt_dlp.utils.PostProcessingError("PostProcessing failed: Conversion failed")
    assert classify_error(exc) is ErrorKind.FFMPEG


def test_extractor_error_postprocessing():
    exc = yt_dlp.utils.ExtractorError("PostProcessing: Unable to extract audio")
    assert classify_error(exc) is ErrorKind.FFMPEG


def test_permission_error():
    exc = PermissionError(13, "Permission denied", "/home/user/Musica")
    assert classify_error(exc) is ErrorKind.PERMISSIONS
    assert "permiso" in describe_error(exc)


def test_readonly_filesystem():
    exc = OSError(errno.EROFS, "Read-only file system")
    assert classify_error(exc) is ErrorKind.PERMISSIONS


def test_download_error_with_exc_info():
    real = urllib.error.URLError("Connection reset by peer")
    exc = download_error("Unable to download JSON metadata")
    exc.exc_info = (type(real), real, None)
    assert classify_error(exc) is ErrorKind.NETWORK


def test_unknown_error():
    assert classify_error(RuntimeError("algo raro")) is ErrorKind.UNKNOWN


def test_clean_error_strips_prefix_and_lines():
    exc = RuntimeError("ERROR: la primera línea\nla segunda")
    assert clean_error(exc) == "la primera línea"
    assert clean_error(RuntimeError("")) == "error desconocido"


def test_describe_error_includes_hint():
    exc = download_error("ERROR: Sign in to confirm you're not a bot")
    text = describe_error(exc)
    assert "Sign in to confirm" in text
    assert "cookies" in text.lower()


def test_diagnose_unknown_has_no_hint():
    diagnosis = diagnose(RuntimeError("algo raro"))
    assert diagnosis.kind is ErrorKind.UNKNOWN
    assert diagnosis.hint == ""
