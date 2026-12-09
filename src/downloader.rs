//! Descarga de audio hablando con `yt-dlp` como subprocess.
//!
//! La versión en Python usaba yt-dlp como librería; en Rust se invoca el
//! binario `yt-dlp` con opciones fijas y se leen dos canales:
//!
//! - `--progress-template` emite líneas `[SYNGET]\t…` con el progreso.
//! - `--exec after_move:echo SYNGET_PATH=%(filepath)q` emite la ruta final
//!   del archivo (también cuando yt-dlp se salta una descarga ya hecha).
//!
//! La cancelación (`Ctrl+X`) mata el árbol entero (yt-dlp + ffmpeg): es lo
//! más fiable porque yt-dlp puede estar en plena conversión. La pausa
//! (`Ctrl+P`) detiene el árbol con SIGSTOP y lo continúa con SIGCONT.
//!
//! En unix los procesos hijos se rastrean por `/proc` (descendientes); en
//! sistemas sin `/proc` (macOS) y en otros, las señales caen solo sobre
//! yt-dlp (sus hijos mueren solos al cerrarse sus tubos).

use std::io::{BufRead, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;

use crate::errors;

pub const PROG_PREFIX: &str = "[SYNGET]\t";
pub const PATH_PREFIX: &str = "SYNGET_PATH=";

/// Un resultado de búsqueda en YouTube.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    pub duration: Option<f64>,
    pub uploader: String,
}

/// Fase de la descarga que se muestra al usuario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressStatus {
    Downloading,
    Converting,
}

/// Estado puntual de una descarga.
#[derive(Clone, Debug)]
pub struct Progress {
    pub status: ProgressStatus,
    pub percent: f64,
    pub speed: String,
    pub eta: String,
    pub title: String,
}

