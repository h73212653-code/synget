//! Estado de la sesión entre arranques (v2.2.0 «Memoria y control»).
//!
//! Dos archivos viven junto al config.toml (misma carpeta XDG):
//!
//! - `estado.toml`: fotografía de la cola al salir. Al reabrir SYNGET los
//!   trabajos pendientes se reanudan y los terminados/fallados/cancelados
//!   siguen visibles (Ctrl+W los limpia).
//! - `historial.jsonl`: registro *append-only*, una línea JSON por resultado
//!   de descarga (completada, fallida o cancelada). Nadie lo borra nunca;
//!   `--doctor --json` reporta cuántas entradas tiene.
//!
//! Este módulo hace la serialización (lógica pura + algo de IO con rutas
//! inyectables) para poder probarlo todo sin tocar el home del usuario.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use toml::{Table, Value as TomlValue};

use crate::queue::{Job, JobStatus, Queue};

/// Versión del formato de `estado.toml` (para migraciones futuras).
pub const ESTADO_VERSION: i64 = 1;
/// Tope de trabajos guardados en `estado.toml`: se conservan los últimos.
pub const MAX_TRABAJOS: usize = 200;

/// Las rutas de estado, dentro de la carpeta de datos de SYNGET.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RutasEstado {
    pub estado: PathBuf,
    pub historial: PathBuf,
}

impl RutasEstado {
    /// Rutas dentro de `dir` (típicamente `~/.config/synget`).
    pub fn en(dir: &Path) -> Self {
        RutasEstado {
            estado: dir.join("estado.toml"),
            historial: dir.join("historial.jsonl"),
        }
    }
}

/// Estado de un trabajo tal como se guarda en disco.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EstadoGuardado {
    /// En cola, descargando o pausada: al reanudar la sesión se reencola.
    Pendiente,
    Completada,
    Fallida,
    Cancelada,
}

impl EstadoGuardado {
    pub fn de_job(status: JobStatus) -> Self {
        match status {
            JobStatus::Queued | JobStatus::Downloading | JobStatus::Paused => {
                EstadoGuardado::Pendiente
            }
            JobStatus::Done => EstadoGuardado::Completada,
            JobStatus::Error => EstadoGuardado::Fallida,
            JobStatus::Cancelled => EstadoGuardado::Cancelada,
        }
    }

    pub fn a_job(&self) -> JobStatus {
        match self {
            EstadoGuardado::Pendiente => JobStatus::Queued,
            EstadoGuardado::Completada => JobStatus::Done,
            EstadoGuardado::Fallida => JobStatus::Error,
            EstadoGuardado::Cancelada => JobStatus::Cancelled,
        }
    }

    pub fn is_pending(&self) -> bool {
        matches!(self, EstadoGuardado::Pendiente)
    }

    fn clave(&self) -> &'static str {
        match self {
            EstadoGuardado::Pendiente => "pendiente",
            EstadoGuardado::Completada => "completada",
            EstadoGuardado::Fallida => "fallida",
            EstadoGuardado::Cancelada => "cancelada",
        }
    }

    fn de_clave(texto: &str) -> Option<Self> {
        match texto {
            "pendiente" => Some(EstadoGuardado::Pendiente),
            "completada" => Some(EstadoGuardado::Completada),
            "fallida" => Some(EstadoGuardado::Fallida),
            "cancelada" => Some(EstadoGuardado::Cancelada),
            _ => None,
        }
    }
}

/// Un trabajo serializado (lo que vive en `estado.toml`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuardadoJob {
    pub id: usize,
    pub url: String,
    pub titulo: String,
    pub estado: EstadoGuardado,
    pub ruta: Option<PathBuf>,
    pub error: String,
}

impl GuardadoJob {
    /// Snapshot de un trabajo de la cola en vivo.
    pub fn de_job(job: &Job) -> Self {
        GuardadoJob {
            id: job.id,
            url: job.url.clone(),
            titulo: job.title.clone(),
            estado: EstadoGuardado::de_job(job.status),
            ruta: job.path.clone(),
            error: job.error.clone(),
        }
    }

    /// Trabajo listo para la cola: banderas frescas y progreso a cero.
    pub fn a_job(&self) -> Job {
        Job {
            id: self.id,
            url: self.url.clone(),
            title: self.titulo.clone(),
            status: self.estado.a_job(),
            path: self.ruta.clone(),
            error: self.error.clone(),
            percent: 0.0,
            speed: String::new(),
            eta: String::new(),
            cancel_requested: false,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            pause_at: None,
        }
    }
}

