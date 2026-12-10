//! La cola de descargas: deduplicación, estados y acciones de la interfaz.
//!
//! Decisión intencional: la cola descarga SIEMPRE de una en una. Es más
//! simple, más fiable y más amable con YouTube y con el disco; además, con
//! una sola activa el progreso se lee mejor. Paralelizar complicaría
//! cancelaciones, reintentos y el orden de los archivos.
//!
//! Este módulo es lógica pura (sin IO ni hilos) para poder probarlo todo.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Downloading,
    /// Pausada por el usuario (Ctrl+P): yt-dlp quedó detenido y la descarga
    /// se reanudará desde donde iba (yt-dlp conserva el archivo parcial).
    Paused,
    Done,
    Error,
    Cancelled,
}

impl JobStatus {
    pub fn label(&self) -> &'static str {
        match self {
            JobStatus::Queued => "En cola…",
            JobStatus::Downloading => "descargando",
            JobStatus::Paused => "pausada",
            JobStatus::Done => "terminado",
            JobStatus::Error => "error",
            JobStatus::Cancelled => "cancelada",
        }
    }

    /// Estados que cuentan como «pendientes» (bloquean duplicados y se
    /// retoman al reanudar la sesión).
    pub fn is_pending(&self) -> bool {
        matches!(
            self,
            JobStatus::Queued | JobStatus::Downloading | JobStatus::Paused
        )
    }
}

#[derive(Debug)]
pub struct Job {
    pub id: usize,
    pub url: String,
    pub title: String,
    pub status: JobStatus,
    pub path: Option<PathBuf>,
    pub error: String,
    pub percent: f64,
    pub speed: String,
    pub eta: String,
    pub cancel_requested: bool,
    /// Bandera que el hilo de descarga comprueba en cada progreso.
    pub cancel: Arc<AtomicBool>,
    /// Bandera de pausa (Ctrl+P): el hilo detiene yt-dlp y el trabajo
    /// vuelve a [`JobStatus::Paused`].
    pub pause: Arc<AtomicBool>,
    /// Progreso (%) en el momento de pedir la pausa. En unix no hace falta
    /// (el proceso se congela de verdad); en Windows la pausa es «lógica» y
    /// el aviso recuerda dónde se quedó.
    pub pause_at: Option<f64>,
}

/// Resultado de pedir una cancelación (Ctrl+X).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelOutcome {
    /// Hay descarga activa: se pidió cancelar (el hilo matará yt-dlp).
    CancelingActive,
    /// Se canceló un trabajo que aún no había empezado.
    CancelledQueued(usize),
    /// No había nada que cancelar.
    Nothing,
}

/// Resultado de pedir Ctrl+P (`Queue::toggle_pause`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseOutcome {
    /// La pausa (confirmada o solo pedida) quedó deshecha: en unix el hilo
    /// de descarga reanuda el proceso congelado; si hay trabajos en cola,
    /// la interfaz debe intentar arrancar uno.
    Resumed,
    /// Se pidió pausar el trabajo activo. `soft == true` significa que la
    /// plataforma no puede congelar el proceso (Windows): la descarga en
    /// curso seguirá hasta terminar y la cola no arrancará ninguna nueva.
    PauseRequested { soft: bool },
    /// No había descarga activa: se alternó la pausa de la cola; `active`
    /// es su nuevo valor.
    QueuePaused { active: bool },
}

pub struct Queue {
    jobs: Vec<Job>,
    next_id: usize,
    /// Pausa de cola pedida con Ctrl+P: sin descarga activa deja todo en
    /// pausa; en Windows (sin SIGSTOP) además retiene el arranque del
    /// siguiente trabajo cuando el actual termine.
    pausa_pedida: AtomicBool,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub fn new() -> Self {
        Queue {
            jobs: Vec::new(),
            next_id: 1,
            pausa_pedida: AtomicBool::new(false),
        }
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.jobs.len()
    }

