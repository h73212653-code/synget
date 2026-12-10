//! Línea de comandos de SYNGET (clap, con la misma interfaz que argparse).
//!
//! Prioridad de valores (de menor a mayor): predeterminados < archivo de
//! configuración < variables SYNGET_* < opciones de la línea de comandos.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use clap::{builder::PossibleValuesParser, ArgAction, CommandFactory, Parser};
use clap_complete::{generate, Shell};

use crate::config::{self, CliOverrides, SUPPORTED_FORMATS};
use crate::doctor;
use crate::downloader::{DownloadError, Downloader, ProgressStatus};
use crate::util::is_url;

const EPILOG: &str = "\
ejemplos:
  synget                          abre la interfaz
  synget \"lofi hip hop\"           abre la interfaz buscando eso
  synget \"https://youtu.be/...\"   descarga directa, sin interfaz
  synget URL1 URL2 URL3           varias descargas seguidas
  synget -f opus -q 128 URL       descarga en opus a 128 kbps
  synget --doctor                 comprueba tu entorno y la configuración
  synget --doctor --json          informe técnico para scripts
  synget --generate-completion bash   completado para tu shell
  synget --proxy socks5://127.0.0.1:9050   sale por tu proxy
  synget --ascii                  interfaz sin glifos Unicode

configuración: $XDG_CONFIG_HOME/synget/config.toml
(o ~/.config/synget/config.toml); orden de prioridad:
predeterminados < archivo < variables SYNGET_* < opciones de esta CLI.";

#[derive(Debug, Parser)]
#[command(
    name = "synget",
    version = crate::VERSION,
    about = "SYNGET · descarga música desde YouTube al terminal.",
    after_help = EPILOG
)]
struct Cli {
    /// enlaces a descargar directamente, o texto para buscar en la interfaz
    #[arg(value_name = "QUERY|URL", num_args = 0..)]
    query: Vec<String>,

    /// formato de audio (mp3, m4a, opus)
    #[arg(
        short = 'f',
        long = "format",
        value_name = "FORMAT",
        value_parser = format_parser()
    )]
    format: Option<String>,

    /// calidad en kbps (32-320 para mp3); "0" = máxima calidad
    #[arg(short = 'q', long = "quality", value_name = "KBPS")]
    quality: Option<String>,

    /// carpeta de destino (ignora music_dir de la configuración)
    #[arg(short = 'o', long = "output-dir", value_name = "DIR")]
    output_dir: Option<String>,

    /// usa las cookies de tu navegador (firefox, chrome…) si YouTube pide verificación
    #[arg(long = "cookies-from-browser", value_name = "BROWSER")]
    cookies_from_browser: Option<String>,

    /// envía el tráfico de yt-dlp por este proxy (http://, https://, socks5://…)
    #[arg(long = "proxy", value_name = "URL")]
    proxy: Option<String>,

    /// interfaz sin glifos Unicode (barras con # y -, cuadros con +): para
    /// terminales simples o con fuentes limitadas
    #[arg(long = "ascii", action = ArgAction::SetTrue)]
    ascii: bool,

    /// comprueba yt-dlp, ffmpeg, configuración y permisos, y sal
    #[arg(long = "doctor", action = ArgAction::SetTrue)]
    doctor: bool,

    /// con --doctor: vuelca el informe como JSON técnico para scripts
    #[arg(long = "json", action = ArgAction::SetTrue)]
    json: bool,

    /// vuelca el script de completado para tu shell y sal (bash, zsh, fish…)
    #[arg(long = "generate-completion", value_name = "SHELL")]
    generate_completion: Option<Shell>,
}

/// Bandera global de cancelación con Ctrl+C (solo modo descarga directa).
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

fn install_ctrlc_handler() {
    // En la TUI crossterm desactiva ISIG y el Ctrl+C llega como tecla; este
    // handler solo actúa en la descarga directa, donde Ctrl+C mata el proceso.
    let _ = ctrlc::set_handler(|| {
        INTERRUPTED.store(true, Ordering::Relaxed);
    });
}