/// Una línea de `historial.jsonl`: el resultado final de una descarga.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntradaHistorial {
    /// Segundos desde la época Unix.
    pub ts: i64,
    /// «completada», «fallida» o «cancelada».
    pub accion: &'static str,
    pub url: String,
    pub titulo: String,
    pub ruta: Option<String>,
    pub error: String,
}

impl EntradaHistorial {
    /// Entrada con marca de tiempo actual.
    pub fn nueva(
        accion: &'static str,
        url: &str,
        titulo: &str,
        ruta: Option<&Path>,
        error: &str,
    ) -> Self {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|delta| delta.as_secs() as i64)
            .unwrap_or(0);
        EntradaHistorial {
            ts,
            accion,
            url: url.to_string(),
            titulo: titulo.to_string(),
            ruta: ruta.map(|path| path.to_string_lossy().into_owned()),
            error: error.to_string(),
        }
    }

    fn a_json(&self) -> Value {
        serde_json::json!({
            "ts": self.ts,
            "accion": self.accion,
            "url": self.url,
            "titulo": self.titulo,
            "ruta": self.ruta,
            "error": self.error,
        })
    }
}

fn ahora() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_secs() as i64)
        .unwrap_or(0)
}

/// Serializa la cola al texto de `estado.toml`. `actualizado` es la marca de
/// tiempo (segundos Unix) que se anota en el archivo.
pub fn estado_text(jobs: &[Job], actualizado: i64) -> std::io::Result<String> {
    let guardados: Vec<GuardadoJob> = jobs
        .iter()
        .rev()
        .take(MAX_TRABAJOS)
        .map(GuardadoJob::de_job)
        .rev()
        .collect();

    let mut trabajos = Vec::with_capacity(guardados.len());
    for guardado in &guardados {
        let mut tabla = Table::new();
        tabla.insert("id".to_string(), TomlValue::Integer(guardado.id as i64));
        tabla.insert("url".to_string(), TomlValue::String(guardado.url.clone()));
        tabla.insert(
            "titulo".to_string(),
            TomlValue::String(guardado.titulo.clone()),
        );
        tabla.insert(
            "estado".to_string(),
            TomlValue::String(guardado.estado.clave().to_string()),
        );
        if let Some(ruta) = &guardado.ruta {
            tabla.insert(
                "ruta".to_string(),
                TomlValue::String(ruta.to_string_lossy().into_owned()),
            );
        }
        if !guardado.error.is_empty() {
            tabla.insert(
                "error".to_string(),
                TomlValue::String(guardado.error.clone()),
            );
        }
        trabajos.push(TomlValue::Table(tabla));
    }

    let mut raiz = Table::new();
    raiz.insert("version".to_string(), TomlValue::Integer(ESTADO_VERSION));
    raiz.insert("actualizado".to_string(), TomlValue::Integer(actualizado));
    raiz.insert("trabajos".to_string(), TomlValue::Array(trabajos));

    toml::to_string(&raiz).map_err(|err| std::io::Error::other(err.to_string()))
}

/// Clave de comparación: el texto sin marca de tiempo, para detectar si la
/// cola cambió desde el último guardado (la usa la interfaz).
pub fn estado_clave(jobs: &[Job]) -> std::io::Result<String> {
    estado_text(jobs, 0)
}

/// Guarda la cola en `estado.toml` (escritura atómica: temporal + rename).
pub fn save_estado(path: &Path, jobs: &[Job]) -> std::io::Result<()> {
    let texto = estado_text(jobs, ahora())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Escritura atómica: nadie debe encontrar medio archivo si caemos a mitad.
    let temporal = format!("{}.tmp", path.display());
    std::fs::write(&temporal, texto)?;
    std::fs::rename(&temporal, path)
}

