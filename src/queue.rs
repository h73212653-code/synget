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
    Done,
    Error,
    Cancelled,
}

impl JobStatus {
    pub fn label(&self) -> &'static str {
        match self {
            JobStatus::Queued => "En cola…",
            JobStatus::Downloading => "descargando",
            JobStatus::Done => "terminado",
            JobStatus::Error => "error",
            JobStatus::Cancelled => "cancelada",
        }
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

pub struct Queue {
    jobs: Vec<Job>,
    next_id: usize,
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
        let duplicated = self.jobs.iter().any(|job| {
            job.url == url && matches!(job.status, JobStatus::Queued | JobStatus::Downloading)
        });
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
        });
        Some(id)
    }

    /// Trabajo en descarga activa (si hay), por la política serial.
    pub fn active(&self) -> Option<usize> {
        self.jobs
            .iter()
            .find(|job| job.status == JobStatus::Downloading)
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

    /// Ctrl+X: cancela la descarga activa o el primer trabajo en cola.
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
        }
    }

    pub fn set_error(&mut self, id: usize, error: String) {
        if let Some(job) = self.find_mut(id) {
            job.status = JobStatus::Error;
            job.error = error;
        }
    }

    pub fn set_cancelled(&mut self, id: usize) {
        if let Some(job) = self.find_mut(id) {
            job.status = JobStatus::Cancelled;
            job.cancel_requested = false;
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
    }
}
