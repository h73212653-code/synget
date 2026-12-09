"""Línea de comandos de SYNGET con argparse.

Prioridad de valores (de menor a mayor): predeterminados < archivo de
configuración < variables SYNGET_* < opciones de la línea de comandos.
"""

from __future__ import annotations

import argparse
import sys

from . import __version__
from .config import SUPPORTED_FORMATS, Config, ConfigError, apply_cli, load_config
from .errors import describe_error
from .util import is_url

EPILOG = """\
ejemplos:
  synget                          abre la interfaz
  synget "lofi hip hop"           abre la interfaz buscando eso
  synget "https://youtu.be/..."   descarga directa, sin interfaz
  synget URL1 URL2 URL3           varias descargas seguidas
  synget -f opus -q 128 URL       descarga en opus a 128 kbps
  synget --doctor                 comprueba tu entorno y la configuración

configuración: $XDG_CONFIG_HOME/synget/config.toml
(o ~/.config/synget/config.toml); orden de prioridad:
predeterminados < archivo < variables SYNGET_* < opciones de esta CLI.
"""


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="synget",
        description="SYNGET · descarga música desde YouTube al terminal.",
        epilog=EPILOG,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "query",
        nargs="*",
        metavar="QUERY|URL",
        help="enlaces a descargar directamente, o texto para buscar en la interfaz",
    )
    parser.add_argument(
        "-f",
        "--format",
        choices=SUPPORTED_FORMATS,
        default=None,
        metavar="FORMAT",
        help=f"formato de audio ({', '.join(SUPPORTED_FORMATS)})",
    )
    parser.add_argument(
        "-q",
        "--quality",
        default=None,
        metavar="KBPS",
        help='calidad en kbps (32-320 para mp3); "0" = máxima calidad',
    )
    parser.add_argument(
        "-o",
        "--output-dir",
        default=None,
        metavar="DIR",
        help="carpeta de destino (ignora music_dir de la configuración)",
    )
    parser.add_argument(
        "--cookies-from-browser",
        default=None,
        metavar="BROWSER",
        help="usa las cookies de tu navegador (firefox, chrome…) si YouTube pide verificación",
    )
    parser.add_argument(
        "--doctor",
        action="store_true",
        help="comprueba Python, ffmpeg, configuración y permisos, y sal",
    )
    parser.add_argument(
        "-V",
        "--version",
        action="version",
        version=f"synget {__version__}",
    )
    return parser


def build_config(args: argparse.Namespace) -> Config:
    """Configuración final: archivo + entorno + opciones CLI, validada."""
    config = load_config()
    return apply_cli(
        config,
        fmt=args.format,
        quality=args.quality,
        output_dir=args.output_dir,
        cookies_from_browser=args.cookies_from_browser,
    )


def _download_cli(urls: list[str], config: Config) -> int:
    # import diferido: esta rama es la única que necesita yt-dlp.
    from .downloader import Downloader

    downloader = Downloader(
        config.music_dir,
        fmt=config.format,
        quality=config.quality,
        cookies_from_browser=config.cookies_from_browser,
    )

    failures = 0
    for index, url in enumerate(urls, 1):
        print(f"[{index}/{len(urls)}] {url}")
        last_percent = -1
        last_status = ""

        def show(progress) -> None:
            nonlocal last_percent, last_status
            if progress.status == "downloading":
                percent = int(progress.percent)
                if percent != last_percent:
                    last_percent = percent
                    last_status = "downloading"
                    tail = "  ".join(
                        part
                        for part in (
                            progress.speed,
                            f"faltan {progress.eta}" if progress.eta else "",
                        )
                        if part
                    )
                    print(f"\r  {percent:3d} %  {tail:<24}", end="", flush=True)
            elif last_status != "processing":
                last_status = "processing"
                print("\r  Procesando…            ", end="", flush=True)

        try:
            path = downloader.download(url, show)
        except KeyboardInterrupt:
            print("\r  Cancelada por el usuario.")
            return 130
        except Exception as exc:  # noqa: BLE001 - se muestra al usuario
            failures += 1
            print(f"\r  ✗ {describe_error(exc)}")
        else:
            print(f"\r  ✓ {path.name}")

    return 1 if failures else 0


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    try:
        if args.doctor:
            from .doctor import run_doctor

            return run_doctor()

        config = build_config(args)
    except ConfigError as exc:
        print(f"Error de configuración: {exc}", file=sys.stderr)
        print(
            "Ejecuta «synget --doctor» para ver la configuración resuelta.",
            file=sys.stderr,
        )
        return 2

    if args.query and all(is_url(arg) for arg in args.query):
        return _download_cli(args.query, config)

    # import diferido: la TUI necesita textual, pero --version/--doctor no.
    from .app import SyngetApp

    app = SyngetApp(
        config.music_dir,
        fmt=config.format,
        quality=config.quality,
        initial_query=" ".join(args.query),
        cookies_from_browser=config.cookies_from_browser,
    )
    app.run()
    return 0