/// Carga la cola guardada. Si el archivo no existe, lista vacía; si está
/// corrupto, error (la interfaz arranca limpia y lo cuenta).
pub fn load_estado(path: &Path) -> std::io::Result<Vec<GuardadoJob>> {
    let contenido = match std::fs::read_to_string(path) {
        Ok(contenido) => contenido,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let raiz: Table = contenido.parse().map_err(|err| {
        std::io::Error::new(
            ErrorKind::InvalidData,
            format!("estado.toml ilegible ({err})"),
        )
    })?;
    let version = raiz
        .get("version")
        .and_then(TomlValue::as_integer)
        .unwrap_or(0);
    if version > ESTADO_VERSION {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            format!(
                "estado.toml es de una versión más nueva ({} > {})",
                version, ESTADO_VERSION
            ),
        ));
    }
    let Some(TomlValue::Array(trabajos)) = raiz.get("trabajos") else {
        return Ok(Vec::new());
    };

    let mut guardados = Vec::new();
    for trabajo in trabajos {
        let Some(tabla) = trabajo.as_table() else {
            continue; // entrada rara: se descarta
        };
        let Some(id) = tabla.get("id").and_then(TomlValue::as_integer) else {
            continue;
        };
        let Some(TomlValue::String(url)) = tabla.get("url") else {
            continue;
        };
        let Some(TomlValue::String(estado)) = tabla.get("estado") else {
            continue;
        };
        let Some(estado) = EstadoGuardado::de_clave(estado) else {
            continue;
        };
        let texto = |clave: &str| -> String {
            tabla
                .get(clave)
                .and_then(TomlValue::as_str)
                .unwrap_or("")
                .to_string()
        };
        let ruta = tabla
            .get("ruta")
            .and_then(TomlValue::as_str)
            .filter(|ruta| !ruta.is_empty())
            .map(PathBuf::from);
        guardados.push(GuardadoJob {
            id: id as usize,
            url: url.clone(),
            titulo: texto("titulo"),
            estado,
            ruta,
            error: texto("error"),
        });
    }
    Ok(guardados)
}

/// Restaura la cola desde el estado guardado. Los pendientes se reanudarán;
/// los terminados/fallados/cancelados siguen visibles hasta Ctrl+W.
/// Devuelve cuántos trabajos quedaron pendientes de empezar.
pub fn restore(queue: &mut Queue, guardados: Vec<GuardadoJob>) -> usize {
    let pendientes = guardados
        .iter()
        .filter(|guardado| guardado.estado.is_pending())
        .count();
    for guardado in guardados {
        queue.restore(guardado.a_job());
    }
    pendientes
}

/// Añade una línea al `historial.jsonl` (nunca falla la sesión por esto:
/// el llamador ignora el error).
pub fn append_history(path: &Path, entrada: &EntradaHistorial) -> std::io::Result<()> {
    use std::io::Write;
    let mut archivo = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(archivo, "{}", entrada.a_json())
}

