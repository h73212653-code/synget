"""SYNGET: descarga música de YouTube a tu carpeta, sin salir del terminal."""

from __future__ import annotations

import subprocess
from dataclasses import dataclass, field
from pathlib import Path

from rich.markup import escape
from rich.text import Text
from textual import work
from textual.app import App, ComposeResult
from textual.binding import Binding
from textual.containers import Horizontal, Vertical, VerticalScroll
from textual.events import Key
from textual.message import Message
from textual.widgets import (
    Footer,
    Input,
    Label,
    OptionList,
    ProgressBar,
    Static,
)
from textual.widgets.option_list import Option

from .downloader import DownloadCancelled, Downloader, Progress, SearchResult
from .errors import describe_error
from .util import format_duration, is_url


@dataclass
class Job:
    id: int
    url: str
    title: str
    status: str = "queued"  # queued | downloading | done | error | cancelled
    path: Path | None = None
    error: str = ""
    cancel_requested: bool = field(default=False, repr=False)


class SearchDone(Message):
    def __init__(self, results: list[SearchResult], error: str = "", seq: int = 0) -> None:
        super().__init__()
        self.results = results
        self.error = error
        self.seq = seq


class JobProgress(Message):
    def __init__(self, job_id: int, progress: Progress) -> None:
        super().__init__()
        self.job_id = job_id
        self.progress = progress


class JobDone(Message):
    def __init__(self, job_id: int, path: Path) -> None:
        super().__init__()
        self.job_id = job_id
        self.path = path


class JobFailed(Message):
    def __init__(self, job_id: int, error: str) -> None:
        super().__init__()
        self.job_id = job_id
        self.error = error


class JobCancelled(Message):
    def __init__(self, job_id: int) -> None:
        super().__init__()
        self.job_id = job_id


class JobRow(Vertical):
    """Una descarga: título, barra de progreso y estado."""

    def __init__(self, job_id: int, title: str) -> None:
        super().__init__(id=f"job-{job_id}", classes="job")
        self.job_id = job_id
        self._initial_title = self._clean(title) or "En cola…"

    def compose(self) -> ComposeResult:
        yield Label(self._initial_title, classes="job-title", id=f"title-{self.job_id}")
        yield ProgressBar(
            total=100,
            show_percentage=False,
            show_eta=False,
            id=f"bar-{self.job_id}",
        )
        yield Label("Preparando…", classes="job-status", id=f"status-{self.job_id}")

    @staticmethod
    def _clean(text: str) -> str:
        return " ".join(text.split())

    def set_title(self, title: str) -> None:
        self.query_one(f"#title-{self.job_id}", Label).update(self._clean(title))

    def set_status(self, text: str) -> None:
        self.query_one(f"#status-{self.job_id}", Label).update(self._clean(text))

    def set_progress(self, percent: float) -> None:
        bar = self.query_one(f"#bar-{self.job_id}", ProgressBar)
        bar.update(total=100, progress=max(0.0, min(100.0, percent)))


