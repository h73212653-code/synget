//! La interfaz de terminal de SYNGET (ratatui + crossterm).
//!
//! Espeja la interfaz anterior (textual): banner con la carpeta de destino,
//! caja de entrada para pegar enlaces o buscar, lista de resultados y cola de
//! descargas con progreso por trabajo. Las teclas son las mismas:
//!
//! - `Ctrl+Q` salir · `Ctrl+O` abrir la carpeta · `Ctrl+L` volver al enlace
//! - `Esc` limpiar la entrada y los resultados
//! - `Ctrl+X` cancelar · `Ctrl+P` pausar/reanudar · `Ctrl+R` reintentar
//! - `Ctrl+W` limpiar la cola
//! - Edición tipo readline: `Ctrl+A`/`Ctrl+E` (inicio/fin), `Ctrl+K`/`Ctrl+U`
//!   (borrar hasta el fin/principio), `Alt+B`/`Alt+F` (saltar palabras)
//!
//! Arquitectura de hilos: el bucle principal dibuja y lee teclas; un hilo
//! «supervisor» ejecuta las descargas de una en una (política serial) y hilos
//! puntuales hacen las búsquedas. Todo el estado de la cola vive en el hilo
//! principal; los trabajadores se comunican por canales `mpsc`. La cola se
//! guarda entre arranques en `estado.toml` (config `persist`).

use std::collections::HashMap;
use std::io::{self, Stdout};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::border;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::{Frame, Terminal};

use crate::config::{self, Config};
use crate::downloader::{DownloadError, Downloader, Progress, ProgressStatus, SearchResult};
use crate::queue::{CancelOutcome, Job, JobStatus, PauseOutcome, Queue};
use crate::state::{self, EntradaHistorial, RutasEstado};
use crate::util::{format_duration, is_url};

/// cuántos resultados de búsqueda se piden a yt-dlp (igual que antes).
pub const SEARCH_LIMIT: usize = 8;
/// La caja de entrada muestra este texto cuando está vacía.
pub const PLACEHOLDER: &str = "Pega un enlace de YouTube o escribe para buscar…";

// Paleta heredada de styles.tcss.
const BG: Color = Color::Rgb(0x08, 0x0a, 0x0f);
const PANEL: Color = Color::Rgb(0x0b, 0x0e, 0x15);
const BORDER: Color = Color::Rgb(0x1e, 0x26, 0x33);
const CYAN: Color = Color::Rgb(0x67, 0xe8, 0xf9);
const TEXT: Color = Color::Rgb(0xe2, 0xe8, 0xf0);
const TITLE: Color = Color::Rgb(0xf8, 0xfa, 0xfc);
const MUTED: Color = Color::Rgb(0x64, 0x74, 0x8b);
const NOTICE_COLOR: Color = Color::Rgb(0x94, 0xa3, 0xb8);
const DIM: Color = Color::Rgb(0x47, 0x55, 0x69);
const GREEN: Color = Color::Rgb(0x34, 0xd3, 0x99);
const RED: Color = Color::Rgb(0xf8, 0x71, 0x71);
const AMBER: Color = Color::Rgb(0xf5, 0x9e, 0x0b);
const HIGHLIGHT_BG: Color = Color::Rgb(0x16, 0x4e, 0x63);
const HIGHLIGHT_FG: Color = Color::Rgb(0x08, 0x11, 0x1a);

/// Eventos que los hilos de trabajo mandan al bucle principal.
enum AppEvent {
    SearchDone {
        seq: u64,
        result: std::result::Result<Vec<SearchResult>, String>,
    },
    JobProgress {
        id: usize,
        progress: Progress,
    },
    /// yt-dlp quedó detenido con SIGSTOP (Ctrl+P pedido y concedido).
    JobPaused {
        id: usize,
    },
    JobDone {
        id: usize,
        path: PathBuf,
    },
    JobFailed {
        id: usize,
        error: String,
    },
    JobCancelled {
        id: usize,
    },
}

/// Órdenes del bucle principal al hilo supervisor de descargas.
enum Command {
    Download {
        id: usize,
        url: String,
        cancel: Arc<AtomicBool>,
        pause: Arc<AtomicBool>,
    },
}

/// En qué «parte» está el teclado: la caja de entrada o la lista de resultados.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Input,
    Results,
}

struct UiState {
    queue: Queue,
    downloader: Downloader,
    music_dir_label: String,
    input: String,
    cursor: usize,
    focus: Focus,
    notice: Vec<Span<'static>>,
    results: Vec<SearchResult>,
    results_visible: bool,
    highlight: usize,
    search_seq: u64,
    /// Texto de estado por trabajo (progreso o conversión); si no está,
    /// se deriva del estado del trabajo.
    status_lines: HashMap<usize, String>,
    should_quit: bool,
    event_tx: Sender<AppEvent>,
    event_rx: Receiver<AppEvent>,
    command_tx: Sender<Command>,
    /// Guardar/restaurar la cola entre arranques (config `persist`).
    persist: bool,
    rutas: RutasEstado,
    /// Último texto volcado a `estado.toml`: si no cambió, no se reescribe.
    saved_snapshot: Option<String>,
    /// Ayuda superpuesta visible ('?'); `help_scroll` desplaza su texto.
    help_visible: bool,
    help_scroll: usize,
    /// --ascii: pintar con glifos ASCII para terminales simples.
    ascii: bool,
}

fn plain_notice(text: &str) -> Vec<Span<'static>> {
    vec![Span::raw(text.to_string())]
}

/// Esquinas `+` (borde ASCII) para el modo --ascii: las esquinas redondeadas
/// Unicode tampoco salen en terminales simples. `border::PLAIN` es exactamente
/// eso: | - +.
const BORDE_ASCII: border::Set = border::PLAIN;

/// Sustituye los glifos que las terminales más simples no dibujan por
/// equivalentes ASCII (--ascii). Se aplica solo al pintar la pantalla: por
/// dentro, en el historial y en las pruebas el texto conserva su forma
/// original (Latin-1 como «·» o «» sí lo traga cualquier terminal).
fn ascii_text(text: &str) -> String {
    text.replace('…', "...")
        .replace('█', "#")
        .replace('░', "-")
        .replace('│', "|")
        .replace('✓', "[v]")
        .replace('✗', "[x]")
        .replace('⏸', "||")
        .replace('↑', "^")
        .replace('↓', "v")
}

fn trunc(text: &str, width: usize) -> String {
    text.chars().take(width).collect()
}

/// Une spans recortándolos hasta que la línea entren en `width`.
fn truncate_spans(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let mut remaining = width;
    let mut out: Vec<Span<'static>> = Vec::new();
    for span in spans {
        if remaining == 0 {
            break;
        }
        let text: String = span.content.chars().take(remaining).collect();
        let taken = text.chars().count();
        out.push(Span::styled(text, span.style));
        remaining = remaining.saturating_sub(taken);
    }
    Line::from(out)
}

/// Colapsa espacios en blanco repetidos (como `" ".join(text.split())`).
pub fn clean_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Deja el texto pegado apto para la caja de entrada: fuera las secuencias
/// de escape (colores ANSI, mover cursor…) y los caracteres de control; los
/// saltos de línea, tabs y espacios repetidos se convierten en un espacio
/// simple, para no romper la línea única de la interfaz.
pub fn sanitize_paste(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // Secuencia de escape: CSI (ESC [ … terminador «@»-«~») o escape
            // simple de dos caracteres. No deja rastro: no añade espacios.
            if chars.peek() == Some(&'[') {
                chars.next();
                for c2 in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c2) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
            continue;
        }
        if c.is_control() || c == ' ' {
            // Saltos, tabs y espacios se aplastan a un solo espacio (ninguno
            // al principio ni al final).
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    out
}

