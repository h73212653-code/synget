//! SYNGET · descarga música de YouTube al terminal, escrita en Rust.
//!
//! Los módulos espejean la estructura del proyecto:
//! [`config`] carga y valida la configuración, [`errors`] clasifica fallos,
//! [`doctor`] diagnostica el entorno, [`downloader`] habla con yt-dlp,
//! [`process_ctl`] detiene/pausa/mata cada proceso de descarga sin leer
//! `/proc` (grupos en unix, jobs en Windows), [`queue`] gestiona la cola de
//! descargas, [`state`] guarda la sesión entre arranques y [`app`] dibuja la
//! interfaz.

/// Versión de SYNGET (la misma que reporta `--version`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod app;
pub mod cli;
pub mod config;
pub mod doctor;
pub mod downloader;
pub mod errors;
pub mod process_ctl;
pub mod queue;
pub mod state;
pub mod util;