/// Cuántas entradas tiene el historial (0 si no existe).
pub fn history_len(path: &Path) -> std::io::Result<usize> {
    let contenido = match std::fs::read_to_string(path) {
        Ok(contenido) => contenido,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err),
    };
    Ok(contenido
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn job(id: usize, url: &str, status: JobStatus) -> Job {
        Job {
            id,
            url: url.to_string(),
            title: format!("Título {id}"),
            status,
            path: None,
            error: String::new(),
            percent: 0.0,
            speed: String::new(),
            eta: String::new(),
            cancel_requested: false,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            pause_at: None,
        }
    }

    #[test]
    fn ida_y_vuelta_de_la_cola() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("estado.toml");

        let mut cola = Queue::new();
        cola.enqueue("https://youtu.be/aaa", "Canción con «comillas» y \\ barra"); // id 1: pendiente
        cola.enqueue("https://youtu.be/bbb", ""); // id 2: terminada
        cola.set_done(2, "/home/user/Música/b.mp3".into());
        cola.enqueue("https://youtu.be/ccc", ""); // id 3: fallida
        cola.set_error(3, "ERROR: rojo".to_string());
        cola.enqueue("https://youtu.be/ddd", ""); // id 4: cancelada
        cola.find_mut(4).unwrap().status = JobStatus::Cancelled;

        save_estado(&path, cola.jobs()).unwrap();
        let cargados = load_estado(&path).unwrap();
        assert_eq!(cargados.len(), 4);
        assert_eq!(cargados[0].estado, EstadoGuardado::Pendiente);
        // el título con comillas y barra sobrevive a la serialización
        assert!(cargados[0].titulo.contains("comillas"));
        assert!(cargados[0].titulo.contains('\\'));
        assert_eq!(cargados[1].estado, EstadoGuardado::Completada);
        assert_eq!(
            cargados[1].ruta.as_deref(),
            Some(Path::new("/home/user/Música/b.mp3")),
            "la ruta se conserva"
        );
        assert_eq!(cargados[2].estado, EstadoGuardado::Fallida);
        assert_eq!(cargados[2].error, "ERROR: rojo");
        assert_eq!(cargados[3].estado, EstadoGuardado::Cancelada);

        // restaurar: el pendiente sigue en cola, el resto conserva su estado
        let mut nueva = Queue::new();
        let pendientes = restore(&mut nueva, cargados);
        assert_eq!(pendientes, 1);
        assert_eq!(nueva.len(), 4);
        assert_eq!(nueva.next_id(), 5);
        assert_eq!(nueva.find(1).unwrap().status, JobStatus::Queued);
        assert_eq!(nueva.find(2).unwrap().status, JobStatus::Done);
        assert_eq!(nueva.find(3).unwrap().status, JobStatus::Error);
        assert_eq!(nueva.find(4).unwrap().status, JobStatus::Cancelled);
        // banderas frescas
        assert!(!nueva.find(1).unwrap().cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn estado_ausente_es_cola_vacia() {
        let dir = tempfile::tempdir().unwrap();
        let cargados = load_estado(&dir.path().join("no-existe.toml")).unwrap();
        assert!(cargados.is_empty());
        assert_eq!(history_len(&dir.path().join("no-existe.jsonl")).unwrap(), 0);
    }

    #[test]
    fn estado_corrupto_da_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("estado.toml");
        std::fs::write(&path, "esto no = es [toml").unwrap();
        assert!(load_estado(&path).is_err());
        // entradas raras se descartan sin reventar
        std::fs::write(
            &path,
            "version = 1\ntrabajos = [{ id = 1 }, { id = 2, url = \"u\", estado = \"raro\" }]\n",
        )
        .unwrap();
        assert!(load_estado(&path).unwrap().is_empty());
    }

    #[test]
    fn version_futura_se_rechaza() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("estado.toml");
        std::fs::write(&path, "version = 99\n").unwrap();
        let error = load_estado(&path).unwrap_err();
        assert!(error.to_string().contains("más nueva"));
    }

    #[test]
    fn tope_de_trabajos_guardados() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("estado.toml");
        let cola: Vec<Job> = (0..(MAX_TRABAJOS + 50))
            .map(|index| {
                job(
                    index + 1,
                    &format!("https://youtu.be/{index}"),
                    JobStatus::Queued,
                )
            })
            .collect();
        save_estado(&path, &cola).unwrap();
        let cargados = load_estado(&path).unwrap();
        assert_eq!(cargados.len(), MAX_TRABAJOS);
        // se conservan los últimos (los más recientes: ids 51 en adelante)
        assert_eq!(cargados.first().unwrap().id, 51);
        assert_eq!(cargados.last().unwrap().id, MAX_TRABAJOS + 50);
    }

    #[test]
    fn historial_append_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("historial.jsonl");
        let una = EntradaHistorial::nueva(
            "completada",
            "https://youtu.be/aaa",
            "Canción",
            Some(Path::new("/home/user/a.mp3")),
            "",
        );
        append_history(&path, &una).unwrap();
        let otra = EntradaHistorial::nueva("fallida", "https://youtu.be/bbb", "", None, "rojo");
        append_history(&path, &otra).unwrap();
        assert_eq!(history_len(&path).unwrap(), 2);

        // cada línea es JSON válido con su forma
        let contenido = std::fs::read_to_string(&path).unwrap();
        let lineas: Vec<Value> = contenido
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lineas[0]["accion"], "completada");
        assert_eq!(lineas[0]["ruta"], "/home/user/a.mp3");
        assert!(lineas[0]["ts"].as_i64().unwrap() > 0);
        assert_eq!(lineas[1]["accion"], "fallida");
        assert_eq!(lineas[1]["error"], "rojo");
        assert!(lineas[1]["ruta"].is_null());
    }

    #[test]
    fn rutas_dentro_de_la_carpeta_de_datos() {
        let rutas = RutasEstado::en(Path::new("/home/user/.config/synget"));
        assert_eq!(
            rutas.estado,
            PathBuf::from("/home/user/.config/synget/estado.toml")
        );
        assert_eq!(
            rutas.historial,
            PathBuf::from("/home/user/.config/synget/historial.jsonl")
        );
    }
}