fn file_name_of(path: &Option<PathBuf>) -> String {
    path.as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl UiState {
    fn set_notice(&mut self, notice: Vec<Span<'static>>) {
        self.notice = notice;
    }

    #[cfg(test)]
    fn notice_text(&self) -> String {
        self.notice
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    // ------------------------------------------------------------- edición

    fn byte_index(&self) -> usize {
        self.input
            .char_indices()
            .nth(self.cursor)
            .map(|(index, _)| index)
            .unwrap_or(self.input.len())
    }

    fn insert_char(&mut self, c: char) {
        let index = self.byte_index();
        self.input.insert(index, c);
        self.cursor += 1;
    }

    /// Inserta texto (pegado saneado) en la posición del cursor.
    fn insert_str(&mut self, text: &str) {
        let index = self.byte_index();
        self.input.insert_str(index, text);
        self.cursor += text.chars().count();
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let end = self.byte_index();
        let previous = self.input[..end]
            .chars()
            .next_back()
            .map(char::len_utf8)
            .unwrap_or(0);
        self.input.drain(end - previous..end);
        self.cursor -= 1;
    }

    fn delete_forward(&mut self) {
        let total = self.input.chars().count();
        if self.cursor >= total {
            return;
        }
        let start = self.byte_index();
        let next = self.input[start..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(0);
        self.input.drain(start..start + next);
    }

    /// Ctrl+K: borra desde el cursor hasta el final (readline `kill-line`).
    fn delete_to_end(&mut self) {
        let total = self.input.chars().count();
        if self.cursor >= total {
            return;
        }
        let start = self.byte_index();
        self.input.drain(start..);
    }

    /// Ctrl+U: borra desde el principio hasta el cursor.
    fn delete_to_start(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let start = self.byte_index();
        self.input.drain(..start);
        self.cursor = 0;
    }

    fn move_cursor_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    fn move_cursor_right(&mut self) {
        let total = self.input.chars().count();
        if self.cursor < total {
            self.cursor += 1;
        }
    }

    fn move_cursor_home(&mut self) {
        self.cursor = 0;
    }

    fn move_cursor_end(&mut self) {
        self.cursor = self.input.chars().count();
    }

    /// Alt+B: salta a principio de la palabra anterior (readline `M-b`).
    fn move_cursor_word_left(&mut self) {
        let chars: Vec<char> = self.input.chars().collect();
        let mut cursor = self.cursor.min(chars.len());
        while cursor > 0 && !is_word_char(chars[cursor - 1]) {
            cursor -= 1;
        }
        while cursor > 0 && is_word_char(chars[cursor - 1]) {
            cursor -= 1;
        }
        self.cursor = cursor;
    }

    /// Alt+F: salta al final de la palabra siguiente (readline `M-f`).
    fn move_cursor_word_right(&mut self) {
        let chars: Vec<char> = self.input.chars().collect();
        let total = chars.len();
        let mut cursor = self.cursor.min(total);
        while cursor < total && !is_word_char(chars[cursor]) {
            cursor += 1;
        }
        while cursor < total && is_word_char(chars[cursor]) {
            cursor += 1;
        }
        self.cursor = cursor;
    }
}

/// ¿Cuenta como carácter de palabra para los saltos de Alt+B/Alt+F?
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl UiState {
    // ---------------------------------------------------------------- cola

    /// Añade un trabajo a la cola; devuelve false si es duplicado.
    fn enqueue(&mut self, url: &str, title: &str) -> bool {
        let url = url.trim();
        if url.is_empty() {
            return false;
        }
        match self.queue.enqueue(url, title) {
            Some(id) => {
                let title = self
                    .queue
                    .find(id)
                    .map(|job| job.title.clone())
                    .unwrap_or_default();
                self.set_notice(plain_notice(&format!(
                    "En cola: {}",
                    clean_whitespace(&title)
                )));
                self.start_next();
                true
            }
            None => {
                self.set_notice(vec![Span::styled(
                    "Ese enlace ya está en la cola; lo ignoro.".to_string(),
                    Style::new().fg(AMBER),
                )]);
                false
            }
        }
    }

    /// Arranca la siguiente descarga si no hay activa y la cola no está en
    /// pausa (Ctrl+P); si todo terminó, avisa.
    fn start_next(&mut self) {
        if self.queue.active().is_some() || self.queue.pausa_pedida_activa() {
            return;
        }
        if let Some(id) = self.queue.start_next() {
            if let Some(job) = self.queue.find(id) {
                let command = Command::Download {
                    id,
                    url: job.url.clone(),
                    cancel: Arc::clone(&job.cancel),
                    pause: Arc::clone(&job.pause),
                };
                let _ = self.command_tx.send(command);
            }
            return;
        }
        if !self.queue.is_empty() {
            // Aquí solo quedan trabajos en estados finales: el resumen no
            // debe contar como descargas a las fallidas o canceladas (antes
            // decía «Terminado. 1 descarga(s)» aunque no hubiera ninguna).
            let done = self.queue.count_done();
            let incomplete = self.queue.len() - done;
            let mut notice = vec![Span::styled(
                "Terminado. ".to_string(),
                Style::new().fg(if incomplete == 0 { GREEN } else { AMBER }),
            )];
            if done > 0 {
                notice.push(Span::raw(format!(
                    "{done} descarga(s) en {}",
                    self.music_dir_label
                )));
            }
            if incomplete > 0 {
                let texto = if done > 0 {
                    format!(" · {incomplete} sin completar")
                } else {
                    format!("{incomplete} descarga(s) sin completar")
                };
                notice.push(Span::styled(texto, Style::new().fg(AMBER)));
            }
            self.set_notice(notice);
        }
    }

    /// Enter en la caja de entrada: enlaces → cola; texto → búsqueda.
    fn submit_input(&mut self) {
        let value = self.input.trim().to_string();
        self.input.clear();
        self.cursor = 0;
        if value.is_empty() {
            return;
        }
        let parts: Vec<&str> = value.split_whitespace().collect();
        if !parts.is_empty() && parts.iter().all(|part| is_url(part)) {
            let mut added = 0;
            let mut skipped = 0;
            for url in parts {
                if self.enqueue(url, "") {
                    added += 1;
                } else {
                    skipped += 1;
                }
            }
            let mut message = format!("{added} enlace(s) añadido(s) a la cola.");
            if skipped > 0 {
                message.push_str(&format!(" {skipped} duplicado(s) ignorado(s)."));
            }
            self.set_notice(plain_notice(&message));
            return;
        }
        if is_url(&value) {
            self.enqueue(&value, "");
            return;
        }
        self.start_search(&value);
    }

    /// Pegado entrecomillado (el terminal manda el texto de una vez): si todo
    /// lo pegado son enlaces, se encolan directamente; si no, el texto se
    /// inserta limpio en la posición del cursor.
    fn handle_paste(&mut self, text: &str) {
        let clean = sanitize_paste(text);
        if clean.trim().is_empty() {
            return;
        }
        let parts: Vec<&str> = clean.split_whitespace().collect();
        if parts.iter().all(|part| is_url(part)) {
            let mut added = 0;
            let mut skipped = 0;
            for url in parts {
                if self.enqueue(url, "") {
                    added += 1;
                } else {
                    skipped += 1;
                }
            }
            let mut message = format!("{added} enlace(s) pegado(s) a la cola.");
            if skipped > 0 {
                message.push_str(&format!(" {skipped} duplicado(s) ignorado(s)."));
            }
            self.set_notice(plain_notice(&message));
            return;
        }
        // Texto normal: se inserta donde está el cursor (si la lista de
        // resultados tiene el foco, se vuelve primero a la caja de entrada).
        if self.focus == Focus::Results {
            self.hide_results();
            self.focus = Focus::Input;
        }
        self.insert_str(&clean);
    }

    fn start_search(&mut self, query: &str) {
        self.results_visible = false;
        self.results.clear();
        self.set_notice(plain_notice(&format!(
            "Buscando «{}»…",
            clean_whitespace(query)
        )));
        self.search_seq += 1;
        let seq = self.search_seq;
        let query = query.to_string();
        let downloader = self.downloader.clone();
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let result = downloader
                .search(&query, SEARCH_LIMIT)
                .map_err(|error| error.describe());
            let _ = tx.send(AppEvent::SearchDone { seq, result });
        });
    }

    fn select_result(&mut self) {
        if let Some(result) = self.results.get(self.highlight) {
            let title = result.title.clone();
            let url = result.url.clone();
            self.results_visible = false;
            self.focus = Focus::Input;
            self.enqueue(&url, &title);
        }
    }

    fn dismiss(&mut self) {
        self.results_visible = false;
        self.input.clear();
        self.cursor = 0;
        self.focus = Focus::Input;
        self.set_notice(vec![]);
    }

    fn hide_results(&mut self) {
        self.results_visible = false;
    }

    // --------------------------------------------------------- acciones

    /// Ctrl+O: abre la carpeta de música con el explorador nativo
    /// ([`crate::process_ctl::abrir_carpeta`], que también vale en Windows y macOS).
    fn open_folder(&mut self) {
        match crate::process_ctl::abrir_carpeta(&self.downloader.outdir) {
            Ok(()) => {}
            Err(err) => {
                self.set_notice(vec![
                    Span::styled(
                        "No pude abrir la carpeta: ".to_string(),
                        Style::new().fg(RED),
                    ),
                    Span::raw(err.to_string()),
                ]);
            }
        }
    }

    /// Ctrl+X: cancela la descarga activa o el primer trabajo en cola.
    fn cancel_active(&mut self) {
        match self.queue.cancel() {
            CancelOutcome::CancelingActive => {
                self.set_notice(plain_notice("Cancelando la descarga activa…"));
            }
            CancelOutcome::CancelledQueued(_) => {
                self.set_notice(plain_notice("Trabajo en cola cancelado."));
            }
            CancelOutcome::Nothing => {
                self.set_notice(plain_notice("No hay ninguna descarga que cancelar."));
            }
        }
    }

    /// Ctrl+P: pausar o reanudar. Con descarga activa, unix congela yt-dlp
    /// (SIGSTOP); en Windows la pausa es «lógica»: el trabajo en curso
    /// termina y ninguno nuevo empieza mientras dure la pausa. Sin
    /// descarga activa, la tecla alterna la pausa de la cola.
    fn toggle_pause(&mut self) {
        match self
            .queue
            .toggle_pause(crate::process_ctl::pause_soportada())
        {
            PauseOutcome::Resumed => {
                // por si quedaba además una pausa de cola pedida
                self.queue.soltar_pausa();
                self.set_notice(plain_notice("Reanudando la descarga…"));
                self.start_next();
            }
            PauseOutcome::PauseRequested { soft: false } => {
                self.set_notice(plain_notice("Pausando la descarga…"));
            }
            PauseOutcome::PauseRequested { soft: true } => {
                self.set_notice(plain_notice(
                    "Pausa pedida: terminará el trabajo en curso y la cola espera · Ctrl+P reanuda.",
                ));
            }
            PauseOutcome::QueuePaused { active: true } => {
                self.set_notice(plain_notice("Cola en pausa · Ctrl+P la reanuda."));
            }
            PauseOutcome::QueuePaused { active: false } => {
                self.set_notice(plain_notice("Cola reanudada."));
                self.start_next();
            }
        }
    }

    /// Anota el resultado de una descarga en `historial.jsonl` (solo si
    /// `persist`; el historial es append-only y su fallo no molesta).
    fn record_history(&self, accion: &'static str, id: usize, ruta: Option<&Path>, error: &str) {
        if !self.persist {
            return;
        }
        let Some(job) = self.queue.find(id) else {
            return;
        };
        let entrada = EntradaHistorial::nueva(accion, &job.url, &job.title, ruta, error);
        let _ = state::append_history(&self.rutas.historial, &entrada);
    }

    /// Vuelca la cola a `estado.toml` solo si cambió desde el último guardado
    /// (y solo con `persist` activo). Un fallo al guardar no corta la sesión:
    /// se reintenta en la siguiente vuelta del bucle.
    fn maybe_save(&mut self) {
        if !self.persist {
            return;
        }
        let Ok(texto) = state::estado_clave(self.queue.jobs()) else {
            return;
        };
        if self.saved_snapshot.as_deref() == Some(texto.as_str()) {
            return; // la cola no cambió
        }
        if state::save_estado(&self.rutas.estado, self.queue.jobs()).is_ok() {
            self.saved_snapshot = Some(texto);
        }
    }

    /// Ctrl+R: vuelve a encolar los trabajos fallados o cancelados.
    fn retry_failed(&mut self) {
        let affected: Vec<usize> = self
            .queue
            .jobs()
            .iter()
            .filter(|job| matches!(job.status, JobStatus::Error | JobStatus::Cancelled))
            .map(|job| job.id)
            .collect();
        let retried = self.queue.retry_failed();
        for id in affected {
            self.status_lines.remove(&id);
        }
        if retried > 0 {
            self.set_notice(plain_notice(&format!(
                "{retried} trabajo(s) puesto(s) de nuevo en cola."
            )));
            self.start_next();
        } else {
            self.set_notice(plain_notice("No hay trabajos fallados que reintentar."));
        }
    }

    /// Ctrl+W: quita de la cola los trabajos ya terminados.
    fn clear_finished(&mut self) {
        let removed = self.queue.clear_finished();
        if removed > 0 {
            self.set_notice(plain_notice(&format!(
                "{removed} trabajo(s) quitado(s) de la cola."
            )));
        } else {
            self.set_notice(plain_notice("No hay trabajos terminados que quitar."));
        }
    }

    // ------------------------------------------------------------ eventos

    fn apply_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::SearchDone { seq, result } => {
                if seq != self.search_seq {
                    return; // búsqueda obsoleta: se lanzó otra después
                }
                self.results_visible = false;
                match result {
                    Err(error) => {
                        self.set_notice(vec![
                            Span::styled("No pude buscar: ".to_string(), Style::new().fg(RED)),
                            Span::raw(error),
                        ]);
                    }
                    Ok(results) if results.is_empty() => {
                        self.set_notice(vec![
                            Span::styled("Sin resultados. ".to_string(), Style::new().fg(AMBER)),
                            Span::raw("Prueba con otras palabras."),
                        ]);
                    }
                    Ok(results) => {
                        self.results = results;
                        self.results_visible = true;
                        self.highlight = 0;
                        self.focus = Focus::Results;
                        let count = self.results.len();
                        self.set_notice(plain_notice(&format!(
                            "{count} resultados · Enter para descargar."
                        )));
                    }
                }
            }
            AppEvent::JobProgress { id, progress } => {
                if self.queue.find(id).is_none() {
                    return;
                }
                self.queue.apply_progress(
                    id,
                    &progress.title,
                    progress.percent,
                    &progress.speed,
                    &progress.eta,
                );
                let text = match progress.status {
                    ProgressStatus::Downloading => {
                        let mut parts = vec![format!("{:4.0} %", progress.percent)];
                        if !progress.speed.is_empty() {
                            parts.push(progress.speed.clone());
                        }
                        if !progress.eta.is_empty() {
                            parts.push(format!("faltan {}", progress.eta));
                        }
                        parts.join("  ·  ")
                    }
                    ProgressStatus::Converting => "Convirtiendo y añadiendo carátula…".to_string(),
                };
                self.status_lines.insert(id, text);
            }
            AppEvent::JobPaused { id } => {
                // Solo si el trabajo sigue activo (entre medias pudo haber
                // llegado un Ctrl+X o un resultado).
                let still_downloading = self
                    .queue
                    .find(id)
                    .is_some_and(|job| job.status == JobStatus::Downloading);
                if !still_downloading {
                    return;
                }
                self.queue.set_paused(id);
                self.status_lines.remove(&id);
                self.set_notice(plain_notice("Descarga pausada · Ctrl+P la reanuda."));
            }
            AppEvent::JobDone { id, path } => {
                self.record_history("completada", id, Some(&path), "");
                self.queue.set_done(id, path);
                self.status_lines.remove(&id);
                self.start_next();
            }
            AppEvent::JobFailed { id, error } => {
                self.record_history("fallida", id, None, &error);
                self.queue.set_error(id, error);
                self.status_lines.remove(&id);
                self.start_next();
            }
            AppEvent::JobCancelled { id } => {
                // Una pausa cancelada también cuenta (Ctrl+X sobre ella).
                let still_downloading = self.queue.find(id).is_some_and(|job| {
                    matches!(job.status, JobStatus::Downloading | JobStatus::Paused)
                });
                if !still_downloading {
                    return;
                }
                self.record_history("cancelada", id, None, "");
                self.queue.set_cancelled(id);
                self.status_lines.remove(&id);
                self.set_notice(plain_notice("Descarga cancelada."));
                self.start_next();
            }
        }
    }

    // -------------------------------------------------------------- teclado

    fn handle_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        // Atajos globales (funcionen o no donde esté el foco).
        match key.code {
            KeyCode::Char('q') if ctrl => {
                self.should_quit = true;
                return;
            }
            KeyCode::Char('c') if ctrl => {
                // En modo raw el SIGINT no llega; Ctrl+C también sale.
                self.should_quit = true;
                return;
            }
            KeyCode::Char('o') if ctrl => {
                self.open_folder();
                return;
            }
            KeyCode::Char('l') if ctrl => {
                self.focus = Focus::Input;
                return;
            }
            KeyCode::Char('x') if ctrl => {
                self.cancel_active();
                return;
            }
            KeyCode::Char('p') if ctrl => {
                self.toggle_pause();
                return;
            }
            KeyCode::Char('r') if ctrl => {
                self.retry_failed();
                return;
            }
            KeyCode::Char('w') if ctrl => {
                self.clear_finished();
                return;
            }
            KeyCode::Char('?') if !ctrl && (alt || !self.caja_con_texto()) => {
                // con texto a medio escribir, '?' se escribe en la caja a
                // pelo (las URLs van llenas de ?); Alt+? abre la ayuda igual
                self.help_visible = !self.help_visible;
                self.help_scroll = 0;
                return;
            }
            KeyCode::Esc => {
                if self.help_visible {
                    self.help_visible = false;
                    self.help_scroll = 0;
                } else {
                    self.dismiss();
                }
                return;
            }
            _ => {}
        }
        if alt {
            // Alt+B / Alt+F: saltar palabras (solo en la caja de entrada).
            if self.focus == Focus::Input {
                match key.code {
                    KeyCode::Char('b') => self.move_cursor_word_left(),
                    KeyCode::Char('f') => self.move_cursor_word_right(),
                    _ => {}
                }
            }
            return;
        }

        if self.help_visible {
            // con la ayuda abierta, las flechas desplazan su texto
            match key.code {
                KeyCode::Down => {
                    let tope = self.help_lines().len().saturating_sub(1);
                    self.help_scroll = (self.help_scroll + 1).min(tope);
                }
                KeyCode::Up => self.help_scroll = self.help_scroll.saturating_sub(1),
                _ => {}
            }
            return;
        }

        match self.focus {
            Focus::Input => match key.code {
                KeyCode::Enter => self.submit_input(),
                KeyCode::Char('a') if ctrl => self.move_cursor_home(),
                KeyCode::Char('e') if ctrl => self.move_cursor_end(),
                KeyCode::Char('k') if ctrl => self.delete_to_end(),
                KeyCode::Char('u') if ctrl => self.delete_to_start(),
                KeyCode::Char(c) => self.insert_char(c),
                KeyCode::Backspace => self.backspace(),
                KeyCode::Delete => self.delete_forward(),
                KeyCode::Left => self.move_cursor_left(),
                KeyCode::Right => self.move_cursor_right(),
                KeyCode::Home => self.move_cursor_home(),
                KeyCode::End => self.move_cursor_end(),
                _ => {}
            },
            Focus::Results => match key.code {
                KeyCode::Down => {
                    let last = self.results.len().saturating_sub(1);
                    if self.highlight < last {
                        self.highlight += 1;
                    }
                }
                KeyCode::Up => self.highlight = self.highlight.saturating_sub(1),
                KeyCode::Enter => self.select_result(),
                // Escribir con la lista enfocada vuelve a la caja de entrada.
                KeyCode::Char(c) => {
                    self.hide_results();
                    self.focus = Focus::Input;
                    self.insert_char(c);
                }
                _ => {}
            },
        }
    }
}

