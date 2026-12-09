"""Pruebas del downloader con yt-dlp simulado: nada toca YouTube."""

from __future__ import annotations

from types import SimpleNamespace

import pytest

import synget.downloader as downloader_module
from synget.downloader import DownloadCancelled, Downloader, Progress


class FakeYoutubeDL:
    """Sustituye a yt_dlp.YoutubeDL y devuelve datos configurables."""

    instances: list[FakeYoutubeDL] = []

    def __init__(self, options: dict) -> None:
        self.options = options
        self.search_url = ""
        self.download_url = ""
        type(self).instances.append(self)

    def __enter__(self):
        return self

    def __exit__(self, *args):
        return False

    def extract_info(self, url, download=False):
        if download:
            self.download_url = url
            return self.download_info
        self.search_url = url
        return self.search_info

    def prepare_filename(self, info):
        return self.final_path


@pytest.fixture(autouse=True)
def reset_instances():
    FakeYoutubeDL.instances = []
    yield
    FakeYoutubeDL.instances = []


@pytest.fixture
def patch_ytdlp(monkeypatch):
    """Sustituye yt_dlp por un módulo falso que expone FakeYoutubeDL."""
    monkeypatch.setattr(
        downloader_module,
        "yt_dlp",
        SimpleNamespace(YoutubeDL=FakeYoutubeDL),
    )
    return FakeYoutubeDL


def set_download_defaults(fake, tmp_path, name="Cancion"):
    """Configura el fake para una descarga normal y crea el archivo final."""
    outdir = tmp_path / "musica"
    fake.download_info = {"id": "vid", "title": name}
    fake.final_path = outdir / f"{name}.m4a"
    outdir.mkdir(parents=True, exist_ok=True)
    (outdir / f"{name}.mp3").write_bytes(b"audio")
    return Downloader(outdir, fmt="mp3", quality="192"), outdir


# ------------------------------------------------------------------- búsqueda


def test_search_parses_entries(patch_ytdlp, tmp_path):
    patch_ytdlp.search_info = {
        "entries": [
            {"id": "abc123", "title": "Canción", "duration": 205.0, "uploader": "Artista"},
            {"title": "Sin id ni url"},  # se descarta
            {"url": "https://otro.ejemplo/v", "title": "Con url"},
            None,  # se descarta
        ]
    }
    results = Downloader(tmp_path).search("lofi", limit=5)

    fake = patch_ytdlp.instances[0]
    assert fake.search_url == "ytsearch5:lofi"
    assert [item.title for item in results] == ["Canción", "Con url"]
    # el id se convierte en URL de YouTube
    assert results[0].url == "https://www.youtube.com/watch?v=abc123"
    assert results[0].duration == 205.0
    assert results[0].uploader == "Artista"


def test_search_no_entries(patch_ytdlp, tmp_path):
    patch_ytdlp.search_info = {"entries": []}
    assert Downloader(tmp_path).search("nada") == []


def test_search_error_propagates(patch_ytdlp, tmp_path, monkeypatch):
    def boom(self, url, download=False):
        raise RuntimeError("yt-dlp cayó")

    monkeypatch.setattr(FakeYoutubeDL, "extract_info", boom)
    with pytest.raises(RuntimeError, match="yt-dlp cayó"):
        Downloader(tmp_path).search("x")


# ----------------------------------------------------------------- descarga


def test_download_returns_file_and_records_url(patch_ytdlp, tmp_path):
    dl, outdir = set_download_defaults(patch_ytdlp, tmp_path)
    path = dl.download("https://youtu.be/x", lambda p: None)

    assert path == outdir / "Cancion.mp3"
    fake = patch_ytdlp.instances[0]
    assert fake.download_url == "https://youtu.be/x"
    assert any(callable(h) for h in fake.options["progress_hooks"])


def test_download_hook_emits_progress(patch_ytdlp, tmp_path, monkeypatch):
    dl, outdir = set_download_defaults(patch_ytdlp, tmp_path)
    events: list[Progress] = []

    def fake_extract(self, url, download=False):
        hook = self.options["progress_hooks"][0]
        hook(
            {
                "status": "downloading",
                "downloaded_bytes": 50,
                "total_bytes": 100,
                "speed": 1024 * 1024,
                "eta": 7,
                "info_dict": {"title": "Cancion"},
            }
        )
        return self.download_info

    monkeypatch.setattr(FakeYoutubeDL, "extract_info", fake_extract)
    dl.download("https://youtu.be/x", events.append)

    assert len(events) == 1
    progress = events[0]
    assert progress.status == "downloading"
    assert progress.percent == pytest.approx(50.0)
    assert progress.speed == "1.0 MB/s"
    assert progress.eta == "0:07"
    assert progress.title == "Cancion"


def test_download_cancellation_via_hook(patch_ytdlp, tmp_path, monkeypatch):
    dl, _ = set_download_defaults(patch_ytdlp, tmp_path)

    def fake_extract(self, url, download=False):
        hook = self.options["progress_hooks"][0]
        hook({"status": "downloading", "info_dict": {"title": "X"}})
        return self.download_info

    monkeypatch.setattr(FakeYoutubeDL, "extract_info", fake_extract)
    with pytest.raises(DownloadCancelled):
        dl.download("https://youtu.be/x", lambda p: None, should_cancel=lambda: True)


def test_download_missing_file_raises(patch_ytdlp, tmp_path):
    dl, outdir = set_download_defaults(patch_ytdlp, tmp_path)
    (outdir / "Cancion.mp3").unlink()
    with pytest.raises(RuntimeError, match="no encuentro el archivo"):
        dl.download("https://youtu.be/x", lambda p: None)


def test_download_existing_file_is_not_downloaded_again(patch_ytdlp, tmp_path):
    """Decisión documentada: si el archivo ya existe, se salta la descarga."""
    dl, outdir = set_download_defaults(patch_ytdlp, tmp_path)
    final = outdir / "Cancion.mp3"

    path = dl.download("https://youtu.be/x", lambda p: None)

    assert path == final
    assert patch_ytdlp.instances[0].options["overwrites"] is False


def test_cookies_option_passed(patch_ytdlp, tmp_path):
    dl, outdir = set_download_defaults(patch_ytdlp, tmp_path)
    dl.cookies_from_browser = "firefox"
    dl.download("https://youtu.be/x", lambda p: None)
    options = patch_ytdlp.instances[0].options
    assert options["cookiesfrombrowser"] == ("firefox",)