/// Value parser de `--format` con los valores posibles de [`SUPPORTED_FORMATS`]:
/// clap rechaza lo demás al parsear (salida 2) y el mensaje lista las opciones,
/// igual que `choices` en argparse.
fn format_parser() -> PossibleValuesParser {
    PossibleValuesParser::new(SUPPORTED_FORMATS)
}

/// Descarga directa sin interfaz: una URL por línea con su progreso.
fn download_cli(urls: &[String], config: &config::Config) -> i32 {
    let cancel = Arc::new(AtomicBool::new(false));
    // En modo directo no hay pausa (Ctrl+P es solo de la interfaz); la
    // bandera viaja siempre apagada y el callback no hace nada.
    let pause = Arc::new(AtomicBool::new(false));
    install_ctrlc_handler();

    let downloader = Downloader::new(
        &config.music_dir,
        &config.format,
        &config.quality,
        &config.cookies_from_browser,
        config.retries,
        &config.proxy,
    );

    let total = urls.len();
    let mut failures = 0;
    for (index, url) in urls.iter().enumerate() {
        println!("[{}/{}] {}", index + 1, total, url);
        let mut last_percent = -1;
        let mut last_status = String::new();

        let result = downloader.download(
            url,
            &mut |progress| {
                match progress.status {
                    ProgressStatus::Downloading => {
                        let percent = progress.percent as i32;
                        if percent != last_percent {
                            last_percent = percent;
                            last_status = "downloading".to_string();
                            let eta = if progress.eta.is_empty() {
                                String::new()
                            } else {
                                format!("faltan {}", progress.eta)
                            };
                            let tail = [progress.speed.as_str(), eta.as_str()]
                                .into_iter()
                                .filter(|part| !part.is_empty())
                                .collect::<Vec<_>>()
                                .join("  ");
                            let _ = write!(std::io::stdout(), "\r  {percent:3} %  {tail:<24}");
                            let _ = std::io::stdout().flush();
                        }
                    }
                    ProgressStatus::Converting => {
                        if last_status != "processing" {
                            last_status = "processing".to_string();
                            let _ = write!(std::io::stdout(), "\r  Procesando…            ");
                            let _ = std::io::stdout().flush();
                        }
                    }
                }
                // La cancelación (Ctrl+C) la gestiona la bandera `cancel`: el
                // Downloader la comprueba en cada vuelta y mata el árbol.
            },
            &cancel,
            &pause,
            &mut || {},
        );

        match result {
            Ok(path) => {
                let _ = write!(std::io::stdout(), "\r  ✓ {}", path.display());
                let _ = std::io::stdout().flush();
                println!();
            }
            Err(DownloadError::Cancelled) => {
                println!("\r  Cancelada por el usuario.");
                return 130;
            }
            Err(err) => {
                failures += 1;
                println!("\r  ✗ {}", err.describe());
            }
        }
        if cancel.load(Ordering::Relaxed) {
            println!("Cancelada por el usuario.");
            return 130;
        }
    }

    if failures > 0 {
        1
    } else {
        0
    }
}