// ------------------------------------------------------------------ dibujo

fn bar_spans(percent: f64, width: usize) -> Vec<Span<'static>> {
    let filled = ((percent.clamp(0.0, 100.0) / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    let complete = percent >= 100.0;
    vec![
        Span::styled(
            "█".repeat(filled),
            Style::new().fg(if complete { GREEN } else { CYAN }),
        ),
        Span::styled("░".repeat(width - filled), Style::new().fg(BORDER)),
    ]
}

/// Texto de estado de un trabajo: el último recibido o el derivado del estado.
fn status_text(state: &UiState, job: &Job) -> String {
    if let Some(text) = state.status_lines.get(&job.id) {
        return text.clone();
    }
    match job.status {
        JobStatus::Queued => "En cola…".to_string(),
        JobStatus::Downloading => "Preparando…".to_string(),
        JobStatus::Paused => "⏸ Pausada · Ctrl+P reanuda".to_string(),
        JobStatus::Done => format!("✓ {}", file_name_of(&job.path)),
        JobStatus::Error => format!("✗ {}", job.error),
        JobStatus::Cancelled => {
            if job.error.is_empty() {
                "✗ Cancelada".to_string()
            } else {
                format!("✗ {}", job.error)
            }
        }
    }
}

fn status_color(status: JobStatus) -> Color {
    match status {
        JobStatus::Done => GREEN,
        JobStatus::Paused => AMBER,
        JobStatus::Error | JobStatus::Cancelled => RED,
        _ => MUTED,
    }
}

fn border_color(status: JobStatus) -> Color {
    match status {
        JobStatus::Downloading => CYAN,
        JobStatus::Paused => AMBER,
        JobStatus::Done => GREEN,
        JobStatus::Error | JobStatus::Cancelled => RED,
        _ => BORDER,
    }
}

fn centered(text: &str, width: usize) -> Line<'static> {
    let text_width = text.chars().count();
    let pad = width.saturating_sub(text_width) / 2;
    Line::from(vec![
        Span::raw(" ".repeat(pad)),
        Span::styled(text.to_string(), Style::new().fg(DIM)),
    ])
}