/// Fallo de una descarga, ya con el texto crudo de yt-dlp para clasificarlo.
#[derive(Debug)]
pub enum DownloadError {
    /// El usuario pidió cancelar (se mató el proceso).
    Cancelled,
    /// No se encuentra el binario yt-dlp.
    YtDlpMissing,
    /// yt-dlp terminó con error (código y stderr crudos).
    Failed { code: Option<i32>, stderr: String },
    /// Terminó bien pero no se pudo determinar el archivo final.
    NoPath,
    /// Error del sistema (p. ej. al crear la carpeta).
    Io(std::io::Error),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Cancelled => f.write_str("descarga cancelada"),
            DownloadError::YtDlpMissing => f.write_str(
                "no encuentro «yt-dlp» en el PATH; instálalo (pipx install yt-dlp \
                 o pip install --user yt-dlp) y actualízalo a menudo",
            ),
            DownloadError::Failed { stderr, .. } => f.write_str(&errors::clean_error(stderr)),
            DownloadError::NoPath => {
                f.write_str("la descarga terminó pero no puedo determinar el archivo final")
            }
            DownloadError::Io(err) => write!(f, "error del sistema: {err}"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl DownloadError {
    /// Descripción final para el usuario: mensaje limpio + pista si procede.
    pub fn describe(&self) -> String {
        match self {
            DownloadError::Failed { stderr, .. } => errors::describe_error(stderr),
            other => other.to_string(),
        }
    }

    /// Categoría del fallo (para el diagnóstico).
    pub fn kind(&self) -> errors::ErrorKind {
        match self {
            DownloadError::Failed { stderr, .. } => errors::classify(stderr),
            DownloadError::YtDlpMissing => errors::ErrorKind::Dependency,
            DownloadError::Io(err) => {
                if err.kind() == std::io::ErrorKind::NotFound {
                    errors::ErrorKind::Dependency
                } else {
                    errors::ErrorKind::Unknown
                }
            }
            _ => errors::ErrorKind::Unknown,
        }
    }
}

/// Descarta valores tipo «Unknown»/«NA» que yt-dlp usa en sus plantillas.
fn clean_field(value: &str) -> String {
    match value {
        "Unknown" | "NA" | "" => String::new(),
        other => other.to_string(),
    }
}

/// Interpreta una línea de progreso `[SYNGET]\testado\t...`.
///
/// Campos: status, title, downloaded_bytes, total_bytes, speed, eta.
/// Devuelve `None` si la línea no es una de progreso.
pub fn parse_progress_line(line: &str, last_title: &str) -> Option<Progress> {
    let rest = line.strip_prefix(PROG_PREFIX)?;
    let fields: Vec<&str> = rest.split('\t').collect();
    if fields.len() < 2 {
        return None;
    }
    let status = fields[0];
    let title = if fields.len() > 1 && !fields[1].is_empty() {
        fields[1]
    } else {
        last_title
    };
    match status {
        "downloading" => {
            let parsed = |index: usize| -> Option<f64> {
                fields.get(index).and_then(|v| v.parse::<f64>().ok())
            };
            let downloaded = parsed(2).unwrap_or(0.0);
            let total = parsed(3).unwrap_or(0.0);
            let percent = if total > 0.0 {
                (downloaded / total * 100.0).min(100.0)
            } else {
                0.0
            };
            Some(Progress {
                status: ProgressStatus::Downloading,
                percent,
                speed: fields.get(4).map(|v| clean_field(v)).unwrap_or_default(),
                eta: fields.get(5).map(|v| clean_field(v)).unwrap_or_default(),
                title: title.to_string(),
            })
        }
        "finished" => Some(Progress {
            status: ProgressStatus::Converting,
            percent: 100.0,
            speed: String::new(),
            eta: String::new(),
            title: title.to_string(),
        }),
        _ => None,
    }
}

/// Extrae la ruta final de una línea `SYNGET_PATH=…` emitida por `--exec`.
///
/// `%q` entrecomilla la ruta si contiene espacios o comillas
/// (citación estilo shell); se deshace de eso aquí.
pub fn parse_path_line(line: &str) -> Option<PathBuf> {
    let rest = line.strip_prefix(PATH_PREFIX)?;
    let rest = rest.trim_end();
    if rest.len() >= 2 && rest.starts_with('\'') && rest.ends_with('\'') {
        // shlex: comillas internas escapadas como '\''
        let inner = &rest[1..rest.len() - 1];
        let unquoted = inner.replace("'\\''", "'");
        return Some(PathBuf::from(unquoted));
    }
    Some(PathBuf::from(rest))
}

/// ¿La línea indica el inicio de la conversión con ffmpeg?
pub fn is_converting_line(line: &str) -> bool {
    line.contains("[ExtractAudio]") || line.contains("[ExtractArchive]")
}

/// Interpretar el JSON de `yt-dlp -J --flat-playlist` en resultados.
pub fn parse_search_json(text: &str) -> Result<Vec<SearchResult>, DownloadError> {
    let parsed: Value = serde_json::from_str(text).map_err(|err| DownloadError::Failed {
        code: None,
        stderr: format!("respuesta inesperada de yt-dlp ({err})"),
    })?;
    let entries = parsed
        .get("entries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut results = Vec::new();
    for entry in entries {
        let Value::Object(entry) = entry else {
            continue; // entradas nulas o raras: se descartan
        };
        let string_field = |key: &str| -> String {
            entry
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let video_id = string_field("id");
        let mut url = string_field("url");
        if url.is_empty() {
            url = string_field("webpage_url");
        }
        if !video_id.is_empty() && !url.starts_with("http") {
            url = format!("https://www.youtube.com/watch?v={video_id}");
        }
        if url.is_empty() {
            continue; // sin url ni id: no se puede descargar
        }
        let title = {
            let title = string_field("title");
            if title.is_empty() {
                "Sin título".to_string()
            } else {
                title
            }
        };
        let uploader = {
            let uploader = string_field("uploader");
            if uploader.is_empty() {
                string_field("channel")
            } else {
                uploader
            }
        };
        let duration = entry.get("duration").and_then(Value::as_f64).or_else(|| {
            entry
                .get("duration")
                .and_then(|v| v.as_i64())
                .map(|v| v as f64)
        });
        results.push(SearchResult {
            title,
            url,
            duration,
            uploader,
        });
    }
    Ok(results)
}

/// Árbol de procesos enraizado en `pid`: él mismo más todos sus
/// descendientes, leídos de `/proc/<pid>/task/<tid>/children`.
///
/// En sistemas sin `/proc` (macOS) solo se obtiene la raíz: las señales
/// aún llegan a yt-dlp, aunque no a sus hijos.
#[cfg(unix)]
fn process_tree(pid: i32) -> Vec<i32> {
    let mut tree = vec![pid];
    let mut pending = vec![pid];
    while let Some(current) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(format!("/proc/{current}/task")) else {
            continue; // sin /proc o proceso ya muerto: solo la raíz
        };
        for entry in entries.flatten() {
            let Ok(text) = std::fs::read_to_string(entry.path().join("children")) else {
                continue;
            };
            for child in text
                .split_whitespace()
                .filter_map(|pid| pid.parse::<i32>().ok())
            {
                if !tree.contains(&child) {
                    tree.push(child);
                    pending.push(child);
                }
            }
        }
    }
    tree
}

/// Envía una señal a yt-dlp y a todos sus descendientes.
#[cfg(unix)]
fn signal_tree(pid: u32, signal: libc::c_int) {
    for target in process_tree(pid as i32) {
        // Un pid que ya murió (ESRCH) o que no podemos señalar (EPERM)
        // no es problema: la señal cae donde sea posible.
        unsafe {
            libc::kill(target, signal);
        }
    }
}

/// Detiene el árbol con SIGSTOP (pausa, Ctrl+P).
#[cfg(unix)]
fn stop_tree(pid: u32) {
    signal_tree(pid, libc::SIGSTOP);
}

/// Continúa el árbol detenido con SIGCONT (reanudar).
#[cfg(unix)]
fn continue_tree(pid: u32) {
    signal_tree(pid, libc::SIGCONT);
}

/// Sin mecanismo de señales (no unix): la pausa queda solo lógica.
#[cfg(not(unix))]
fn stop_tree(_pid: u32) {}

#[cfg(not(unix))]
fn continue_tree(_pid: u32) {}

/// Mata yt-dlp y sus descendientes al cancelar (Ctrl+X): si el árbol
/// estaba detenido, primero se despierta con SIGCONT para que la muerte
/// no quede pendiente. Sin residuos: yt-dlp y ffmpeg mueren juntos.
#[cfg(unix)]
fn kill_process_tree(_child: &mut Child, pid: u32, stopped: bool) {
    if stopped {
        continue_tree(pid);
        std::thread::sleep(Duration::from_millis(50));
    }
    signal_tree(pid, libc::SIGKILL);
}

/// Igual, en sistemas sin señales: se mata solo el proceso directo.
#[cfg(not(unix))]
fn kill_process_tree(child: &mut Child, _pid: u32, _stopped: bool) {
    let _ = child.kill();
}

#[derive(Clone)]
pub struct Downloader {
    pub outdir: PathBuf,
    pub fmt: String,
    pub quality: String,
    pub cookies_from_browser: String,
    /// Reintentos por archivo y por fragmento (config `retries`, 0-10).
    pub retries: i64,
}

impl Downloader {
    pub fn new(
        outdir: impl Into<PathBuf>,
        fmt: impl Into<String>,
        quality: impl Into<String>,
        cookies_from_browser: impl Into<String>,
        retries: i64,
    ) -> Self {
        Downloader {
            outdir: outdir.into(),
            fmt: fmt.into(),
            quality: quality.into(),
            cookies_from_browser: cookies_from_browser.into(),
            retries,
        }
    }

    fn base_args(&self) -> Vec<String> {
        let mut args = vec![
            "--no-playlist".to_string(),
            "--no-warnings".to_string(),
            "--socket-timeout".to_string(),
            "12".to_string(),
        ];
        if !self.cookies_from_browser.is_empty() {
            args.push("--cookies-from-browser".to_string());
            args.push(self.cookies_from_browser.clone());
        }
        args
    }

    /// Argumentos de descarga (puro, para poder probarlo sin ejecutar nada).
    pub fn download_args(&self, url: &str) -> Vec<String> {
        let mut args = self.base_args();
        args.extend([
            "--newline".to_string(),
            "--progress-template".to_string(),
            format!(
                "{PROG_PREFIX}%(progress.status)s\t%(info.title)s\t\
                     %(progress.downloaded_bytes)s\t%(progress.total_bytes)s\t\
                     %(progress._speed_str)s\t%(progress._eta_str)s"
            ),
            "--exec".to_string(),
            "after_move:echo SYNGET_PATH=%(filepath)q".to_string(),
            "--format".to_string(),
            "bestaudio[ext=m4a]/bestaudio/best".to_string(),
            "--paths".to_string(),
            self.outdir.to_string_lossy().into_owned(),
            "--output".to_string(),
            "%(title)s.%(ext)s".to_string(),
            "--retries".to_string(),
            self.retries.to_string(),
            "--fragment-retries".to_string(),
            self.retries.to_string(),
            // Equivalente CLI de la opción de API concurrent_fragment_downloads
            "--concurrent-fragments".to_string(),
            "4".to_string(),
            // Decisión intencional: si el archivo ya existe, NO se
            // sobrescribe ni se duplica; yt-dlp lo salta y devolvemos la
            // ruta existente (lo verifica tests/downloader_integration.rs).
            "--no-overwrites".to_string(),
            "--write-thumbnail".to_string(),
            "--convert-thumbnails".to_string(),
            "jpg".to_string(),
            "--extract-audio".to_string(),
            "--audio-format".to_string(),
            self.fmt.clone(),
            "--audio-quality".to_string(),
            self.quality.clone(),
            "--add-metadata".to_string(),
            "--embed-thumbnail".to_string(),
        ]);
        args.push(url.to_string());
        args
    }

    /// Busca en YouTube (`ytsearch{limit}:query`) y devuelve resultados.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchResult>, DownloadError> {
        let mut args = self.base_args();
        args.push("-J".to_string());
        args.push("--flat-playlist".to_string());
        args.push(format!("ytsearch{limit}:{query}"));
        let output = Command::new("yt-dlp")
            .args(&args)
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .output()
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    DownloadError::YtDlpMissing
                } else {
                    DownloadError::Io(err)
                }
            })?;
        if !output.status.success() {
            return Err(DownloadError::Failed {
                code: output.status.code(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }
        parse_search_json(&String::from_utf8_lossy(&output.stdout))
    }

    /// Descarga `url` y devuelve la ruta del archivo final.
    ///
    /// - `cancel` (Ctrl+X): al marcarse se mata el árbol entero de yt-dlp
    ///   y se devuelve [`DownloadError::Cancelled`].
    /// - `pause` (Ctrl+P): al marcarse se detiene el árbol con SIGSTOP y
    ///   se llama a `on_paused` (la interfaz confirma el estado «pausada»);
    ///   al desmarcarse el árbol continúa con SIGCONT, sin relanzar nada.
    ///
    /// La lectura de stdout pasa por un canal con temporizador: aunque
    /// yt-dlp calle (o quede detenido), el bucle comprueba las banderas
    /// cada 100 ms.
    pub fn download(
        &self,
        url: &str,
        on_progress: &mut dyn FnMut(Progress),
        cancel: &AtomicBool,
        pause: &AtomicBool,
        on_paused: &mut dyn FnMut(),
    ) -> Result<PathBuf, DownloadError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        std::fs::create_dir_all(&self.outdir).map_err(DownloadError::Io)?;

        let mut command = Command::new("yt-dlp");
        command
            .args(self.download_args(url))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                DownloadError::YtDlpMissing
            } else {
                DownloadError::Io(err)
            }
        })?;
        let child_pid = child.id();

        // stderr en un hilo aparte: si se llena el buffer el proceso se bloquea.
        let stderr_handle = child.stderr.take().expect("stderr piped");
        let stderr_thread = std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = std::io::BufReader::new(stderr_handle).read_to_string(&mut buf);
            buf
        });

        // stdout se reenvía por un canal: el bucle principal hace `recv` con
        // temporizador para poder reaccionar a cancelar/pausar aunque no
        // lleguen líneas (yt-dlp callado o detenido con SIGSTOP).
        let stdout = child.stdout.take().expect("stdout piped");
        let (line_tx, line_rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let reader = std::io::BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if line_tx.send(line).is_err() {
                    break; // el bucle principal ya terminó
                }
            }
        });

        let mut final_path: Option<PathBuf> = None;
        let mut last_title = String::new();
        let mut stopped = false; // el árbol está detenido con SIGSTOP
        let mut ended = false; // el hilo de stdout ya no manda nada

        while !ended {
            let line = match line_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => Some(line),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    ended = true;
                    None
                }
            };

            if let Some(line) = line {
                if let Some(progress) = parse_progress_line(&line, &last_title) {
                    if !progress.title.is_empty() {
                        last_title = progress.title.clone();
                    }
                    on_progress(progress);
                } else if line.starts_with(PATH_PREFIX) {
                    if let Some(path) = parse_path_line(&line) {
                        final_path = Some(path);
                    }
                } else if is_converting_line(&line) {
                    on_progress(Progress {
                        status: ProgressStatus::Converting,
                        percent: 100.0,
                        speed: String::new(),
                        eta: String::new(),
                        title: last_title.clone(),
                    });
                }
            }

            // Cancelar (Ctrl+X): árbol entero fuera, sin residuos.
            if cancel.load(Ordering::Relaxed) {
                kill_process_tree(&mut child, child_pid, stopped);
                let _ = child.wait();
                let _ = stderr_thread.join();
                return Err(DownloadError::Cancelled);
            }

            // Pausar / reanudar (Ctrl+P): SIGSTOP y SIGCONT sobre el árbol.
            let paused = pause.load(Ordering::Relaxed);
            if paused && !stopped {
                stop_tree(child_pid);
                stopped = true;
                on_paused();
            } else if stopped && !paused {
                continue_tree(child_pid);
                stopped = false;
            }
        }

        let status = child.wait().map_err(DownloadError::Io)?;
        let stderr = stderr_thread.join().unwrap_or_default();

        if cancel.load(Ordering::Relaxed) && !status.success() {
            return Err(DownloadError::Cancelled);
        }
        if !status.success() {
            return Err(DownloadError::Failed {
                code: status.code(),
                stderr,
            });
        }
        final_path.ok_or(DownloadError::NoPath)
    }
}

