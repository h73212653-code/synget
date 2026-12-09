"""Diagnóstico de errores: clasifica fallos y propone soluciones.

La idea es que un mensaje como «no pude descargar» nunca aparezca solo: se
distingue si el problema es de red, una dependencia ausente (ffmpeg), las
cookies/verificación de YouTube, la conversión con FFmpeg o los permisos del
sistema de archivos.
"""

from __future__ import annotations

import errno
from dataclasses import dataclass
from enum import Enum

# Cadenas que indican verificación/cookies de YouTube.
_COOKIE_MARKERS = (
    "sign in to confirm",
    "cookies must be provided",
    "cookies are needed",
    "login to youtube",
    "account specific",
)

# Errores de red (con o sin cadena de causas de yt-dlp).
_NETWORK_MARKERS = (
    "unable to download",
    "urlopen error",
    "getaddrinfo failed",
    "name or service not known",
    "temporary failure in name resolution",
    "network is unreachable",
    "connection reset",
    "connection refused",
    "connection aborted",
    "timed out",
    "ssl:",
    "no route to host",
)

# ffmpeg/ffprobe ausente o dañado.
_DEPENDENCY_MARKERS = (
    "ffmpeg not found",
    "ffprobe not found",
    "install ffmpeg",
    "ffmpeg is not installed",
    "no such file or directory: 'ffmpeg",
    "executable ffmpeg",
)

# La conversión/postprocesado con FFmpeg falló.
_FFMPEG_MARKERS = (
    "post-processing",
    "postprocessing",
    "postprocessor",
    "ffmpeg failed",
    "ffmpeg error",
    "conversion",
    "ffmpegextractaudio",
    "embedthumbnail",
)


class ErrorKind(Enum):
    """Categoría de un fallo, para poder mostrar pistas útiles."""

    NETWORK = "red"
    DEPENDENCY = "dependencia ausente"
    COOKIES = "verificación de YouTube"
    FFMPEG = "conversión con FFmpeg"
    PERMISSIONS = "permisos"
    UNKNOWN = "desconocido"


@dataclass
class Diagnosis:
    kind: ErrorKind
    message: str  # primera línea del error original, limpia
    hint: str = ""  # pista concreta para resolverlo


_HINTS = {
    ErrorKind.NETWORK: (
        "revisa tu conexión o vuelve a intentarlo más tarde; "
        "YouTube puede estar bloqueando tu IP temporalmente"
    ),
    ErrorKind.DEPENDENCY: (
        "falta ffmpeg o está dañado; instálalo (Arch: sudo pacman -S ffmpeg, "
        "Debian: sudo apt install ffmpeg, Fedora: sudo dnf install ffmpeg)"
    ),
    ErrorKind.COOKIES: (
        'YouTube pide verificación; pon cookies_from_browser = "firefox" '
        "(o tu navegador) en la configuración y actualiza yt-dlp"
    ),
    ErrorKind.FFMPEG: (
        "la conversión con FFmpeg falló; comprueba que ffmpeg funciona "
        "(ffmpeg -version) y que el archivo de origen no esté dañado"
    ),
    ErrorKind.PERMISSIONS: (
        "sin permisos de escritura; revisa la propiedad de la carpeta de "
        "destino (chmod/chown) o cambia music_dir"
    ),
}


def clean_error(exc: BaseException) -> str:
    """Devuelve la primera línea del error, sin prefijos ruidosos."""
    text = str(exc).strip()
    for prefix in ("ERROR: ", "Error: "):
        if text.startswith(prefix):
            text = text[len(prefix) :]
    text = text.splitlines()[0] if text else "error desconocido"
    return text[:160]


def _walk_causes(exc: BaseException):
    """Recorre la cadena ``__cause__``/``__context__`` del error."""
    seen: set[int] = set()
    current: BaseException | None = exc
    while current is not None and id(current) not in seen:
        seen.add(id(current))
        yield current
        current = current.__cause__ or current.__context__


def classify_error(exc: BaseException) -> ErrorKind:
    """Clasifica una excepción en una :class:`ErrorKind`."""
    if isinstance(exc, PermissionError):
        return ErrorKind.PERMISSIONS
    if isinstance(exc, (TimeoutError, ConnectionError)):
        return ErrorKind.NETWORK

    try:  # import opcional: yt-dlp siempre está presente, pero no fallamos
        import yt_dlp.utils
    except ImportError:  # pragma: no cover - yt-dlp es un requisito
        yt_dlp = None

    if yt_dlp is not None:
        utils = yt_dlp.utils
        # Nombres que existen según la versión de yt-dlp instalada.
        exception_types = tuple(
            exc_type
            for exc_type in (
                getattr(utils, name, None)
                for name in (
                    "DownloadError",
                    "ExtractorError",
                    "PostProcessingError",
                    "ExtractAudioError",
                )
            )
            if isinstance(exc_type, type)
        )
        if isinstance(exc, exception_types):
            # yt-dlp guarda el error real en exc_info[1] o en la causa.
            cause = exc
            exc_info = getattr(exc, "exc_info", None)
            if exc_info:
                cause = exc_info[1] if exc_info[1] is not None else exc
            text = " ".join(str(item).lower() for item in _walk_causes(cause))
            if any(marker in text for marker in _COOKIE_MARKERS):
                return ErrorKind.COOKIES
            if isinstance(cause, (PermissionError, ConnectionError, TimeoutError)):
                return classify_error(cause)
            if any(marker in text for marker in _DEPENDENCY_MARKERS):
                return ErrorKind.DEPENDENCY
            if any(marker in text for marker in _NETWORK_MARKERS):
                return ErrorKind.NETWORK
            if any(marker in text for marker in _FFMPEG_MARKERS):
                return ErrorKind.FFMPEG
            return ErrorKind.UNKNOWN

    # Cualquier otra excepción del sistema.
    text = " ".join(str(item).lower() for item in _walk_causes(exc))
    if isinstance(exc, OSError) and getattr(exc, "errno", None) in (
        errno.EACCES,
        errno.EPERM,
        errno.EROFS,
    ):
        return ErrorKind.PERMISSIONS
    if "permission denied" in text or "read-only file system" in text:
        return ErrorKind.PERMISSIONS
    if any(marker in text for marker in _COOKIE_MARKERS):
        return ErrorKind.COOKIES
    if any(marker in text for marker in _DEPENDENCY_MARKERS):
        return ErrorKind.DEPENDENCY
    if isinstance(exc, (ConnectionError, TimeoutError)) or any(
        marker in text for marker in _NETWORK_MARKERS
    ):
        return ErrorKind.NETWORK
    return ErrorKind.UNKNOWN


def diagnose(exc: BaseException) -> Diagnosis:
    """Combina el mensaje limpio del error con su categoría y una pista."""
    kind = classify_error(exc)
    message = clean_error(exc)
    return Diagnosis(kind=kind, message=message, hint=_HINTS.get(kind, ""))


def describe_error(exc: BaseException) -> str:
    """Mensaje final para mostrar al usuario: error + pista opcional."""
    diagnosis = diagnose(exc)
    if diagnosis.hint:
        return f"{diagnosis.message} · {diagnosis.hint}"
    return diagnosis.message


__all__ = [
    "Diagnosis",
    "ErrorKind",
    "classify_error",
    "clean_error",
    "describe_error",
    "diagnose",
]