impl UiState {
    fn banner_line(&self, width: usize) -> Line<'static> {
        let left = "SYNGET · descarga rápida";
        let left_len = left.chars().count();
        let mut spans = vec![
            Span::styled(
                "SYNGET".to_string(),
                Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {}", &left["SYNGET".chars().count()..]),
                Style::new().fg(MUTED),
            ),
        ];
        let path = trunc(&self.music_dir_label, width.saturating_sub(left_len + 1));
        let path_len = path.chars().count();
        if path_len > 0 {
            let gap = width.saturating_sub(left_len + path_len);
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(Span::styled(path, Style::new().fg(DIM)));
        }
        truncate_spans(spans, width)
    }

    fn input_line(&self, width: usize) -> Line<'static> {
        let prompt_style = if self.focus == Focus::Input {
            Style::new().fg(CYAN)
        } else {
            Style::new().fg(MUTED)
        };
        let mut spans = vec![Span::styled("  > ".to_string(), prompt_style)];
        if self.input.is_empty() {
            spans.push(Span::styled(PLACEHOLDER.to_string(), Style::new().fg(DIM)));
        } else {
            let chars: Vec<char> = self.input.chars().collect();
            let cursor = self.cursor.min(chars.len());
            // La caja se desplaza horizontalmente: el cursor siempre queda
            // visible (con margen para su bloque) y «…» avisa de texto
            // oculto a la izquierda.
            let avail = width.saturating_sub(4); // prompt «  > »
            let mut start = 0;
            let mut span = avail;
            if cursor + 1 > avail {
                start = cursor + 1 - avail;
                if avail > 1 {
                    span = avail - 1; // un carácter para «…»
                    start = cursor + 1 - span;
                }
            }
            let start = start.min(chars.len());
            let end = (start + span).min(chars.len());
            if start > 0 {
                spans.push(Span::styled("…".to_string(), Style::new().fg(DIM)));
            }
            let visible: Vec<char> = chars[start..end].to_vec();
            let rel = cursor.saturating_sub(start).min(visible.len());
            if self.focus == Focus::Input {
                let before: String = visible[..rel].iter().collect();
                let ch = visible.get(rel).copied().unwrap_or(' ');
                // tras el bloque del cursor: el resto (sin repetirlo)
                let after: String = visible[(rel + 1).min(visible.len())..].iter().collect();
                spans.push(Span::styled(before, Style::new().fg(TEXT)));
                spans.push(Span::styled(ch.to_string(), Style::new().bg(CYAN).fg(BG)));
                spans.push(Span::styled(after, Style::new().fg(TEXT)));
            } else {
                spans.push(Span::styled(
                    visible.iter().collect::<String>(),
                    Style::new().fg(TEXT),
                ));
            }
        }
        truncate_spans(spans, width)
    }

    fn notice_line(&self, width: usize) -> Line<'static> {
        let mut spans = vec![Span::raw("  ".to_string())];
        spans.extend(self.notice.iter().cloned());
        let line = truncate_spans(spans, width);
        Line::from(
            line.spans
                .iter()
                .map(|span| {
                    let style = if span.style.fg.is_none() {
                        Style::new().fg(NOTICE_COLOR)
                    } else {
                        span.style
                    };
                    Span::styled(span.content.to_string(), style)
                })
                .collect::<Vec<_>>(),
        )
    }

    fn results_lines(&self, width: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        for (index, result) in self.results.iter().enumerate() {
            let highlighted = index == self.highlight;
            let background = if highlighted {
                if self.focus == Focus::Results {
                    Some(CYAN)
                } else {
                    Some(HIGHLIGHT_BG)
                }
            } else {
                None
            };
            let foreground = if highlighted && self.focus == Focus::Results {
                HIGHLIGHT_FG
            } else {
                TEXT
            };
            let mut title_style = Style::new().fg(foreground);
            if highlighted {
                title_style = title_style
                    .bg(background.unwrap_or(BG))
                    .add_modifier(Modifier::BOLD);
            }
            let title = trunc(&clean_whitespace(&result.title), width.saturating_sub(2));
            lines.push(truncate_spans(
                vec![
                    Span::raw("  ".to_string()),
                    Span::styled(title, title_style),
                ],
                width,
            ));
            let meta = [format_duration(result.duration), result.uploader.clone()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if !meta.is_empty() {
                let mut meta_style = Style::new().fg(MUTED);
                if highlighted {
                    meta_style = meta_style.bg(background.unwrap_or(BG));
                }
                let meta = trunc(&meta, width.saturating_sub(5));
                lines.push(truncate_spans(
                    vec![
                        Span::raw("     ".to_string()),
                        Span::styled(meta, meta_style),
                    ],
                    width,
                ));
            }
        }
        lines
    }

    fn job_lines(&self, job: &Job, width: usize) -> Vec<Line<'static>> {
        let accent = border_color(job.status);
        let prefix = Span::styled("│ ".to_string(), Style::new().fg(accent));
        let title = trunc(&clean_whitespace(&job.title), width.saturating_sub(2));
        let title_line = truncate_spans(
            vec![
                prefix.clone(),
                Span::styled(title, Style::new().fg(TITLE).add_modifier(Modifier::BOLD)),
            ],
            width,
        );
        let percent = match job.status {
            JobStatus::Done => 100.0,
            _ => job.percent,
        };
        let bar_width = width.saturating_sub(2);
        let mut bar = vec![prefix.clone()];
        bar.extend(bar_spans(percent, bar_width));
        let bar_line = truncate_spans(bar, width);
        let status = status_text(self, job);
        let status = trunc(&clean_whitespace(&status), width.saturating_sub(2));
        let status_line = truncate_spans(
            vec![
                prefix,
                Span::styled(status, Style::new().fg(status_color(job.status))),
            ],
            width,
        );
        vec![title_line, bar_line, status_line]
    }

    fn footer_lines(&self, width: usize) -> Vec<Line<'static>> {
        let mut bindings = vec![
            ("Ctrl+Q", "Salir"),
            ("Ctrl+O", "Carpeta"),
            ("Ctrl+L", "Enlace"),
            ("Esc", "Limpiar"),
            ("Ctrl+X", "Cancelar"),
        ];
        // Ctrl+P aparece cuando hay algo que pausar o reanudar: descarga
        // activa (congelación real en unix, «lógica» en Windows) o una
        // pausa de cola pendiente.
        if self.queue.active().is_some() {
            bindings.push(("Ctrl+P", "Pausa"));
        } else if self.queue.pausa_pedida_activa() {
            bindings.push(("Ctrl+P", "Reanudar cola"));
        }
        bindings.push(("Ctrl+R", "Reintentar"));
        bindings.push(("Ctrl+W", "Limpiar cola"));
        let mut spans = vec![Span::styled("  ".to_string(), Style::new().bg(PANEL))];
        for (index, (keys, description)) in bindings.iter().enumerate() {
            if index > 0 {
                spans.push(Span::styled(
                    " · ".to_string(),
                    Style::new().bg(PANEL).fg(DIM),
                ));
            }
            spans.push(Span::styled(
                keys.to_string(),
                Style::new().bg(PANEL).fg(CYAN).add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(
                format!(" {description}"),
                Style::new().bg(PANEL).fg(MUTED),
            ));
        }
        let actions = truncate_spans(spans, width);

        // Segunda línea: la edición tipo readline, para que sea visible
        // siempre (antes solo estaba documentada en el README).
        let editing = [
            ("Ctrl+A/E", "inicio/fin"),
            ("Ctrl+K/U", "cortar"),
            ("Alt+B/F", "palabra"),
        ];
        let mut spans = vec![Span::styled("  ".to_string(), Style::new().bg(PANEL))];
        for (index, (keys, description)) in editing.iter().enumerate() {
            if index > 0 {
                spans.push(Span::styled("   ".to_string(), Style::new().bg(PANEL)));
            }
            spans.push(Span::styled(
                keys.to_string(),
                Style::new().bg(PANEL).fg(CYAN).add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(
                format!(" {description}"),
                Style::new().bg(PANEL).fg(DIM),
            ));
        }
        let editing = truncate_spans(spans, width);

        vec![actions, editing]
    }

    /// ¿El teclado está escribiendo texto en la caja? Mientras haya texto,
    /// la tecla '?' pertenece a la caja (las URLs van llenas de interrogantes).
    fn caja_con_texto(&self) -> bool {
        self.focus == Focus::Input && !self.input.is_empty()
    }

    /// Reescribe las líneas para pintarlas: con --ascii cambia los glifos
    /// que las terminales simples no dibujan. Solo aquí se convierte; el
    /// texto interno (avisos, historial, pruebas) conserva su forma plena.
    fn paint(&self, lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
        if !self.ascii {
            return lines;
        }
        lines
            .into_iter()
            .map(|line| {
                Line::from(
                    line.spans
                        .into_iter()
                        .map(|span| Span::styled(ascii_text(&span.content), span.style))
                        .collect::<Vec<_>>(),
                )
            })
            .collect()
    }

    /// Contenido de la ayuda superpuesta (la dibuja `render_help`).
    fn help_lines(&self) -> Vec<Line<'static>> {
        let header = |text: &'static str| {
            Line::from(Span::styled(
                text.to_string(),
                Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
            ))
        };
        let row = |keys: &'static str, que: &'static str| {
            Line::from(vec![
                Span::styled(
                    format!("{keys:<11}"),
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::raw(que.to_string()),
            ])
        };
        vec![
            header("TECLAS GLOBALES"),
            row("Ctrl+Q/C", "salir"),
            row("Ctrl+X", "cancelar la descarga o el trabajo en cola"),
            row("Ctrl+P", "pausar/reanudar (sin señales de parada, pausa lógica: termina la actual y la cola espera)"),
            row("Ctrl+R", "reintentar los fallidos o cancelados"),
            row("Ctrl+W", "quitar los terminados de la cola"),
            row("Ctrl+O", "abrir la carpeta de música"),
            row("Ctrl+L", "saltar a la caja de entrada"),
            row("Esc", "limpiar la caja; cierra la lista y esta ayuda"),
            row("?", "esta ayuda (caja vacía; Alt+? siempre)"),
            Line::raw(""),
            header("LA CAJA"),
            row("Enter", "descarga los enlaces (o varios, separados por espacios) o busca"),
            row("Ctrl+A/E", "inicio / fin de línea"),
            row("Ctrl+K/U", "cortar al final / al inicio"),
            row("Alt+B/F", "saltar una palabra"),
            Line::raw(""),
            header("LA LISTA DE RESULTADOS"),
            row("↑ ↓", "elegir · Enter añade a la cola · escribir vuelve a la caja"),
            Line::raw(""),
            header("FUERA DEL PROGRAMA"),
            Line::raw("synget --doctor          comprobar yt-dlp, ffmpeg y permisos"),
            Line::raw("synget --doctor --json el mismo informe para scripts"),
            Line::raw("synget --generate-completion bash   completado para tu shell"),
            Line::raw("config: ~/.config/synget/config.toml (mira config.example.toml)"),
            Line::raw("estado: ~/.config/synget/estado.toml · historial.jsonl"),
            Line::raw(""),
            Line::from(Span::styled(
                format!(
                    "synget {} · usa yt-dlp y ffmpeg como dependencias externas",
                    crate::VERSION
                ),
                Style::new().fg(DIM),
            )),
        ]
    }

    /// Dibuja la ayuda como recuadro centrado que tapa el cuerpo.
    fn render_help(&self, frame: &mut Frame) {
        let area = frame.area();
        let lines = self.paint(self.help_lines());
        let ancho = area.width.saturating_sub(2).min(76);
        let alto = area.height.saturating_sub(2).min(24);
        let popup = Rect::new(
            area.width.saturating_sub(ancho) / 2,
            area.height.saturating_sub(alto) / 2,
            ancho,
            alto,
        );
        frame.render_widget(Clear, popup);
        let borde = if self.ascii {
            BORDE_ASCII
        } else {
            border::Set::default()
        };
        let visibles = (alto as usize).saturating_sub(2).min(lines.len());
        let tope = lines.len().saturating_sub(visibles);
        let scroll = self.help_scroll.min(tope);
        frame.render_widget(
            Paragraph::new(lines[scroll..scroll + visibles].to_vec())
                .block(
                    Block::bordered()
                        .border_set(borde)
                        .title(" Ayuda ")
                        .title_bottom(format!("línea {} · Esc o ? cierran", scroll + 1)),
                )
                .style(Style::new().bg(PANEL)),
            popup,
        );
    }

    /// Construye la pantalla completa como líneas de texto.
    fn build_screen(&self, width: usize, height: usize) -> Vec<Line<'static>> {
        let mut lines: Vec<Line<'static>> = vec![
            self.banner_line(width),
            Line::raw(""),
            self.input_line(width),
            self.notice_line(width),
        ];
        if self.results_visible && !self.results.is_empty() {
            lines.push(Line::raw(""));
            lines.extend(self.results_lines(width));
        }
        lines.push(Line::raw(""));

        // La cola usa el espacio restante; si desborda, se muestra el final.
        let budget = height.saturating_sub(lines.len() + 2); // +2: dos líneas de pie
        let jobs = self.queue.jobs();
        if jobs.is_empty() {
            lines.push(centered("Aún no hay descargas.", width));
            lines.push(centered("Pega un enlace y pulsa Enter.", width));
        } else {
            let needed = jobs.len() * 3;
            let mut start = 0;
            if needed > budget {
                let with_indicator = budget.saturating_sub(1) / 3;
                start = jobs.len().saturating_sub(with_indicator);
                if start > 0 {
                    lines.push(truncate_spans(
                        vec![Span::styled(
                            format!("… {} trabajo(s) más arriba", start),
                            Style::new().fg(DIM),
                        )],
                        width,
                    ));
                }
            }
            for job in &jobs[start..] {
                lines.extend(self.job_lines(job, width));
            }
        }

        // Rellena hasta dejar el pie (dos líneas) al final.
        let filler = height.saturating_sub(lines.len() + 2);
        for _ in 0..filler {
            lines.push(Line::raw(""));
        }
        lines.extend(self.footer_lines(width));
        lines.truncate(height);
        self.paint(lines)
    }
}