/// ¿Está `yt-dlp` disponible en el PATH? (para `--doctor` y pruebas)
pub fn ytdlp_in_path() -> bool {
    Command::new("yt-dlp")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

/// Versión de yt-dlp (`--version`), si está disponible.
pub fn ytdlp_version() -> Option<String> {
    let output = Command::new("yt-dlp")
        .arg("--version")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsea_linea_de_progreso() {
        let line = "[SYNGET]\tdownloading\tCanción\t50\t100\t1.5MiB/s\t0:07";
        let progress = parse_progress_line(line, "").unwrap();
        assert_eq!(progress.status, ProgressStatus::Downloading);
        assert_eq!(progress.percent, 50.0);
        assert_eq!(progress.speed, "1.5MiB/s");
        assert_eq!(progress.eta, "0:07");
        assert_eq!(progress.title, "Canción");
    }

    #[test]
    fn progreso_sin_total_es_cero() {
        let line = "[SYNGET]\tdownloading\tX\t512\tNA\tUnknown\tUnknown";
        let progress = parse_progress_line(line, "").unwrap();
        assert_eq!(progress.percent, 0.0);
        assert_eq!(progress.speed, "");
        assert_eq!(progress.eta, "");
    }

    #[test]
    fn finished_pasa_a_convirtiendo() {
        let line = "[SYNGET]\tfinished\tX\t100\t100\t8MiB/s\tNA";
        let progress = parse_progress_line(line, "previo").unwrap();
        assert_eq!(progress.status, ProgressStatus::Converting);
        assert_eq!(progress.percent, 100.0);
    }

    #[test]
    fn titulo_vacio_conserva_el_ultimo() {
        let line = "[SYNGET]\tdownloading\t\t10\t100\t1MB/s\t0:01";
        let progress = parse_progress_line(line, "TituloPrevio").unwrap();
        assert_eq!(progress.title, "TituloPrevio");
    }

    #[test]
    fn otras_lineas_no_son_progreso() {
        assert!(parse_progress_line("[download] Destination: x.m4a", "").is_none());
        assert!(parse_progress_line("[ExtractAudio] Destination: x.mp3", "").is_none());
        assert!(parse_progress_line("SYNGET_PATH=/tmp/x.mp3", "").is_none());
    }

    #[test]
    fn detecta_conversion() {
        assert!(is_converting_line("[ExtractAudio] Destination: d/x.mp3"));
        assert!(!is_converting_line(
            "[download] x.mp3 has already been downloaded"
        ));
    }

    #[test]
    fn extrae_ruta_final_sencilla() {
        assert_eq!(
            parse_path_line("SYNGET_PATH=/home/user/Música/cancion.mp3"),
            Some(PathBuf::from("/home/user/Música/cancion.mp3"))
        );
    }

    #[test]
    fn extrae_ruta_final_entrecomillada() {
        // %q entrecomilla rutas con espacios al estilo shell
        let line = "SYNGET_PATH='/home/user/Mi Música/canción [oficial].mp3'";
        assert_eq!(
            parse_path_line(line),
            Some(PathBuf::from("/home/user/Mi Música/canción [oficial].mp3"))
        );
        // comilla interna entrecomillada al estilo shlex: '…la'\''s…'
        let line = "SYNGET_PATH='/tmp/la'\\''s.mp3'";
        assert_eq!(parse_path_line(line), Some(PathBuf::from("/tmp/la's.mp3")));
    }

    #[test]
    fn argumentos_de_descarga_completos() {
        let downloader = Downloader::new("/tmp/musica", "mp3", "192", "", 3);
        let args = downloader.download_args("https://youtu.be/x");
        let joined = args.join(" ");
        assert!(args.starts_with(&["--no-playlist".to_string()]));
        assert!(joined.contains("--no-overwrites"));
        assert!(joined.contains("--audio-format mp3"));
        assert!(joined.contains("--audio-quality 192"));
        assert!(joined.contains("--embed-thumbnail"));
        assert!(joined.contains("--add-metadata"));
        assert!(joined.contains("--write-thumbnail"));
        assert!(joined.contains("after_move:echo SYNGET_PATH=%(filepath)q"));
        assert_eq!(args.last().unwrap(), "https://youtu.be/x");
    }

    #[test]
    fn reintentos_configurables() {
        // los reintentos de config van a yt-dlp (archivo y fragmentos)
        let downloader = Downloader::new("/tmp/musica", "mp3", "192", "", 7);
        let args = downloader.download_args("https://youtu.be/x");
        let position = args
            .iter()
            .position(|arg| arg == "--retries")
            .expect("debe pasar --retries");
        assert_eq!(args[position + 1], "7");
        let position = args
            .iter()
            .position(|arg| arg == "--fragment-retries")
            .expect("debe pasar --fragment-retries");
        assert_eq!(args[position + 1], "7");
    }

    #[test]
    fn cookies_se_pasan_a_yt_dlp() {
        let downloader = Downloader::new("/tmp/musica", "mp3", "192", "firefox", 3);
        let args = downloader.download_args("https://youtu.be/x");
        let position = args
            .iter()
            .position(|arg| arg == "--cookies-from-browser")
            .expect("debe pasar cookies");
        assert_eq!(args[position + 1], "firefox");
    }

    #[test]
    fn parsea_busqueda_plana() {
        let json = serde_json::json!({
            "_type": "playlist",
            "entries": [
                {"id": "abc123", "title": "Canción", "duration": 205.0, "channel": "Artista"},
                {"title": "Sin id ni url"},
                {"url": "https://otro.ejemplo/v", "title": "Con url", "duration": null},
                null
            ]
        })
        .to_string();
        let results = parse_search_json(&json).unwrap();
        assert_eq!(results.len(), 2);
        // el id se convierte en URL de YouTube
        assert_eq!(results[0].url, "https://www.youtube.com/watch?v=abc123");
        assert_eq!(results[0].title, "Canción");
        assert_eq!(results[0].duration, Some(205.0));
        assert_eq!(results[0].uploader, "Artista");
        assert_eq!(results[1].url, "https://otro.ejemplo/v");
        assert_eq!(results[1].duration, None);
    }

    #[test]
    fn busqueda_sin_entradas() {
        let results = parse_search_json(r#"{"entries": []}"#).unwrap();
        assert!(results.is_empty());
        // JSON roto → error clasificable
        let error = parse_search_json("{roto").unwrap_err();
        assert!(matches!(error, DownloadError::Failed { .. }));
    }

    #[test]
    fn titulo_por_defecto() {
        let json = r#"{"entries": [{"id": "x1"}]}"#;
        let results = parse_search_json(json).unwrap();
        assert_eq!(results[0].title, "Sin título");
    }

    #[test]
    fn descripcion_de_errores() {
        let error = DownloadError::Failed {
            code: Some(1),
            stderr: "ERROR: Sign in to confirm you're not a bot".to_string(),
        };
        let described = error.describe();
        assert!(described.starts_with("Sign in to confirm"));
        assert!(described.contains("cookies_from_browser"));
        assert_eq!(error.kind(), errors::ErrorKind::Cookies);

        let missing = DownloadError::YtDlpMissing;
        assert!(missing.to_string().contains("pipx install yt-dlp"));
        assert_eq!(missing.kind(), errors::ErrorKind::Dependency);

        assert_eq!(DownloadError::Cancelled.to_string(), "descarga cancelada");
    }

    #[cfg(unix)]
    #[test]
    fn arbol_de_procesos_incluye_hijos() {
        // «sleep 2 & wait» mantiene vivo a sh con un hijo: el árbol leído
        // de /proc debe contener ambos (la pausa/cancelación los alcanza).
        let mut sh = std::process::Command::new("sh")
            .args(["-c", "sleep 2 & wait"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("sh disponible");
        let sh_pid = sh.id() as i32;
        let mut tree = process_tree(sh_pid);
        for _ in 0..20 {
            if tree.len() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
            tree = process_tree(sh_pid);
        }
        assert!(tree.contains(&sh_pid), "la raíz siempre está");
        assert!(tree.len() >= 2, "el hijo debe aparecer: {tree:?}");
        let _ = sh.kill();
        let _ = sh.wait();
    }
}
