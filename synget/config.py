"""Carga y validación de la configuración de SYNGET.

Orden de prioridad (de menor a mayor):

1. Valores predeterminados de este módulo.
2. Archivo de configuración ``$XDG_CONFIG_HOME/synget/config.toml``
   (o ``~/.config/synget/config.toml`` si no se define XDG_CONFIG_HOME).
3. Variables de entorno ``SYNGET_*``.
4. Opciones de la línea de comandos (``--format``, ``--quality``, …).
"""

from __future__ import annotations

import os
import tomllib
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from pathlib import Path

SUPPORTED_FORMATS = ("mp3", "m4a", "opus")
DEFAULT_MUSIC_DIR = "~/Musica"
DEFAULT_FORMAT = "mp3"
DEFAULT_QUALITY = "192"
DEFAULT_COOKIES_FROM_BROWSER = ""

# Límites razonables por formato para ``quality`` (kbps). "0" siempre vale:
# significa «la mejor calidad posible» (VBR en mp3).
_QUALITY_LIMITS = {
    "mp3": (32, 320),
    "m4a": (32, 320),
    "opus": (32, 512),
}


class ConfigError(Exception):
    """La configuración contiene un valor inválido."""


@dataclass
class Config:
    """Configuración ya validada de SYNGET."""

    music_dir: Path
    format: str = DEFAULT_FORMAT
    quality: str = DEFAULT_QUALITY
    cookies_from_browser: str = DEFAULT_COOKIES_FROM_BROWSER
    config_file: Path | None = None


def config_path() -> Path:
    """Ruta del archivo de configuración, respetando XDG_CONFIG_HOME."""
    base = os.environ.get("XDG_CONFIG_HOME", "").strip()
    root = Path(base).expanduser() if base else Path.home() / ".config"
    return root / "synget" / "config.toml"


def _defaults() -> dict:
    return {
        "music_dir": DEFAULT_MUSIC_DIR,
        "format": DEFAULT_FORMAT,
        "quality": DEFAULT_QUALITY,
        "cookies_from_browser": DEFAULT_COOKIES_FROM_BROWSER,
    }


def _read_file(path: Path) -> dict:
    try:
        with path.open("rb") as handle:
            data = tomllib.load(handle)
    except tomllib.TOMLDecodeError as exc:
        raise ConfigError(
            f"{path}: el archivo de configuración no es TOML válido ({exc})"
        ) from exc
    except OSError as exc:
        raise ConfigError(f"{path}: no se pudo leer ({exc.strerror or exc})") from exc
    if not isinstance(data, dict):
        raise ConfigError(f"{path}: la raíz del archivo debe ser una tabla TOML")
    return data


def validate_format(value: object) -> str:
    if not isinstance(value, str):
        raise ConfigError(f"format debe ser un texto, se recibió {value!r}")
    text = value.strip().lower()
    if text not in SUPPORTED_FORMATS:
        options = ", ".join(SUPPORTED_FORMATS)
        raise ConfigError(f"format {value!r} no es admitido; usa uno de: {options}")
    return text


def validate_quality(fmt: str, value: object) -> str:
    if not isinstance(value, (str, int)):
        raise ConfigError(f"quality debe ser un texto o número, se recibió {value!r}")
    text = str(value).strip()
    if not text:
        raise ConfigError('quality no puede estar vacío; usa p. ej. "192" o "0"')
    try:
        quality = int(text)
    except ValueError:
        raise ConfigError(
            f'quality {value!r} no es un número; usa p. ej. "192" o "0" (mejor calidad)'
        ) from None
    if quality == 0:
        return "0"
    low, high = _QUALITY_LIMITS.get(fmt, (32, 512))
    if not low <= quality <= high:
        raise ConfigError(
            f"quality {quality} fuera de rango para format {fmt!r}; "
            f'usa entre {low} y {high}, o "0" para la mejor calidad'
        )
    return str(quality)


def validate_music_dir(value: object) -> Path:
    if not isinstance(value, str) or not value.strip():
        raise ConfigError('music_dir no puede estar vacío; usa p. ej. "~/Musica"')
    path = Path(value.strip()).expanduser()
    if path.exists() and not path.is_dir():
        raise ConfigError(f"music_dir {path} existe pero no es una carpeta")
    return path


def validate(data: dict, *, origin: str = "configuración") -> Config:
    """Valida un diccionario completo y devuelve una :class:`Config`."""
    music_dir = validate_music_dir(data.get("music_dir"))
    fmt = validate_format(data.get("format"))
    quality = validate_quality(fmt, data.get("quality"))
    cookies = data.get("cookies_from_browser", DEFAULT_COOKIES_FROM_BROWSER)
    if not isinstance(cookies, str):
        raise ConfigError(
            f"{origin}: cookies_from_browser debe ser un texto, se recibió {cookies!r}"
        )
    return Config(
        music_dir=music_dir,
        format=fmt,
        quality=quality,
        cookies_from_browser=cookies.strip(),
    )


def load_config(
    path: Path | None = None,
    *,
    env: Mapping[str, str] | None = None,
    on_warning: Callable[[str], None] | None = None,
) -> Config:
    """Carga la configuración con la prioridad documentada al inicio.

    ``path`` permite probar con un archivo concreto; ``env`` permite inyectar
    variables de entorno en las pruebas. Si algo es inválido se lanza
    :class:`ConfigError` con un mensaje claro.
    """
    if env is None:
        env = os.environ
    if path is None:
        path = config_path()

    data = _defaults()
    config_file: Path | None = None
    if path.exists():
        config_file = path
        file_data = _read_file(path)
        known = set(_defaults())
        for key in file_data:
            if key not in known and on_warning:
                on_warning(
                    f"{path}: clave desconocida «{key}» ignorada "
                    f"(válidas: {', '.join(sorted(known))})"
                )
        data.update({key: value for key, value in file_data.items() if key in known})

    # Variables de entorno (SYNGET_*).
    env_map = {
        "SYNGET_MUSIC_DIR": "music_dir",
        "SYNGET_FORMAT": "format",
        "SYNGET_QUALITY": "quality",
        "SYNGET_COOKIES_FROM_BROWSER": "cookies_from_browser",
    }
    for var, key in env_map.items():
        value = env.get(var, "").strip()
        if value:
            data[key] = value

    config = validate(data)
    config.config_file = config_file
    return config


def apply_cli(
    config: Config,
    *,
    fmt: str | None = None,
    quality: str | None = None,
    output_dir: str | None = None,
    cookies_from_browser: str | None = None,
) -> Config:
    """Devuelve una copia de ``config`` con las opciones CLI aplicadas."""
    data = {
        "music_dir": str(config.music_dir),
        "format": config.format,
        "quality": config.quality,
        "cookies_from_browser": config.cookies_from_browser,
    }
    if output_dir:
        data["music_dir"] = output_dir
    if fmt is not None:
        data["format"] = fmt
    if quality is not None:
        data["quality"] = quality
    if cookies_from_browser is not None:
        data["cookies_from_browser"] = cookies_from_browser
    merged = validate(data)
    merged.config_file = config.config_file
    return merged