// ------------------------------------------------------------ bucle y arranque

fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    state: &mut UiState,
) -> Result<()> {
    loop {
        terminal
            .draw(|frame| {
                let area = frame.area();
                let lines = state.build_screen(area.width as usize, area.height as usize);
                frame.render_widget(Paragraph::new(lines).style(Style::new().bg(BG)), area);
                if state.help_visible {
                    state.render_help(frame);
                }
            })
            .context("no pude dibujar la interfaz")?;

        if event::poll(Duration::from_millis(200)).context("no pude leer el teclado")? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    state.handle_key(key);
                }
                Event::Paste(text) => state.handle_paste(&text),
                _ => {}
            }
        }
        while let Ok(app_event) = state.event_rx.try_recv() {
            state.apply_event(app_event);
        }
        // La cola se vuelca a disco cuando cambia (si `persist` viene activo).
        state.maybe_save();
        if state.should_quit {
            // Al salir: se pide cancelar lo pendiente (nada sigue descargando
            // tras cerrar el terminal) y se guarda el estado final; los
            // trabajos pendientes se reanudarán en el próximo arranque.
            state.queue.cancel_all();
            state.maybe_save();
            return Ok(());
        }
    }
}

/// Abre la interfaz con la configuración dada; `initial_query` se busca al
/// empezar si no está vacía. Devuelve cuando el usuario sale (Ctrl+Q).
pub fn run(config: &Config, initial_query: &str, ascii: bool) -> Result<()> {
    let downloader = Downloader::new(
        &config.music_dir,
        &config.format,
        &config.quality,
        &config.cookies_from_browser,
        config.retries,
        &config.proxy,
    );
    let (event_tx, event_rx) = mpsc::channel();
    let (command_tx, command_rx) = mpsc::channel();

    // Hilo supervisor: ejecuta una descarga cada vez (política serial) y
    // notifica el resultado. Termina cuando el bucle principal suelta el canal.
    // La pausa (Ctrl+P) viaja con la bandera `pause` del trabajo: al pedirse,
    // el hilo detiene yt-dlp con SIGSTOP y confirma con `JobPaused`.
    let supervisor_downloader = downloader.clone();
    let supervisor_tx = event_tx.clone();
    std::thread::spawn(move || {
        while let Ok(command) = command_rx.recv() {
            let Command::Download {
                id,
                url,
                cancel,
                pause,
            } = command;
            let result = supervisor_downloader.download(
                &url,
                &mut |progress| {
                    let _ = supervisor_tx.send(AppEvent::JobProgress { id, progress });
                },
                &cancel,
                &pause,
                &mut || {
                    let _ = supervisor_tx.send(AppEvent::JobPaused { id });
                },
            );
            let event = match result {
                Ok(path) => AppEvent::JobDone { id, path },
                Err(DownloadError::Cancelled) => AppEvent::JobCancelled { id },
                Err(error) => AppEvent::JobFailed {
                    id,
                    error: error.describe(),
                },
            };
            let _ = supervisor_tx.send(event);
        }
    });

    enable_raw_mode().context("no pude activar el modo raw del terminal")?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        Hide,
        EnableBracketedPaste
    )
    .context("no pude entrar en la pantalla alternativa")?;
    let outcome = (|| -> Result<()> {
        let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))
            .context("no pude crear el terminal")?;
        let mut queue = Queue::new();
        let rutas = RutasEstado::en(&config::state_dir());
        // La cola se recupera de `estado.toml`: los pendientes se reanudan
        // solos; si el archivo está ilegible se arranca limpio y se avisa.
        let mut notice =
            plain_notice("Pega un enlace y pulsa Enter, o escribe para buscar en YouTube.");
        if config.persist {
            match state::load_estado(&rutas.estado) {
                Ok(guardados) if !guardados.is_empty() => {
                    let pendientes = state::restore(&mut queue, guardados);
                    if pendientes > 0 {
                        notice = plain_notice(&format!(
                            "Sesión recuperada · {pendientes} descarga(s) pendiente(s) se reanudan."
                        ));
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    notice = plain_notice(&format!(
                        "No pude leer el estado guardado ({err}); arranco con la cola vacía."
                    ));
                }
            }
        }
        let saved_snapshot = state::estado_clave(queue.jobs()).ok();
        let mut state = UiState {
            queue,
            music_dir_label: config.short_dir(),
            downloader,
            input: String::new(),
            cursor: 0,
            focus: Focus::Input,
            notice,
            results: Vec::new(),
            results_visible: false,
            highlight: 0,
            search_seq: 0,
            status_lines: HashMap::new(),
            should_quit: false,
            event_tx: event_tx.clone(),
            event_rx,
            command_tx,
            persist: config.persist,
            rutas,
            saved_snapshot,
            help_visible: false,
            help_scroll: 0,
            ascii,
        };
        // Lo que quedó pendiente se lanza en el primer ciclo del bucle.
        state.start_next();
        if !initial_query.trim().is_empty() {
            state.start_search(initial_query.trim());
        }
        event_loop(&mut terminal, &mut state)
    })();

    // El terminal vuelve a la normalidad pase lo que pase.
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Show
    );
    let _ = disable_raw_mode();
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn state_with(queue: Queue) -> UiState {
        // Las pruebas de UI no escriben estado: apuntan a una ruta que
        // nadie usa y con `persist` apagado no se toca el disco.
        state_with_persist(
            queue,
            false,
            PathBuf::from("/tmp/synget-pruebas-sin-escribir"),
        )
    }

    fn state_with_persist(queue: Queue, persist: bool, dir: PathBuf) -> UiState {
        let (event_tx, event_rx) = mpsc::channel();
        let (command_tx, _command_rx) = mpsc::channel();
        UiState {
            queue,
            downloader: Downloader::new("/tmp/musica", "mp3", "192", "", 3, ""),
            music_dir_label: "~/Musica".to_string(),
            input: String::new(),
            cursor: 0,
            focus: Focus::Input,
            notice: vec![],
            results: Vec::new(),
            results_visible: false,
            highlight: 0,
            search_seq: 0,
            status_lines: HashMap::new(),
            should_quit: false,
            event_tx,
            event_rx,
            command_tx,
            persist,
            rutas: RutasEstado::en(&dir),
            saved_snapshot: None,
            help_visible: false,
            help_scroll: 0,
            ascii: false,
        }
    }

    fn sample_results() -> Vec<SearchResult> {
        vec![
            SearchResult {
                title: "Canción uno".to_string(),
                url: "https://youtu.be/aaa".to_string(),
                duration: Some(205.0),
                uploader: "Artista".to_string(),
            },
            SearchResult {
                title: "Canción dos".to_string(),
                url: "https://youtu.be/bbb".to_string(),
                duration: None,
                uploader: String::new(),
            },
        ]
    }

    #[test]
    fn colapsa_espacios() {
        assert_eq!(clean_whitespace("  a  b\tc "), "a b c");
        assert_eq!(clean_whitespace(""), "");
    }

    #[test]
    fn recorta_textos() {
        assert_eq!(trunc("hola", 10), "hola");
        assert_eq!(trunc("hola", 3), "hol");
        // cuenta caracteres, no bytes (las tildes cuentan 1)
        assert_eq!(trunc("musicaí", 6), "musica");
    }

    #[test]
    fn barra_de_progreso() {
        let spans = bar_spans(50.0, 10);
        let filled: String = spans[0].content.chars().collect();
        let empty: String = spans[1].content.chars().collect();
        assert_eq!(filled.chars().count(), 5);
        assert_eq!(empty.chars().count(), 5);
        assert_eq!(filled.chars().next().unwrap(), '█');
        // completa → verde; a la mitad → cian
        assert!(spans[0].style.fg == Some(CYAN));
        let complete = bar_spans(100.0, 4);
        assert!(complete[0].style.fg == Some(GREEN));
        assert_eq!(complete[1].content.to_string(), "");
        // fuera de rango se acota
        let over = bar_spans(150.0, 3);
        assert_eq!(over[0].content.chars().count(), 3);
    }

    #[test]
    fn edicion_de_entrada_con_cursor() {
        let mut state = state_with(Queue::new());
        for c in "hola".chars() {
            state.insert_char(c);
        }
        state.insert_char(' ');
        for c in "mundo".chars() {
            state.insert_char(c);
        }
        assert_eq!(state.input, "hola mundo");
        // mover el cursor al medio e insertar
        state.move_cursor_home();
        for _ in 0..2 {
            state.move_cursor_right();
        }
        state.insert_char('-');
        assert_eq!(state.input, "ho-la mundo");
        assert_eq!(state.cursor, 3);
        // borrar detrás del cursor
        state.backspace();
        assert_eq!(state.input, "hola mundo");
        // borrar delante
        state.move_cursor_home();
        state.delete_forward();
        assert_eq!(state.input, "ola mundo");
        // backspace al principio no revienta
        state.backspace();
        assert_eq!(state.input, "ola mundo");
        // con caracteres multibyte el cursor cuenta caracteres
        let mut state = state_with(Queue::new());
        state.insert_char('ñ');
        state.insert_char('i');
        assert_eq!(state.input, "ñi");
        assert_eq!(state.cursor, 2);
        state.move_cursor_left();
        state.insert_char('e');
        // el cursor 1 queda tras la «ñ» y antes de la «i»
        assert_eq!(state.input, "ñei");
    }

    #[test]
    fn encolar_duplicado_avisa() {
        let mut state = state_with(Queue::new());
        assert!(state.enqueue("https://youtu.be/aaa", ""));
        assert_eq!(state.notice_text(), "En cola: https://youtu.be/aaa");
        assert!(!state.enqueue("https://youtu.be/aaa", ""));
        assert_eq!(
            state.notice_text(),
            "Ese enlace ya está en la cola; lo ignoro."
        );
        // el trabajo arrancó como descarga
        assert_eq!(state.queue.len(), 1);
        assert!(state.queue.active().is_some());
    }

    #[test]
    fn submit_varios_enlaces_resume() {
        let mut state = state_with(Queue::new());
        state.input = "https://youtu.be/a https://youtu.be/b https://youtu.be/a".to_string();
        state.submit_input();
        assert_eq!(state.input, "");
        assert_eq!(
            state.notice_text(),
            "2 enlace(s) añadido(s) a la cola. 1 duplicado(s) ignorado(s)."
        );
    }

    #[test]
    fn submit_un_solo_enlace() {
        let mut state = state_with(Queue::new());
        state.input = "https://youtu.be/aaa".to_string();
        state.submit_input();
        // un enlace solo también pasa por la rama de lista (igual que Python)
        assert_eq!(state.notice_text(), "1 enlace(s) añadido(s) a la cola.");
    }

    #[test]
    fn submit_vacio_no_hace_nada() {
        let mut state = state_with(Queue::new());
        state.input = "   ".to_string();
        state.notice = plain_notice("previo");
        state.submit_input();
        assert_eq!(state.notice_text(), "previo");
        assert!(state.queue.is_empty());
    }

    #[test]
    fn terminado_avisas_sin_cola_pendiente() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        queue.set_done(id, "/tmp/aaa.mp3".into());
        let mut state = state_with(queue);
        state.start_next();
        assert_eq!(state.notice_text(), "Terminado. 1 descarga(s) en ~/Musica");
    }

    #[test]
    fn el_resumen_no_cuenta_los_fallidos_como_descargas() {
        // una completada y una fallida: el aviso distingue ambas cosas
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        queue.enqueue("https://youtu.be/bbb", "");
        let id_a = queue.start_next().unwrap();
        queue.set_done(id_a, "/tmp/aaa.mp3".into());
        let id_b = queue.start_next().unwrap();
        queue.set_error(id_b, "no encuentro «yt-dlp»".into());
        let mut state = state_with(queue);
        state.start_next();
        assert_eq!(
            state.notice_text(),
            "Terminado. 1 descarga(s) en ~/Musica · 1 sin completar"
        );

        // solo fallidas: no se anuncia ninguna descarga en ~/Musica
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/ccc", "");
        let id = queue.start_next().unwrap();
        queue.set_error(id, "algo se rompió".into());
        let mut state = state_with(queue);
        state.start_next();
        assert_eq!(
            state.notice_text(),
            "Terminado. 1 descarga(s) sin completar"
        );
    }

    #[test]
    fn resultados_y_seleccion() {
        let mut state = state_with(Queue::new());
        state.results = sample_results();
        state.results_visible = true;
        state.focus = Focus::Results;
        state.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(state.highlight, 1);
        state.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(state.highlight, 0);
        // Enter descarga el resaltado y vuelve a la entrada
        state.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!state.results_visible);
        assert_eq!(state.focus, Focus::Input);
        assert_eq!(state.notice_text(), "En cola: Canción uno");
        assert_eq!(state.queue.len(), 1);
        // escribir con la lista enfocada vuelve a la caja de entrada
        state.results = sample_results();
        state.results_visible = true;
        state.focus = Focus::Results;
        state.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert!(!state.results_visible);
        assert_eq!(state.focus, Focus::Input);
        assert_eq!(state.input, "x");
    }

    #[test]
    fn atajos_globales() {
        let mut state = state_with(Queue::new());
        state.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL));
        assert!(state.should_quit);

        let mut state = state_with(Queue::new());
        state.input = "hola".to_string();
        state.cursor = 4;
        state.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(state.input, "");
        assert_eq!(state.notice_text(), "");
        assert_eq!(state.focus, Focus::Input);

        let mut state = state_with(Queue::new());
        state.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(state.notice_text(), "No hay ninguna descarga que cancelar.");

        let mut state = state_with(Queue::new());
        state.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert_eq!(
            state.notice_text(),
            "No hay trabajos fallados que reintentar."
        );

        let mut state = state_with(Queue::new());
        state.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!(
            state.notice_text(),
            "No hay trabajos terminados que quitar."
        );
    }

    #[test]
    fn cancelar_y_reintentar_desde_teclas() {
        let mut state = state_with(Queue::new());
        state.enqueue("https://youtu.be/aaa", "");
        // hay descarga activa: Ctrl+X la cancela
        state.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(state.notice_text(), "Cancelando la descarga activa…");
        // el hilo supervisor avisará del cancelamiento (como en Python, el
        // «Terminado.» de start_next queda como aviso final: sin descargas
        // completadas, la cola solo tiene la cancelación)
        let id = state.queue.active().unwrap();
        state.apply_event(AppEvent::JobCancelled { id });
        assert_eq!(
            state.notice_text(),
            "Terminado. 1 descarga(s) sin completar"
        );
        assert_eq!(state.queue.find(id).unwrap().status, JobStatus::Cancelled);
        // Ctrl+R la reencola
        state.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert_eq!(
            state.notice_text(),
            "1 trabajo(s) puesto(s) de nuevo en cola."
        );
        assert_eq!(state.queue.find(id).unwrap().status, JobStatus::Downloading);
    }

    #[test]
    fn pausar_y_reanudar_desde_teclas() {
        let mut state = state_with(Queue::new());
        state.enqueue("https://youtu.be/aaa", "");
        let id = state.queue.active().unwrap();
        // Ctrl+P: pide la pausa (la bandera viaja al hilo supervisor)
        state.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert_eq!(state.notice_text(), "Pausando la descarga…");
        assert!(state.queue.find(id).unwrap().pause.load(Ordering::Relaxed));
        // el supervisor confirma: yt-dlp quedó detenido con SIGSTOP
        state.apply_event(AppEvent::JobPaused { id });
        assert_eq!(state.queue.find(id).unwrap().status, JobStatus::Paused);
        assert_eq!(state.notice_text(), "Descarga pausada · Ctrl+P la reanuda.");
        // la bandera sigue activa: el hilo de descarga no debe recibir un
        // SIGCONT hasta el segundo Ctrl+P
        assert!(state.queue.find(id).unwrap().pause.load(Ordering::Relaxed));
        // Ctrl+P otra vez: reanuda (la bandera se limpia; el hilo hace SIGCONT)
        state.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert_eq!(state.notice_text(), "Reanudando la descarga…");
        assert!(!state.queue.find(id).unwrap().pause.load(Ordering::Relaxed));
        assert_eq!(state.queue.find(id).unwrap().status, JobStatus::Downloading);
    }

    #[test]
    fn la_pausa_de_cola_espera_a_que_se_reanude() {
        let mut state = state_with(Queue::new());
        // Ctrl+P sin nada activo: la cola queda en pausa
        state.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert_eq!(state.notice_text(), "Cola en pausa · Ctrl+P la reanuda.");
        // un enlace nuevo se encola pero no arranca con la pausa puesta
        state.enqueue("https://youtu.be/aaa", "");
        let id = state.queue.jobs()[0].id;
        assert_eq!(state.queue.find(id).unwrap().status, JobStatus::Queued);
        // Ctrl+P la suelta: el trabajo arranca solo
        state.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert_eq!(state.notice_text(), "Cola reanudada.");
        assert_eq!(state.queue.find(id).unwrap().status, JobStatus::Downloading);
    }

    #[test]
    fn cancelar_sobre_una_pausa_y_ctrl_p_sin_descarga() {
        // sin descarga activa, Ctrl+P pone la cola en pausa
        let mut state = state_with(Queue::new());
        state.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert_eq!(state.notice_text(), "Cola en pausa · Ctrl+P la reanuda.");

        // Ctrl+X sobre una pausa: cancela y queda como cancelada
        let mut state = state_with(Queue::new());
        state.enqueue("https://youtu.be/aaa", "");
        let id = state.queue.active().unwrap();
        state.apply_event(AppEvent::JobPaused { id });
        state.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(state.notice_text(), "Cancelando la descarga activa…");
        state.apply_event(AppEvent::JobCancelled { id });
        assert_eq!(state.queue.find(id).unwrap().status, JobStatus::Cancelled);
        // el aviso final lo pone start_next: una cancelación no es una
        // descarga completada y el resumen debe decirlo
        assert_eq!(
            state.notice_text(),
            "Terminado. 1 descarga(s) sin completar"
        );
    }

    #[test]
    fn persiste_la_cola_y_registra_el_historial() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_with_persist(Queue::new(), true, dir.path().to_path_buf());
        state.enqueue("https://youtu.be/aaa", "Canción");
        let id = state.queue.active().unwrap();

        // al guardar aparece estado.toml con el trabajo pendiente
        state.maybe_save();
        let cargados = state::load_estado(&state.rutas.estado).unwrap();
        assert_eq!(cargados.len(), 1);
        assert_eq!(cargados[0].estado, state::EstadoGuardado::Pendiente);

        // sin cambios no se reescribe (el snapshot no cambia)
        let antes = std::fs::read_to_string(&state.rutas.estado).unwrap();
        state.maybe_save();
        let despues = std::fs::read_to_string(&state.rutas.estado).unwrap();
        assert_eq!(antes, despues);

        // un resultado queda anotado en historial.jsonl
        state.apply_event(AppEvent::JobDone {
            id,
            path: "/tmp/aaa.mp3".into(),
        });
        state.maybe_save();
        assert_eq!(state::history_len(&state.rutas.historial).unwrap(), 1);
        let cargados = state::load_estado(&state.rutas.estado).unwrap();
        assert_eq!(cargados[0].estado, state::EstadoGuardado::Completada);
    }

    #[test]
    fn progreso_muestra_estado() {
        let mut state = state_with(Queue::new());
        state.enqueue("https://youtu.be/aaa", "");
        let id = state.queue.active().unwrap();
        state.apply_event(AppEvent::JobProgress {
            id,
            progress: Progress {
                status: ProgressStatus::Downloading,
                percent: 42.0,
                speed: "1.2MiB/s".to_string(),
                eta: "0:04".to_string(),
                title: "Título real".to_string(),
            },
        });
        let job = state.queue.find(id).unwrap();
        assert_eq!(job.title, "Título real");
        assert_eq!(
            state.status_lines[&id],
            "  42 %  ·  1.2MiB/s  ·  faltan 0:04"
        );
        // la conversión muestra su texto propio
        state.apply_event(AppEvent::JobProgress {
            id,
            progress: Progress {
                status: ProgressStatus::Converting,
                percent: 100.0,
                speed: String::new(),
                eta: String::new(),
                title: String::new(),
            },
        });
        assert_eq!(
            state.status_lines[&id],
            "Convirtiendo y añadiendo carátula…"
        );
    }

    #[test]
    fn busqueda_obsoleta_se_ignora() {
        let mut state = state_with(Queue::new());
        state.search_seq = 5;
        state.apply_event(AppEvent::SearchDone {
            seq: 4,
            result: Ok(sample_results()),
        });
        assert!(!state.results_visible);
        // la vigente sí se muestra
        state.apply_event(AppEvent::SearchDone {
            seq: 5,
            result: Ok(sample_results()),
        });
        assert!(state.results_visible);
        assert_eq!(state.focus, Focus::Results);
        assert_eq!(state.notice_text(), "2 resultados · Enter para descargar.");
    }

    #[test]
    fn busqueda_vacia_y_error() {
        let mut state = state_with(Queue::new());
        state.search_seq = 1;
        state.apply_event(AppEvent::SearchDone {
            seq: 1,
            result: Ok(vec![]),
        });
        assert_eq!(
            state.notice_text(),
            "Sin resultados. Prueba con otras palabras."
        );

        state.search_seq = 2;
        state.apply_event(AppEvent::SearchDone {
            seq: 2,
            result: Err("ERROR: rojo".to_string()),
        });
        assert!(state
            .notice_text()
            .starts_with("No pude buscar: ERROR: rojo"));
    }

    #[test]
    fn pantalla_se_construye_sin_reventar() {
        let mut state = state_with(Queue::new());
        state.enqueue("https://youtu.be/aaa", "");
        let id = state.queue.active().unwrap();
        state.apply_event(AppEvent::JobProgress {
            id,
            progress: Progress {
                status: ProgressStatus::Downloading,
                percent: 30.0,
                speed: "1MiB/s".to_string(),
                eta: "0:09".to_string(),
                title: String::new(),
            },
        });
        state.results = sample_results();
        state.results_visible = true;
        let lines = state.build_screen(80, 24);
        assert_eq!(lines.len(), 24);
        for line in &lines {
            let width: usize = line
                .spans
                .iter()
                .map(|span| span.content.chars().count())
                .sum();
            assert!(width <= 80, "línea demasiado ancha: {width}");
        }
        // con la cola vacía también encaja
        let state = state_with(Queue::new());
        let lines = state.build_screen(40, 10);
        assert_eq!(lines.len(), 10);
        // muchos trabajos: se recortan y avisa de los que faltan
        let mut queue = Queue::new();
        for index in 0..20 {
            queue.enqueue(&format!("https://youtu.be/{index}"), "");
        }
        let state = state_with(queue);
        let lines = state.build_screen(60, 12);
        assert_eq!(lines.len(), 12);
        assert!(lines.iter().any(|line| line
            .spans
            .iter()
            .any(|span| span.content.contains("trabajo(s) más arriba"))));
    }

    #[test]
    fn estado_de_los_trabajos() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        let state = state_with(queue);
        // en cola → "En cola…"; descarga sin progreso → "Preparando…"
        let job = state.queue.find(id).unwrap();
        assert_eq!(status_text(&state, job), "Preparando…");
        // terminado → ✓ archivo
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        queue.set_done(id, "/tmp/cancion.mp3".into());
        let state = state_with(queue);
        let job = state.queue.find(id).unwrap();
        assert_eq!(status_text(&state, job), "✓ cancion.mp3");
    }

    #[test]
    fn edicion_readline_con_teclas() {
        let mut state = state_with(Queue::new());
        for c in "hola mundo".chars() {
            state.insert_char(c);
        }
        // Ctrl+A → inicio; Ctrl+E → final
        state.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        assert_eq!(state.cursor, 0);
        state.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
        assert_eq!(state.cursor, 10);
        // Alt+B → principio de la palabra anterior; Alt+F → final de la siguiente
        state.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT));
        assert_eq!(state.cursor, 5); // antes de «mundo»
        state.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::ALT));
        assert_eq!(state.cursor, 10); // tras «mundo»
                                      // Ctrl+K corta hasta el final (cursor tras «hola»)
        state.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        state.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::ALT));
        // Alt+F desde el inicio llega al final de «hola» (índice 4)
        assert_eq!(state.cursor, 4);
        state.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        state.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        assert_eq!(state.input, "hola ");
        assert_eq!(state.cursor, 5);
        // Ctrl+U borra hasta el principio
        state.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(state.input, "");
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn saltos_de_palabra_en_una_url() {
        let mut state = state_with(Queue::new());
        let url = "https://youtu.be/abc";
        for c in url.chars() {
            state.insert_char(c);
        }
        // desde el final: Alt+B salta la palabra «abc» entera
        state.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT));
        assert_eq!(state.cursor, 17); // inicio de «abc»
        state.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::ALT));
        assert_eq!(state.cursor, url.chars().count()); // de vuelta al final
                                                       // bordes: Alt+B en el principio no revienta
        state.move_cursor_home();
        state.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT));
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn saneado_de_pegado() {
        // secuencias ANSI fuera, saltos de línea y tabs → espacios simples
        assert_eq!(
            sanitize_paste("lo\u{1b}[31mfi\u{1b}[0m\nhip hop"),
            "lofi hip hop"
        );
        assert_eq!(sanitize_paste("a\tb\r\nc"), "a b c");
        // espacios repetidos alrededor de un salto colapsan a uno
        assert_eq!(sanitize_paste("a \n b"), "a b");
        // sin texto: vacío
        assert_eq!(sanitize_paste("\u{1b}[2J"), "");
        // texto normal intacto
        assert_eq!(sanitize_paste("búscralo"), "búscralo");
    }

    #[test]
    fn pegar_enlaces_la_encola_directamente() {
        let mut state = state_with(Queue::new());
        state.handle_paste("https://youtu.be/aaa\nhttps://youtu.be/bbb\n");
        assert_eq!(state.input, "");
        assert_eq!(state.notice_text(), "2 enlace(s) pegado(s) a la cola.");
        assert_eq!(state.queue.len(), 2);
        // duplicados dentro del propio pegado
        state.handle_paste("https://youtu.be/aaa https://youtu.be/ccc");
        assert_eq!(
            state.notice_text(),
            "1 enlace(s) pegado(s) a la cola. 1 duplicado(s) ignorado(s)."
        );
        assert_eq!(state.queue.len(), 3);
    }

    #[test]
    fn pegar_texto_se_inserta_limpio() {
        let mut state = state_with(Queue::new());
        state.handle_paste("lofi \u{1b}[1mhip hop");
        assert_eq!(state.input, "lofi hip hop");
        // un pegado sin texto útil no toca nada
        state.notice = plain_notice("previo");
        state.handle_paste("\u{1b}[2J");
        assert_eq!(state.notice_text(), "previo");
        // con la lista de resultados enfocada, se vuelve a la caja de entrada
        state.results = sample_results();
        state.results_visible = true;
        state.focus = Focus::Results;
        state.handle_paste("mas busca");
        assert!(!state.results_visible);
        assert_eq!(state.focus, Focus::Input);
        assert_eq!(state.input, "lofi hip hopmas busca");
    }

    #[test]
    fn la_entrada_se_desplaza_con_el_cursor() {
        let mut state = state_with(Queue::new());
        // texto largo con el cursor al final: «…» a la izquierda y todo cabe
        state.input = "https://youtu.be/".repeat(5);
        state.move_cursor_end();
        let line = state.input_line(40);
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.starts_with("  > …"), "indicador de scroll: {text}");
        assert!(text.chars().count() <= 40, "demasiado ancho: {text}");
        // el bloque del cursor se dibuja dentro de la línea
        let bloques = line
            .spans
            .iter()
            .filter(|s| s.style.bg == Some(CYAN))
            .count();
        assert_eq!(bloques, 1, "el cursor debe quedar visible: {text}");
        // texto corto: todo visible y sin indicador
        state.input = "hola".to_string();
        state.cursor = 2;
        let line = state.input_line(40);
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(text, "  > hola");
    }

    #[test]
    fn pie_muestra_los_atajos_de_edicion() {
        let state = state_with(Queue::new());
        let lines = state.footer_lines(80);
        assert_eq!(lines.len(), 2);
        let second: String = lines[1].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(second.contains("Ctrl+A/E"));
        assert!(second.contains("Ctrl+K/U"));
        assert!(second.contains("Alt+B/F"));
        let first: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(first.contains("Ctrl+Q"));
    }
}
