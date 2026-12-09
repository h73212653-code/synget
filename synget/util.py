"""Funciones puras sin dependencias pesadas (fáciles de probar)."""

from __future__ import annotations


def is_url(text: str) -> bool:
    """Determina si ``text`` parece un enlace (no valida que exista)."""
    return text.startswith(("http://", "https://", "www.")) or "youtu.be/" in text


def format_duration(seconds: float | None) -> str:
    """Segundos a ``m:ss`` o ``h:mm:ss``; vacío si no hay duración."""
    if not seconds:
        return ""
    minutes, secs = divmod(int(seconds), 60)
    hours, minutes = divmod(minutes, 60)
    if hours:
        return f"{hours}:{minutes:02d}:{secs:02d}"
    return f"{minutes}:{secs:02d}"