class SyngetApp(App):
    CSS_PATH = "styles.tcss"
    TITLE = "SYNGET"

    BINDINGS = [
        Binding("ctrl+q", "quit", "Salir"),
        Binding("ctrl+o", "open_folder", "Carpeta"),
        Binding("ctrl+l", "focus_input", "Enlace", show=False),
        Binding("escape", "dismiss", "Limpiar", show=False),
        Binding("ctrl+x", "cancel_active", "Cancelar", show=False),
        Binding("ctrl+r", "retry_failed", "Reintentar", show=False),
        Binding("ctrl+w", "clear_finished", "Limpiar cola", show=False),
    ]

    def __init__(
        self,
        music_dir: Path,
        fmt: str = "mp3",
        quality: str = "192",
        initial_query: str = "",
        cookies_from_browser: str = "",
        downloader: Downloader | None = None,
    ) -> None:
        super().__init__()
        self.music_dir = music_dir
        self.downloader = downloader or Downloader(
            music_dir,
            fmt=fmt,
            quality=quality,
            cookies_from_browser=cookies_from_browser,
        )
        self.initial_query = initial_query
        self.jobs: dict[int, Job] = {}
        self._next_id = 1
        self._active: int | None = None
        self._search_seq = 0

    # ---------------------------------------------------------------- interfaz

    def compose(self) -> ComposeResult:
        with Horizontal(id="banner"):
            yield Static(
                "[b #67e8f9]SYNGET[/] [#64748b]· descarga rápida[/]", id="banner-title"
            )
            yield Static(escape(self._short_dir()), id="banner-path")
        yield Input(
            placeholder="Pega un enlace de YouTube o escribe para buscar…",
            id="query",
        )
        yield Static("", id="notice")
        yield OptionList(id="results")
        with VerticalScroll(id="queue"):
            yield Static(
                "Aún no hay descargas.\nPega un enlace y pulsa Enter.",
                id="empty",
            )
        yield Footer()

    def on_mount(self) -> None:
        self.query_one("#query", Input).focus()
        if self.initial_query:
            self._start_search(self.initial_query)
        else:
            self._notice("Pega un enlace y pulsa Enter, o escribe para buscar en YouTube.")

    def _short_dir(self) -> str:
        text = str(self.music_dir)
        home = str(Path.home())
        return text.replace(home, "~", 1)

    def _notice(self, text: str) -> None:
        self.query_one("#notice", Static).update(text)

    # ----------------------------------------------------------------- entrada

    def on_input_submitted(self, event: Input.Submitted) -> None:
        value = event.value.strip()
        if not value:
            return
        event.input.value = ""
        parts = value.split()
        if parts and all(is_url(part) for part in parts):
            added = sum(1 for url in parts if self._enqueue(url))
            skipped = len(parts) - added
            message = f"{added} enlace(s) añadido(s) a la cola."
            if skipped:
                message += f" {skipped} duplicado(s) ignorado(s)."
            self._notice(message)
            return
        if is_url(value):
            self._enqueue(value)
            return
        self._start_search(value)

    def on_key(self, event: Key) -> None:
        """Si escribes con la lista de resultados enfocada, vuelve al buscador."""
        if not event.is_printable or not event.character:
            return
        if not isinstance(self.focused, OptionList):
            return
        query = self.query_one("#query", Input)
        self._hide_results()
        query.focus()
        query.insert_text_at_cursor(event.character)
        event.stop()

    def _start_search(self, query: str) -> None:
        self._hide_results()
        self._notice(f"Buscando «{escape(query)}»…")
        self._search_seq += 1
        self._search_worker(query, self._search_seq)

    @work(thread=True, exclusive=True, group="search")
    def _search_worker(self, query: str, seq: int) -> None:
        try:
            results = self.downloader.search(query)
        except Exception as exc:  # noqa: BLE001 - se muestra al usuario
            self.post_message(SearchDone([], describe_error(exc), seq))
            return
        self.post_message(SearchDone(results, "", seq))

    def on_search_done(self, message: SearchDone) -> None:
        if message.seq != self._search_seq:
            return
        results = self.query_one("#results", OptionList)
        results.clear_options()
        if message.error:
            self._notice(f"[#f87171]No pude buscar:[/] {escape(message.error)}")
            return
        if not message.results:
            self._notice("[#f59e0b]Sin resultados.[/] Prueba con otras palabras.")
            return
        for item in message.results:
            meta = " · ".join(
                part for part in (format_duration(item.duration), item.uploader) if part
            )
            prompt = Text(item.title)
            if meta:
                prompt.append(f"\n   {meta}", style="#64748b")
            results.add_option(Option(prompt, id=item.url))
        results.styles.display = "block"
        results.highlighted = 0
        results.focus()
        self._notice(f"{len(message.results)} resultados · Enter para descargar.")

    def on_option_list_option_selected(self, event: OptionList.OptionSelected) -> None:
        title = event.option.prompt.plain.splitlines()[0] if event.option.prompt else ""
        if event.option.id:
            self._enqueue(event.option.id, title)
        self._hide_results()
        self.query_one("#query", Input).focus()

    def _hide_results(self) -> None:
        self.query_one("#results", OptionList).styles.display = "none"

    # ------------------------------------------------------------------- cola
    # Decisión intencional: la cola descarga SIEMPRE de una en una.
    # Es más simple, más fiable y más amable con YouTube y con el disco;
    # además, con una sola activa el progreso se lee mejor. Paralelizar
    # complicaría cancelaciones, reintentos y el orden de los archivos.

    def _enqueue(self, url: str, title: str = "") -> bool:
        """Añade un trabajo a la cola; devuelve False si es duplicado."""
        url = url.strip()
        if not url:
            return False
        for job in self.jobs.values():
            if job.url == url and job.status in ("queued", "downloading"):
                self._notice("[#f59e0b]Ese enlace ya está en la cola; lo ignoro.[/]")
                return False
        job = Job(self._next_id, url, title or url)
        self._next_id += 1
        self.jobs[job.id] = job
        self.query_one("#empty", Static).styles.display = "none"
        queue = self.query_one("#queue", VerticalScroll)
        queue.mount(JobRow(job.id, job.title))
        self.call_after_refresh(queue.scroll_end, animate=False)
        self._notice(f"En cola: {escape(job.title)}")
        self._start_next()
        return True

    def _start_next(self) -> None:
        if self._active is not None:
            return
        for job in self.jobs.values():
            if job.status == "queued":
                job.status = "downloading"
                self._active = job.id
                self._download_worker(job.id)
                return
        if self.jobs:
            self._notice(
                f"[#34d399]Terminado.[/] {len(self.jobs)} descarga(s) en "
                f"{escape(self._short_dir())}"
            )

    @work(thread=True, group="downloads")
    def _download_worker(self, job_id: int) -> None:
        job = self.jobs[job_id]
        try:
            path = self.downloader.download(
                job.url,
                lambda progress: self.post_message(JobProgress(job_id, progress)),
                should_cancel=lambda: job.cancel_requested,
            )
        except DownloadCancelled:
            self.post_message(JobCancelled(job_id))
        except Exception as exc:  # noqa: BLE001 - se muestra al usuario
            self.post_message(JobFailed(job_id, describe_error(exc)))
        else:
            self.post_message(JobDone(job_id, path))

    def on_job_progress(self, message: JobProgress) -> None:
        job = self.jobs.get(message.job_id)
        row = self.query_one(f"#job-{message.job_id}", JobRow)
        progress = message.progress
        if progress.title and job is not None and job.title != progress.title:
            job.title = progress.title
            row.set_title(progress.title)
        if progress.status == "downloading":
            row.set_progress(progress.percent)
            details = [f"{progress.percent:4.0f} %"]
            if progress.speed:
                details.append(progress.speed)
            if progress.eta:
                details.append(f"faltan {progress.eta}")
            row.set_status("  ·  ".join(details))
            row.add_class("active")
        else:
            row.set_progress(100)
            row.set_status("Convirtiendo y añadiendo carátula…")

    def on_job_done(self, message: JobDone) -> None:
        job = self.jobs[message.job_id]
        job.status = "done"
        job.path = message.path
        row = self.query_one(f"#job-{message.job_id}", JobRow)
        row.remove_class("active")
        row.add_class("done")
        row.set_progress(100)
        row.set_status(f"✓ {message.path.name}")
        self._active = None
        self._start_next()

    def on_job_failed(self, message: JobFailed) -> None:
        job = self.jobs[message.job_id]
        job.status = "error"
        job.error = message.error
        row = self.query_one(f"#job-{message.job_id}", JobRow)
        row.remove_class("active")
        row.add_class("error")
        row.set_status(f"✗ {message.error}")
        self._active = None
        self._start_next()

    def on_job_cancelled(self, message: JobCancelled) -> None:
        job = self.jobs.get(message.job_id)
        if job is None or job.status != "downloading":
            return
        job.status = "cancelled"
        job.cancel_requested = False
        row = self.query_one(f"#job-{message.job_id}", JobRow)
        row.remove_class("active")
        row.add_class("error")
        row.set_status("✗ Cancelada")
        self._notice("Descarga cancelada.")
        self._active = None
        self._start_next()

    # ---------------------------------------------------------------- acciones

    def action_focus_input(self) -> None:
        self.query_one("#query", Input).focus()

    def action_dismiss(self) -> None:
        self._hide_results()
        query = self.query_one("#query", Input)
        query.value = ""
        query.focus()
        self._notice("")

    def action_open_folder(self) -> None:
        try:
            subprocess.Popen(
                ["xdg-open", str(self.music_dir)],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        except OSError as exc:
            self._notice(f"[#f87171]No pude abrir la carpeta:[/] {escape(str(exc))}")

    def action_cancel_active(self) -> None:
        """Ctrl+X: cancela la descarga activa o el primer trabajo en cola."""
        if self._active is not None:
            job = self.jobs.get(self._active)
            if job is not None:
                job.cancel_requested = True
                self._notice("Cancelando la descarga activa…")
                return
        for job in self.jobs.values():
            if job.status == "queued":
                job.status = "cancelled"
                row = self.query_one(f"#job-{job.id}", JobRow)
                row.add_class("error")
                row.set_status("✗ Cancelada (no llegó a empezar)")
                self._notice("Trabajo en cola cancelado.")
                return
        self._notice("No hay ninguna descarga que cancelar.")

    def action_retry_failed(self) -> None:
        """Ctrl+R: vuelve a encolar los trabajos fallados o cancelados."""
        retried = 0
        for job in self.jobs.values():
            if job.status in ("error", "cancelled"):
                job.status = "queued"
                job.error = ""
                job.cancel_requested = False
                row = self.query_one(f"#job-{job.id}", JobRow)
                row.remove_class("error")
                row.set_progress(0)
                row.set_status("En cola…")
                retried += 1
        if retried:
            self._notice(f"{retried} trabajo(s) puesto(s) de nuevo en cola.")
            self._start_next()
        else:
            self._notice("No hay trabajos fallados que reintentar.")

    def action_clear_finished(self) -> None:
        """Ctrl+W: quita de la cola los trabajos ya terminados."""
        removed = 0
        for job_id in list(self.jobs):
            job = self.jobs[job_id]
            if job.status in ("done", "error", "cancelled"):
                self.query_one(f"#job-{job_id}", JobRow).remove()
                del self.jobs[job_id]
                removed += 1
        if removed:
            self._notice(f"{removed} trabajo(s) quitado(s) de la cola.")
        else:
            self._notice("No hay trabajos terminados que quitar.")
        if not self.jobs:
            self.query_one("#empty", Static).styles.display = "block"