    /// Cuántos trabajos terminaron bien (`Done`). El resto de la cola con
    /// estados terminales son errores o cancelaciones: el resumen final las
    /// cuenta aparte para no anunciar descargas que no existen.
    pub fn count_done(&self) -> usize {
        self.jobs
            .iter()
            .filter(|job| job.status == JobStatus::Done)
            .count()
    }

    pub fn find(&self, id: usize) -> Option<&Job> {
        self.jobs.iter().find(|job| job.id == id)
    }

    pub fn find_mut(&mut self, id: usize) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    /// Añade un trabajo a la cola; devuelve `None` si es duplicado de uno
    /// pendiente (en cola o descargándose).
    pub fn enqueue(&mut self, url: &str, title: &str) -> Option<usize> {
        let url = url.trim();
        if url.is_empty() {
            return None;
        }
        let duplicated = self
            .jobs
            .iter()
            .any(|job| job.url == url && job.status.is_pending());
        if duplicated {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.jobs.push(Job {
            id,
            url: url.to_string(),
            title: if title.trim().is_empty() {
                url.to_string()
            } else {
                title.to_string()
            },
            status: JobStatus::Queued,
            path: None,
            error: String::new(),
            percent: 0.0,
            speed: String::new(),
            eta: String::new(),
            cancel_requested: false,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            pause_at: None,
        });
        Some(id)
    }

    /// El mayor id usado (para no repetir ids al restaurar una sesión).
    pub fn next_id(&self) -> usize {
        self.next_id
    }

    /// Carga un trabajo restaurado de una sesión anterior (sin pasar por
    /// [`Queue::enqueue`]: el estado y los ids ya vienen decididos).
    pub fn restore(&mut self, job: Job) {
        self.next_id = self.next_id.max(job.id + 1);
        self.jobs.push(job);
    }

    /// Trabajo en descarga activa (si hay), por la política serial. Una
    /// descarga pausada sigue ocupando el hueco: su hilo de descarga vive
    /// bloqueado dentro de yt-dlp y solo se reanuda con SIGCONT.
    pub fn active(&self) -> Option<usize> {
        self.jobs
            .iter()
            .find(|job| matches!(job.status, JobStatus::Downloading | JobStatus::Paused))
            .map(|job| job.id)
    }

    /// Primer trabajo pendiente de empezar.
    pub fn next_queued(&self) -> Option<usize> {
        self.jobs
            .iter()
            .find(|job| job.status == JobStatus::Queued)
            .map(|job| job.id)
    }

    /// Arranca el siguiente trabajo si no hay ninguno activo.
    /// Devuelve el id arrancado; resetea su banderas de progreso.
    pub fn start_next(&mut self) -> Option<usize> {
        if self.active().is_some() {
            return None;
        }
        let id = self.next_queued()?;
        if let Some(job) = self.find_mut(id) {
            job.status = JobStatus::Downloading;
            job.percent = 0.0;
            job.speed.clear();
            job.eta.clear();
            job.cancel_requested = false;
            job.cancel.store(false, Ordering::Relaxed);
        }
        Some(id)
    }

    /// Ctrl+X: cancela la descarga activa (también la pausada) o el primer
    /// trabajo en cola.
    pub fn cancel(&mut self) -> CancelOutcome {
        if let Some(id) = self.active() {
            if let Some(job) = self.find_mut(id) {
                job.cancel_requested = true;
                job.cancel.store(true, Ordering::Relaxed);
            }
            return CancelOutcome::CancelingActive;
        }
        if let Some(id) = self.next_queued() {
            if let Some(job) = self.find_mut(id) {
                job.status = JobStatus::Cancelled;
                job.error = "Cancelada (no llegó a empezar)".to_string();
            }
            return CancelOutcome::CancelledQueued(id);
        }
        CancelOutcome::Nothing
    }

    /// Ctrl+P con descarga activa: pide la pausa (el hilo de descarga detiene
    /// yt-dlp y notifica [`JobStatus::Paused`]). Devuelve si había activa.
    pub fn pause_active(&mut self) -> bool {
        if let Some(id) = self.active() {
            if let Some(job) = self.find_mut(id) {
                job.pause.store(true, Ordering::Relaxed);
            }
            return true;
        }
        false
    }

    /// Ctrl+P sobre una pausa: la reanuda. El hilo de descarga sigue vivo
    /// dentro de yt-dlp (que quedó detenido con SIGSTOP); el bucle de
    /// descargas continúa el proceso con SIGCONT, sin lanzar nada nuevo.
    pub fn resume_paused(&mut self) -> Option<usize> {
        let id = self
            .jobs
            .iter()
            .find(|job| job.status == JobStatus::Paused)
            .map(|job| job.id)?;
        if let Some(job) = self.find_mut(id) {
            job.status = JobStatus::Downloading;
            job.pause.store(false, Ordering::Relaxed);
        }
        Some(id)
    }

    /// Ctrl+P. Con descarga activa pide la pausa: en unix el hilo de
    /// descarga congela el grupo con SIGSTOP (pausa real); en Windows no se
    /// puede congelar nada y la pausa es «lógica» ([`PauseOutcome::PauseRequested`]
    /// con `soft: true`): el trabajo en curso sigue hasta terminar y la
    /// cola no arrancará ninguno nuevo. Si la bandera de pausa ya estaba
    /// puesta —pedida y aún no confirmada, o nunca confirmable— el segundo
    /// Ctrl+P la suelta y eso cuenta como reanudar.
    ///
    /// Sin descarga activa, la tecla alterna la pausa de la cola.
    ///
    /// `soportada` llega de [`crate::process_ctl::pause_soportada`]: este
    /// módulo no conoce plataformas, se lo cuenta quien llama.
    pub fn toggle_pause(&mut self, soportada: bool) -> PauseOutcome {
        if self.resume_paused().is_some() {
            return PauseOutcome::Resumed;
        }
        if let Some(id) = self.active() {
            if let Some(job) = self.find_mut(id) {
                if job.pause.swap(false, Ordering::Relaxed) {
                    // Pausa pedida y aún no atendida (o que en plataformas
                    // sin SIGSTOP nunca atendería): Ctrl+P la deshecha.
                    self.pausa_pedida.store(false, Ordering::Relaxed);
                    return PauseOutcome::Resumed;
                }
                job.pause.store(true, Ordering::Relaxed);
                if !soportada {
                    job.pause_at = Some(job.percent.clamp(0.0, 100.0));
                    self.pausa_pedida.store(true, Ordering::Relaxed);
                    return PauseOutcome::PauseRequested { soft: true };
                }
                return PauseOutcome::PauseRequested { soft: false };
            }
        }
        let nueva = !self.pausa_pedida.load(Ordering::Relaxed);
        self.pausa_pedida.store(nueva, Ordering::Relaxed);
        PauseOutcome::QueuePaused { active: nueva }
    }

    /// ¿Está activa el flag de pausa de cola? Mientras esté, la interfaz no
    /// arranca trabajos nuevos (`UiState::start_next` lo comprueba).
    pub fn pausa_pedida_activa(&self) -> bool {
        self.pausa_pedida.load(Ordering::Relaxed)
    }

    /// Suelta la pausa de cola sin más (Ctrl+P sobre trabajos ya reanudados:
    /// quedaría el flag colgado y la cola no arrancaría).
    pub fn soltar_pausa(&self) {
        self.pausa_pedida.store(false, Ordering::Relaxed);
    }

    /// La interfaz confirma que yt-dlp quedó detenido (SIGSTOP enviado).
    /// La bandera de pausa SE QUEDA ACTIVADA: el bucle de descargas la ve
    /// cada 100 ms y si la limpiara aquí mandaría SIGCONT al instante. Se
    /// apaga en [`Self::resume_paused`] (el segundo Ctrl+P).
    pub fn set_paused(&mut self, id: usize) {
        if let Some(job) = self.find_mut(id) {
            job.status = JobStatus::Paused;
        }
    }

    /// Al salir de la interfaz: marca la bandera de cancelación en todos los
    /// trabajos sin terminar para que nada siga descargando.
    pub fn cancel_all(&mut self) {
        for job in &mut self.jobs {
            if job.status.is_pending() {
                job.cancel_requested = true;
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Ctrl+R: vuelve a encolar los trabajos fallados o cancelados.
    /// Devuelve cuántos se reintentaron.
    pub fn retry_failed(&mut self) -> usize {
        let mut retried = 0;
        for job in &mut self.jobs {
            if matches!(job.status, JobStatus::Error | JobStatus::Cancelled) {
                job.status = JobStatus::Queued;
                job.error.clear();
                job.percent = 0.0;
                job.speed.clear();
                job.eta.clear();
                job.cancel_requested = false;
                job.cancel.store(false, Ordering::Relaxed);
                job.pause.store(false, Ordering::Relaxed);
                retried += 1;
            }
        }
        retried
    }

    /// Ctrl+W: quita de la cola los trabajos ya terminados.
    /// Devuelve cuántos se quitaron.
    pub fn clear_finished(&mut self) -> usize {
        let before = self.jobs.len();
        self.jobs.retain(|job| {
            !matches!(
                job.status,
                JobStatus::Done | JobStatus::Error | JobStatus::Cancelled
            )
        });
        before - self.jobs.len()
    }

    /// Actualiza el progreso de un trabajo (título incluido si llega nuevo).
    pub fn apply_progress(&mut self, id: usize, title: &str, percent: f64, speed: &str, eta: &str) {
        if let Some(job) = self.find_mut(id) {
            if !title.is_empty() {
                job.title = title.to_string();
            }
            job.percent = percent.clamp(0.0, 100.0);
            job.speed = speed.to_string();
            job.eta = eta.to_string();
        }
    }

    pub fn set_done(&mut self, id: usize, path: PathBuf) {
        if let Some(job) = self.find_mut(id) {
            job.status = JobStatus::Done;
            job.path = Some(path);
            job.percent = 100.0;
            job.error.clear();
            // estado terminal: la bandera de pausa ya no significa nada
            job.pause.store(false, Ordering::Relaxed);
        }
    }

    pub fn set_error(&mut self, id: usize, error: String) {
        if let Some(job) = self.find_mut(id) {
            job.status = JobStatus::Error;
            job.error = error;
            job.pause.store(false, Ordering::Relaxed);
        }
    }

    pub fn set_cancelled(&mut self, id: usize) {
        if let Some(job) = self.find_mut(id) {
            job.status = JobStatus::Cancelled;
            job.cancel_requested = false;
            // una cancelación zanja cualquier pausa pedida sobre el trabajo
            job.pause.store(false, Ordering::Relaxed);
        }
    }

    /// Mapa id→índice para la interfaz (las posiciones cambian al limpiar).
    pub fn index_of(&self, id: usize) -> Option<usize> {
        self.jobs.iter().position(|job| job.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encola_y_deduplica_pendientes() {
        let mut queue = Queue::new();
        assert_eq!(queue.enqueue("https://youtu.be/aaa", ""), Some(1));
        // duplicado en cola → ignorado
        assert_eq!(queue.enqueue("https://youtu.be/aaa", ""), None);
        assert_eq!(queue.enqueue("  https://youtu.be/aaa  ", ""), None);
        // otro enlace distinto → aceptado
        assert_eq!(queue.enqueue("https://youtu.be/bbb", ""), Some(2));
        assert_eq!(queue.len(), 2);
        // vacío → ignorado
        assert_eq!(queue.enqueue("   ", ""), None);
    }

    #[test]
    fn tras_terminar_se_puede_volver_a_encolar() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        queue.set_done(id, "/tmp/aaa.mp3".into());
        // ya terminado: volver a pegarlo genera un trabajo nuevo
        assert_eq!(queue.enqueue("https://youtu.be/aaa", ""), Some(2));
    }

    #[test]
    fn la_pausa_de_cola_se_alternar_con_ctrl_p() {
        // (el bloqueo del arranque mientras hay pausa lo ejerce la interfaz
        // consultando pausa_pedida_activa; ver pruebas de app.rs)
        let mut queue = Queue::new();
        assert!(!queue.pausa_pedida_activa());
        assert_eq!(
            queue.toggle_pause(true),
            PauseOutcome::QueuePaused { active: true }
        );
        assert!(queue.pausa_pedida_activa());
        assert_eq!(
            queue.toggle_pause(true),
            PauseOutcome::QueuePaused { active: false }
        );
        assert!(!queue.pausa_pedida_activa());
        // soltar_pausa es idempotente: repetir el «reanudar» de un trabajo
        // suelto no deja el flag colgado ni lo cambia una vez suelto
        queue.toggle_pause(true);
        queue.soltar_pausa();
        queue.soltar_pausa();
        assert!(!queue.pausa_pedida_activa());
    }

    #[test]
    fn pausa_del_activo_segun_se_pueda_congelar() {
        // unix (con SIGSTOP): pide pausa y deja la cola desbloqueada — el
        // supervisor congelará el proceso; el aviso de «pausada» llega
        // después con set_paused.
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        assert_eq!(
            queue.toggle_pause(true),
            PauseOutcome::PauseRequested { soft: false }
        );
        assert!(queue.find(id).unwrap().pause.load(Ordering::Relaxed));
        assert!(!queue.pausa_pedida_activa());
        // Ctrl+P otra vez sobre la pausa ya confirmada: reanudar
        queue.set_paused(id);
        assert_eq!(queue.toggle_pause(true), PauseOutcome::Resumed);
        assert_eq!(queue.find(id).unwrap().status, JobStatus::Downloading);
        assert!(!queue.find(id).unwrap().pause.load(Ordering::Relaxed));

        // Windows (sin SIGSTOP): pausa «lógica», se anota el progreso
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        queue.apply_progress(id, "T", 42.0, "", "");
        assert_eq!(
            queue.toggle_pause(false),
            PauseOutcome::PauseRequested { soft: true }
        );
        assert_eq!(queue.find(id).unwrap().pause_at, Some(42.0));
        // el trabajo en curso no se puede congelar; Ctrl+P lo suelta todo
        assert_eq!(queue.toggle_pause(false), PauseOutcome::Resumed);
        assert!(!queue.pausa_pedida_activa());
        assert!(!queue.find(id).unwrap().pause.load(Ordering::Relaxed));
    }

    #[test]
    fn los_estados_terminales_limpian_la_pausa() {
        // una pausa pedida sobre el activo que luego termina o se cancela
        // no debe dejar banderas colgadas
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        queue.toggle_pause(true);
        queue.set_done(id, "/tmp/aaa.mp3".into());
        assert!(!queue.find(id).unwrap().pause.load(Ordering::Relaxed));

        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/bbb", "");
        let id = queue.start_next().unwrap();
        queue.toggle_pause(true);
        queue.set_cancelled(id);
        assert!(!queue.find(id).unwrap().pause.load(Ordering::Relaxed));
    }

    #[test]
    fn arranca_de_una_en_una() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        queue.enqueue("https://youtu.be/bbb", "");
        let first = queue.start_next().unwrap();
        assert_eq!(first, 1);
        assert_eq!(queue.find(1).unwrap().status, JobStatus::Downloading);
        // hay activo: no arranca el segundo (política serial)
        assert_eq!(queue.start_next(), None);
        assert_eq!(queue.find(2).unwrap().status, JobStatus::Queued);
        // el activo termina → arranca el siguiente
        queue.set_done(first, "/tmp/aaa.mp3".into());
        let second = queue.start_next().unwrap();
        assert_eq!(second, 2);
    }

    #[test]
    fn cancelar_activa_pone_bandera() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        assert_eq!(queue.cancel(), CancelOutcome::CancelingActive);
        let job = queue.find(id).unwrap();
        assert!(job.cancel_requested);
        assert!(job.cancel.load(Ordering::Relaxed));
        // sigue activa (el hilo aún no mató yt-dlp): pide cancelar otra vez
        assert_eq!(queue.cancel(), CancelOutcome::CancelingActive);
    }

    #[test]
    fn cancelar_trabajo_en_cola() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        queue.enqueue("https://youtu.be/bbb", "");
        // sin activo: cancela el primero en cola
        assert_eq!(queue.cancel(), CancelOutcome::CancelledQueued(1));
        assert_eq!(queue.find(1).unwrap().status, JobStatus::Cancelled);
        // ahora sí hay pendiente: cancela el que queda
        assert_eq!(queue.cancel(), CancelOutcome::CancelledQueued(2));
        assert_eq!(queue.cancel(), CancelOutcome::Nothing);
    }

    #[test]
    fn cancelar_no_toca_el_activo_si_hay_cola() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        queue.enqueue("https://youtu.be/bbb", "");
        let active = queue.start_next().unwrap();
        // con descarga activa, Ctrl+X cancela la activa, no la de cola
        assert_eq!(queue.cancel(), CancelOutcome::CancelingActive);
        assert_eq!(queue.find(active).unwrap().status, JobStatus::Downloading);
        assert_eq!(queue.find(2).unwrap().status, JobStatus::Queued);
    }

    #[test]
    fn reintentar_fallados_y_cancelados() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        queue.enqueue("https://youtu.be/bbb", "");
        queue.enqueue("https://youtu.be/ccc", "");
        let a = queue.start_next().unwrap();
        queue.set_error(a, "ERROR: rojo".to_string());
        queue.find_mut(2).unwrap().status = JobStatus::Cancelled;
        queue.find_mut(3).unwrap().status = JobStatus::Done;
        assert_eq!(queue.retry_failed(), 2);
        assert_eq!(queue.find(1).unwrap().status, JobStatus::Queued);
        assert_eq!(queue.find(1).unwrap().error, "");
        assert_eq!(queue.find(2).unwrap().status, JobStatus::Queued);
        // el terminado no se toca
        assert_eq!(queue.find(3).unwrap().status, JobStatus::Done);
        // nada que reintentar
        queue.set_done(1, "/tmp/a.mp3".into());
        queue.set_done(2, "/tmp/b.mp3".into());
        assert_eq!(queue.retry_failed(), 0);
    }

