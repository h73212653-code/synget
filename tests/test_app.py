"""Pruebas de la cola de la TUI con un downloader simulado.

Cubren: deduplicación de enlaces, descargas seriales (de una en una),
cancelar, reintentar y quitar trabajos terminados.
"""

from __future__ import annotations

import threading
from pathlib import Path

from synget.app import JobRow, SyngetApp
from synget.downloader import DownloadCancelled, Progress, SearchResult


class FakeDownloader:
    """Downloader de prueba: sin red, sin yt-dlp, sin YouTube."""

    def __init__(self, tmp_path: Path) -> None:
        self.tmp_path = tmp_path
        self.events: list[str] = []
        self.downloaded: list[str] = []
        self.search_results: list[SearchResult] = []
        self.fail_first_call: dict[str, int] = {}
        self.gates: dict[str, threading.Event] = {}

    def _short(self, url: str) -> str:
        return url.rsplit("/", 1)[-1]

    def search(self, query: str, limit: int = 8) -> list[SearchResult]:
        return self.search_results

    def download(self, url, on_progress, should_cancel=None):
        short = self._short(url)
        self.events.append(f"start:{short}")
        self.downloaded.append(url)
        gate = self.gates.get(url)
        if gate is not None:
            while not gate.is_set():
                if should_cancel and should_cancel():
                    raise DownloadCancelled(url)
                gate.wait(0.01)
        if should_cancel and should_cancel():
            raise DownloadCancelled(url)
        on_progress(Progress("downloading", 50.0, "1 MB/s", "0:02", "Fake"))
        remaining = self.fail_first_call.get(url, 0)
        if remaining > 0:
            self.fail_first_call[url] = remaining - 1
            raise RuntimeError("fallo simulado")
        outdir = self.tmp_path / "musica"
        outdir.mkdir(exist_ok=True)
        path = outdir / f"{short}.mp3"
        path.write_bytes(b"audio")
        self.events.append(f"end:{short}")
        return path


async def settle(pilot, rounds: int = 10) -> None:
    """Da vueltas al loop hasta que los workers terminen."""
    for _ in range(rounds):
        await pilot.pause()


async def test_enqueue_downloads_serially(tmp_path):
    """Las descargas se hacen de una en una (decisión documentada)."""
    fake = FakeDownloader(tmp_path)
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        app._enqueue("https://youtu.be/aaa")
        app._enqueue("https://youtu.be/bbb")
        await settle(pilot)
        assert fake.events == [
            "start:aaa",
            "end:aaa",
            "start:bbb",
            "end:bbb",
        ]
        assert app.jobs[1].status == "done"
        assert app.jobs[2].status == "done"


async def test_duplicate_url_while_queued_is_ignored(tmp_path):
    fake = FakeDownloader(tmp_path)
    gate = threading.Event()
    fake.gates["https://youtu.be/aaa"] = gate
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        assert app._enqueue("https://youtu.be/aaa") is True
        await pilot.pause()
        # sigue downloading (bloqueado en el gate): el duplicado se ignora
        assert app._enqueue("https://youtu.be/aaa") is False
        assert len(app.jobs) == 1
        gate.set()
        await settle(pilot)
        assert app.jobs[1].status == "done"
        # ya terminado: volver a pegarlo sí genera un trabajo nuevo
        assert app._enqueue("https://youtu.be/aaa") is True
        await settle(pilot)
        assert len(app.jobs) == 2


async def test_duplicate_with_spaces_is_same_url(tmp_path):
    fake = FakeDownloader(tmp_path)
    gate = threading.Event()
    fake.gates["https://youtu.be/aaa"] = gate
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        app._enqueue("https://youtu.be/aaa")
        await pilot.pause()
        assert app._enqueue("  https://youtu.be/aaa  ") is False
        gate.set()
        await settle(pilot)


async def test_cancel_active_download(tmp_path):
    fake = FakeDownloader(tmp_path)
    gate = threading.Event()
    fake.gates["https://youtu.be/aaa"] = gate
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        app._enqueue("https://youtu.be/aaa")
        app._enqueue("https://youtu.be/bbb")
        await pilot.pause()
        assert app.jobs[1].status == "downloading"
        app.action_cancel_active()
        gate.set()
        await settle(pilot)
        assert app.jobs[1].status == "cancelled"
        # la cola continúa con el trabajo siguiente
        assert app.jobs[2].status == "done"


async def test_cancel_queued_job_without_active(tmp_path):
    """Ctrl+X sin descarga activa cancela el primer trabajo en cola."""
    fake = FakeDownloader(tmp_path)
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        app._enqueue("https://youtu.be/aaa")
        app._enqueue("https://youtu.be/bbb")
        await settle(pilot)  # ambos terminan (sin gates)
        # devuelve el estado a «bbb en cola, nada activo»
        app.jobs[2].status = "queued"
        app._active = None
        app.action_cancel_active()
        assert app.jobs[2].status == "cancelled"
        # y ya no hay nada que cancelar
        app.action_cancel_active()
        assert app.jobs[2].status == "cancelled"


async def test_retry_failed_job(tmp_path):
    fake = FakeDownloader(tmp_path)
    fake.fail_first_call["https://youtu.be/aaa"] = 1
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        app._enqueue("https://youtu.be/aaa")
        await settle(pilot)
        assert app.jobs[1].status == "error"
        app.action_retry_failed()
        await settle(pilot)
        assert app.jobs[1].status == "done"


async def test_clear_finished_removes_rows(tmp_path):
    fake = FakeDownloader(tmp_path)
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        app._enqueue("https://youtu.be/aaa")
        await settle(pilot)
        assert app.jobs[1].status == "done"
        assert len(list(app.query(JobRow))) == 1
        app.action_clear_finished()
        await pilot.pause()
        assert app.jobs == {}
        assert len(list(app.query(JobRow))) == 0
        # el aviso de "cola vacía" vuelve a aparecer
        assert app.query_one("#empty").styles.display == "block"


async def test_clear_with_nothing_to_clear(tmp_path):
    fake = FakeDownloader(tmp_path)
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        app.action_clear_finished()  # no debe reventar
        await pilot.pause()
        assert app.jobs == {}


async def test_search_error_shows_notice(tmp_path):
    class BrokenSearch(FakeDownloader):
        def search(self, query, limit=8):
            raise RuntimeError("Sign in to confirm you're not a bot")

    fake = BrokenSearch(tmp_path)
    app = SyngetApp(tmp_path / "musica", downloader=fake)
    async with app.run_test() as pilot:
        await pilot.pause()
        app._start_search("lofi")
        await settle(pilot)
        notice = str(app.query_one("#notice").render())
        assert "No pude buscar" in notice
        # el diagnóstico clasifica el error y propone cookies
        assert "cookies" in notice.lower()
