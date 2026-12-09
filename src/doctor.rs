//! `synget --doctor`: comprueba que el entorno pueda descargar música.
//!
//! Revisa yt-dlp, ffmpeg, el archivo de configuración y los permisos de la
//! carpeta de destino. Devuelve 0 si todo es correcto y 1 si hay algo que
//! arreglar; cada problema imprime una pista concreta.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::{self, Config};
use crate::downloader;

const VERSION_TIMEOUT_SECS: u64 = 10;

struct Doctor {
    failures: usize,
    warnings: usize,
    color: bool,
}

impl Doctor {
    fn new() -> Self {
        Doctor {
            failures: 0,
            warnings: 0,
            // Solo pintamos colores si la salida es una terminal.
            color: std::io::stdout().is_terminal(),
        }
    }

    fn mark(&self, glyph: &str, color: u8) -> String {
        if self.color {
            format!("\x1b[{color}m{glyph}\x1b[0m")
        } else {
            glyph.to_string()
        }
    }

    fn ok(&mut self, text: &str) {
        println!("  {} {text}", self.mark("✓", 32));
    }

    fn fail(&mut self, text: &str, hint: &str) {
        self.failures += 1;
        println!("  {} {text}", self.mark("✗", 31));
        for line in hint.lines() {
            println!("    {line}");
        }
    }

    fn warn(&mut self, text: &str) {
        self.warnings += 1;
        println!("  {} {text}", self.mark("!", 33));
    }

    fn section(&self, title: &str) {
        println!("\n{title}");
    }
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn check_ytdlp(doctor: &mut Doctor) {
    doctor.section("yt-dlp");
    match downloader::ytdlp_version() {
        Some(version) => {
            doctor.ok(&format!("yt-dlp {version}"));
            let stale = version
                .strip_prefix("20")
                .and_then(|rest| rest.split('.').nth(1))
                .and_then(|month| month.parse::<u32>().ok())
                .is_some_and(|month| month < 9);
            if stale {
                doctor.warn(
                    "la versión de yt-dlp es antigua; YouTube cambia a menudo y una \
                     versión vieja puede dejar de funcionar (.venv o pipx: actualízala)",
                );
            }
        }
        None => {
            doctor.fail(
                "yt-dlp no está en el PATH o no responde",
                "SYNGET lo usa para buscar y descargar.\n\
                 Instálalo y actualízalo:\n\
                 pipx install yt-dlp · pip install --user yt-dlp\n\
                 Arch: sudo pacman -S yt-dlp",
            );
        }
    }
}

fn check_ffmpeg(doctor: &mut Doctor) {
    doctor.section("FFmpeg");
    let Some(binary) = which("ffmpeg") else {
        doctor.fail(
            "ffmpeg no está en el PATH",
            "SYNGET lo usa para convertir el audio y añadir la carátula.\n\
             Arch: sudo pacman -S ffmpeg · Debian: sudo apt install ffmpeg\n\
             Fedora: sudo dnf install ffmpeg",
        );
        return;
    };
    doctor.ok(&format!("ffmpeg en {}", binary.display()));
    match Command::new(&binary).arg("-version").output() {
        Ok(output) => {
            let first_line = String::from_utf8_lossy(&output.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(70)
                .collect::<String>();
            if output.status.success() {
                doctor.ok(&first_line);
            } else {
                doctor.fail(
                    "ffmpeg responde con error",
                    &first_line.chars().take(120).collect::<String>(),
                );
            }
        }
        Err(err) => {
            doctor.fail(
                &format!("no pude ejecutar ffmpeg ({err})"),
                "revisa que el binario sea ejecutable",
            );
        }
    }
    let _ = VERSION_TIMEOUT_SECS; // documentado: sin timeout en estable
}

fn check_config(doctor: &mut Doctor) -> Option<Config> {
    doctor.section("Configuración");
    let path = config::config_path();
    if path.is_file() {
        doctor.ok(&format!("archivo encontrado: {}", path.display()));
    } else {
        doctor.warn(&format!(
            "no existe {}; se usan los valores predeterminados \
             (copia config.example.toml para personalizar)",
            path.display()
        ));
    }
    let (config, warnings) = match config::load() {
        Ok(pair) => pair,
        Err(err) => {
            doctor.fail(
                &err.to_string(),
                "corrige el archivo y vuelve a ejecutar synget --doctor",
            );
            return None;
        }
    };
    for warning in warnings {
        doctor.warn(&warning);
    }
    doctor.ok(&format!(
        "music_dir={} · format={} · quality={} · cookies_from_browser={}",
        config.music_dir.display(),
        config.format,
        config.quality,
        if config.cookies_from_browser.is_empty() {
            "(vacío)"
        } else {
            &config.cookies_from_browser
        }
    ));
    Some(config)
}

fn check_music_dir(doctor: &mut Doctor, config: Option<&Config>) {
    doctor.section("Carpeta de destino");
    let Some(config) = config else {
        doctor.warn("sin configuración válida no puedo comprobar la carpeta");
        return;
    };
    let directory = &config.music_dir;
    match std::fs::metadata(directory) {
        Ok(metadata) if metadata.is_file() => {
            doctor.fail(
                &format!("{} existe pero es un archivo", directory.display()),
                "elige otra ruta en music_dir de la configuración",
            );
            return;
        }
        Ok(_) => doctor.ok(&format!("existe: {}", directory.display())),
        Err(_) => match std::fs::create_dir_all(directory) {
            Ok(()) => doctor.ok(&format!("creada: {}", directory.display())),
            Err(err) => {
                doctor.fail(
                    &format!("no pude comprobar {}: {err}", directory.display()),
                    "revisa la propiedad (ls -ld) y ajústala con chmod/chown,\no cambia music_dir en la configuración",
                );
                return;
            }
        },
    }
    if let Some(home) = dirs::home_dir() {
        if directory.canonicalize().ok().as_deref() == Some(home.as_path()) {
            doctor.warn(&format!(
                "{} es tu carpeta personal; ¿seguro que la quieres?",
                directory.display()
            ));
        }
    }
    let probe = directory.join(".synget-write-test");
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            doctor.ok("se puede escribir en la carpeta");
        }
        Err(_) => {
            doctor.fail(
                &format!("sin permiso de escritura en {}", directory.display()),
                "revisa la propiedad (ls -ld) y ajústala con chmod/chown,\no cambia music_dir en la configuración",
            );
        }
    }
}

/// Ejecuta todas las comprobaciones; devuelve 0 si todo está bien.
pub fn run() -> i32 {
    println!("SYNGET · diagnóstico del entorno");
    let mut doctor = Doctor::new();
    check_ytdlp(&mut doctor);
    check_ffmpeg(&mut doctor);
    let config = check_config(&mut doctor);
    check_music_dir(&mut doctor, config.as_ref());

    println!();
    if doctor.failures > 0 {
        println!("Resultado: {} problema(s) que arreglar.", doctor.failures);
        return 1;
    }
    if doctor.warnings > 0 {
        println!(
            "Resultado: todo funciona, con {} aviso(s).",
            doctor.warnings
        );
    } else {
        println!("Resultado: todo listo. ¡A descargar!");
    }
    0
}

/// Ruta de la carpeta de destino resuelta (útil en pruebas y mensajes).
pub fn music_dir_of(config: &Config) -> &Path {
    &config.music_dir
}