    #[test]
    fn limpiar_terminados() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        queue.enqueue("https://youtu.be/bbb", "");
        let a = queue.start_next().unwrap();
        queue.set_done(a, "/tmp/aaa.mp3".into());
        queue.find_mut(2).unwrap().status = JobStatus::Error;
        assert_eq!(queue.clear_finished(), 2);
        assert!(queue.is_empty());

        // limpiar sin nada que limpiar no reventar
        assert_eq!(queue.clear_finished(), 0);
    }

    #[test]
    fn progreso_actualiza_titulo_y_valores() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        queue.apply_progress(id, "Título real", 42.5, "1.2MiB/s", "0:04");
        let job = queue.find(id).unwrap();
        assert_eq!(job.title, "Título real");
        assert_eq!(job.percent, 42.5);
        assert_eq!(job.speed, "1.2MiB/s");
        assert_eq!(job.eta, "0:04");
        // porcentaje acotado
        queue.apply_progress(id, "", 150.0, "", "");
        assert_eq!(queue.find(id).unwrap().percent, 100.0);
        // título vacío conserva el anterior
        queue.apply_progress(id, "", 50.0, "", "");
        assert_eq!(queue.find(id).unwrap().title, "Título real");
    }

    #[test]
    fn titulo_por_defecto_es_la_url() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "  ");
        assert_eq!(queue.find(1).unwrap().title, "https://youtu.be/aaa");
    }

    #[test]
    fn etiquetas_de_estado() {
        assert_eq!(JobStatus::Queued.label(), "En cola…");
        assert_eq!(JobStatus::Done.label(), "terminado");
        assert_eq!(JobStatus::Paused.label(), "pausada");
    }

    #[test]
    fn pausar_y_reanudar_conserva_el_hueco_serial() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        queue.enqueue("https://youtu.be/bbb", "");
        let first = queue.start_next().unwrap();
        // Ctrl+P con descarga activa: pide la pausa y la confirma el hilo
        assert!(queue.pause_active());
        assert!(queue.find(first).unwrap().pause.load(Ordering::Relaxed));
        queue.set_paused(first);
        assert_eq!(queue.find(first).unwrap().status, JobStatus::Paused);
        // la bandera de pausa sigue activa hasta el segundo Ctrl+P: si se
        // limpiara aquí, el bucle de descargas mandaría SIGCONT al instante
        assert!(queue.find(first).unwrap().pause.load(Ordering::Relaxed));
        // la pausa ocupa el hueco serial: no arranca la segunda
        assert_eq!(queue.start_next(), None);
        assert_eq!(queue.find(2).unwrap().status, JobStatus::Queued);
        // Ctrl+P de nuevo: reanuda la misma descarga (sin progreso nuevo)
        queue.apply_progress(first, "Título", 42.0, "1MiB/s", "0:05");
        assert_eq!(queue.resume_paused(), Some(first));
        assert_eq!(queue.find(first).unwrap().status, JobStatus::Downloading);
        assert_eq!(queue.find(first).unwrap().percent, 42.0);
        // sin pausadas: no hay nada que reanudar
        assert_eq!(queue.resume_paused(), None);
    }

    #[test]
    fn cancelar_una_pausada_pide_cancelacion() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        queue.pause_active();
        queue.set_paused(id);
        // una pausa cuenta como activa: Ctrl+X pide cancelar (la interfaz
        // además mata el árbol detenido con SIGCONT+SIGKILL)
        assert_eq!(queue.cancel(), CancelOutcome::CancelingActive);
        assert!(queue.find(id).unwrap().cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn cancelar_todo_al_salir() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", ""); // id 1: activa
        queue.enqueue("https://youtu.be/bbb", ""); // id 2: en cola
        queue.enqueue("https://youtu.be/ccc", ""); // id 3: terminado
        let first = queue.start_next().unwrap();
        queue.find_mut(3).unwrap().status = JobStatus::Done;
        queue.cancel_all();
        // lo pendiente pidió cancelación…
        assert!(queue.find(first).unwrap().cancel.load(Ordering::Relaxed));
        assert!(queue.find(2).unwrap().cancel_requested); // el de la cola
                                                          // …y lo terminado no se toca
        assert!(!queue.find(3).unwrap().cancel_requested);
    }

    #[test]
    fn pausada_cuenta_como_pendiente() {
        let mut queue = Queue::new();
        queue.enqueue("https://youtu.be/aaa", "");
        let id = queue.start_next().unwrap();
        queue.pause_active();
        queue.set_paused(id);
        assert!(JobStatus::Paused.is_pending());
        // una URL pausada sigue bloqueando duplicados
        assert_eq!(queue.enqueue("https://youtu.be/aaa", ""), None);
    }

    #[test]
    fn restaurar_actualiza_el_contador_de_ids() {
        let mut queue = Queue::new();
        let job = Job {
            id: 7,
            url: "https://youtu.be/viejo".to_string(),
            title: "Viejo".to_string(),
            status: JobStatus::Queued,
            path: None,
            error: String::new(),
            percent: 0.0,
            speed: String::new(),
            eta: String::new(),
            cancel_requested: false,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            pause_at: None,
        };
        queue.restore(job);
        assert_eq!(queue.next_id(), 8);
        // los ids nuevos no pisan el restaurado
        assert_eq!(queue.enqueue("https://youtu.be/nuevo", ""), Some(8));
    }
}
