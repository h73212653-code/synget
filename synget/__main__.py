"""Punto de entrada: ``synget`` abre la TUI, descarga enlaces o diagnostica."""

from __future__ import annotations

from .cli import main

if __name__ == "__main__":
    raise SystemExit(main())