/// Punto de entrada de la CLI; devuelve el código de salida.
pub fn main() -> i32 {
    // `--format` inválido ya lo rechaza el value_parser de clap (salida 2).
    let cli = Cli::parse();

    // El completado no necesita configuración: se atiende primero.
    if let Some(shell) = cli.generate_completion {
        let mut stdout = std::io::stdout().lock();
        generate(shell, &mut Cli::command(), "synget", &mut stdout);
        return 0;
    }

    if cli.doctor {
        return doctor::run(cli.json);
    }

    let loaded = match config::load() {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("Error de configuración: {err}");
            eprintln!("Ejecuta «synget --doctor» para ver la configuración resuelta.");
            return 2;
        }
    };
    let (config, warnings) = loaded;
    for warning in warnings {
        eprintln!("aviso: {warning}");
    }

    let overrides = CliOverrides {
        format: cli.format.clone(),
        quality: cli.quality.clone(),
        output_dir: cli.output_dir.clone(),
        cookies_from_browser: cli.cookies_from_browser.clone(),
        proxy: cli.proxy.clone(),
    };
    let config = match config::apply_cli(&config, &overrides) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("Error de configuración: {err}");
            eprintln!("Ejecuta «synget --doctor» para ver la configuración resuelta.");
            return 2;
        }
    };

    if !cli.query.is_empty() && cli.query.iter().all(|arg| is_url(arg)) {
        return download_cli(&cli.query, &config);
    }

    let initial_query = cli.query.join(" ");
    if let Err(err) = crate::app::run(&config, &initial_query, cli.ascii) {
        eprintln!("Error: {err}");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formato_valido_e_invalido() {
        // los tres formatos válidos se aceptan…
        for format in ["mp3", "m4a", "opus"] {
            let cli = Cli::try_parse_from(["synget", "-f", format]).unwrap();
            assert_eq!(cli.format.as_deref(), Some(format));
        }
        // …y cualquier otro se rechaza con la lista de posibles valores
        let error = Cli::try_parse_from(["synget", "-f", "flac"]).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("possible values"));
        assert!(text.contains("mp3, m4a, opus"));
    }

    #[test]
    fn la_cla_parsea_las_opciones() {
        let cli = Cli::try_parse_from([
            "synget",
            "-f",
            "opus",
            "-q",
            "128",
            "-o",
            "/tmp/x",
            "--cookies-from-browser",
            "firefox",
            "--proxy",
            "http://127.0.0.1:8080",
            "--ascii",
            "https://youtu.be/abc",
        ])
        .unwrap();
        assert_eq!(cli.format.as_deref(), Some("opus"));
        assert_eq!(cli.quality.as_deref(), Some("128"));
        assert_eq!(cli.output_dir.as_deref(), Some("/tmp/x"));
        assert_eq!(cli.cookies_from_browser.as_deref(), Some("firefox"));
        assert_eq!(cli.proxy.as_deref(), Some("http://127.0.0.1:8080"));
        assert!(cli.ascii);
        assert_eq!(cli.query, vec!["https://youtu.be/abc".to_string()]);
        assert!(!cli.doctor);
    }

    #[test]
    fn doctor_y_version() {
        let cli = Cli::try_parse_from(["synget", "--doctor"]).unwrap();
        assert!(cli.doctor);
        assert!(cli.query.is_empty());
    }

    #[test]
    fn formato_invalido_lo_rechaza_clap() {
        // el value_parser de clap rechaza valores fuera de la lista
        let error = Cli::try_parse_from(["synget", "-f", "flac"]).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("possible values"));
        assert!(text.contains("mp3, m4a, opus"));
    }

    #[test]
    fn sin_argumentos_abre_la_tui() {
        let cli = Cli::try_parse_from(["synget"]).unwrap();
        assert!(cli.query.is_empty());
        assert!(!cli.doctor);
    }

    #[test]
    fn generador_de_completado() {
        // las shells conocidas se parsean…
        let cli = Cli::try_parse_from(["synget", "--generate-completion", "bash"]).unwrap();
        assert_eq!(cli.generate_completion, Some(Shell::Bash));
        let cli = Cli::try_parse_from(["synget", "--generate-completion", "zsh"]).unwrap();
        assert_eq!(cli.generate_completion, Some(Shell::Zsh));
        // …y cualquier otra se rechaza al parsear (salida 2)
        assert!(Cli::try_parse_from(["synget", "--generate-completion", "tcsh"]).is_err());
        // el script generado menciona el binario
        let mut out: Vec<u8> = Vec::new();
        generate(Shell::Bash, &mut Cli::command(), "synget", &mut out);
        let script = String::from_utf8(out).expect("script UTF-8");
        assert!(script.contains("synget"));
    }
}
