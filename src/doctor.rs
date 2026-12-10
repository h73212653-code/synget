//! `synget --doctor`: comprueba que el entorno pueda descargar música.
//!
//! Dos modos de salida:
//! - humano (el predeterminado): secciones con ✓/✗/! y pistas concretas;
//! - `--json`: informe técnico para scripts. Solo datos técnicos: las rutas
//!   de home se colapsan a `~` y nunca se vuelcan cookies, enlaces privados
//!   ni nada sensible.
//!
//! Código de salida: 0 si no hay problemas, 1 si hay algo que arreglar
//! (igual en los dos modos).
//!
//! Las comprobaciones se recogen primero en [`Datos`] (una sola pasada) y
//! después se pintan en el formato elegido; así el JSON nunca se desincroniza
//! del texto.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use crate::config::{self, Config};
use crate::downloader;
use crate::state::{self, RutasEstado};

/// Datos técnicos recogidos en una pasada (se pintan como texto o JSON).
struct Datos {
    ytdlp: Option<String>,
    ytdlp_antigua: bool,
    /// Archivo de configuración propio de yt-dlp (si el usuario tiene uno).
    ytdlp_config: Option<PathBuf>,
    /// Runtime de JavaScript que yt-dlp puede usar para descifrar YouTube.
    js_runtime: Option<(&'static str, PathBuf)>,
    ffmpeg_ruta: Option<PathBuf>,
    ffmpeg_version: Option<String>,
    ffmpeg_error: Option<String>,
    config_ruta: PathBuf,
    config_existe: bool,
    config_error: Option<String>,
    config_avisos: Vec<String>,
    config: Option<Config>,
    carpeta: Option<Carpeta>,
    rutas: RutasEstado,
    historial_entradas: usize,
    failures: usize,
    warnings: usize,
}

/// Estado de la carpeta de destino en el momento del diagnóstico.
#[derive(Default)]
struct Carpeta {
    existe: bool,
    es_archivo: bool,
    creada_ahora: bool,
    es_home: bool,
    escribible: bool,
    error: Option<String>,
}

impl Carpeta {
    fn fallos(&self) -> usize {
        usize::from(self.es_archivo)
            + usize::from(self.error.is_some())
            + usize::from(self.existe && !self.escribible)
    }

    fn avisos(&self) -> usize {
        usize::from(self.es_home)
    }
}

/// (año, mes) de hoy (fórmula civil de días desde la época Unix).
fn fecha_hoy() -> (i64, u32) {
    let dias = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86400) as i64)
        .unwrap_or(0);
    let z = dias + 719468; // días desde 0000-03-01
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (y + i64::from(m <= 2), m)
}

/// ¿Lleva más de 6 meses? (formato `20YY.MM.DD`): YouTube cambia a menudo
/// y una versión vieja puede dejar de funcionar.
fn ytdlp_es_antigua(version: &str) -> bool {
    let mut partes = version
        .split('.')
        .filter_map(|parte| parte.parse::<u32>().ok());
    let (Some(anio), Some(mes)) = (partes.next(), partes.next()) else {
        return false; // formato desconocido: mejor no molestar
    };
    let (hoy_anio, hoy_mes) = fecha_hoy();
    let antiguedad_meses = (hoy_anio * 12 + hoy_mes as i64) - (anio as i64 * 12 + mes as i64);
    antiguedad_meses >= 6
}

/// Ruta legible con el home colapsado a `~` (para no filtrar el nombre de
/// usuario real en el JSON).
fn acortar_home(ruta: &Path) -> String {
    let texto = ruta.to_string_lossy().into_owned();
    if let Some(home) = dirs::home_dir() {
        if let Some(resto) = texto.strip_prefix(home.to_string_lossy().as_ref()) {
            return format!("~{resto}");
        }
    }
    texto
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

/// Sitios donde yt-dlp leería su config.toml-equivalente (orden real: XDG
/// primero, luego `~/.config/yt-dlp/config`). Versión inyectable para
/// pruebas.
fn yt_dlp_config_candidates(xdg: Option<&Path>, home: &Path) -> Vec<PathBuf> {
    let por_defecto = home.join(".config").join("yt-dlp").join("config");
    let mut rutas: Vec<PathBuf> = xdg
        .map(|base| base.join("yt-dlp").join("config"))
        .filter(|ruta| *ruta != por_defecto)
        .into_iter()
        .collect();
    rutas.push(por_defecto);
    rutas.into_iter().filter(|ruta| ruta.is_file()).collect()
}

/// Rutas de configuración de yt-dlp que existen ahora mismo.
fn yt_dlp_config_existentes() -> Vec<PathBuf> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|ruta| ruta.is_absolute());
    dirs::home_dir()
        .map(|home| yt_dlp_config_candidates(xdg.as_deref(), &home))
        .unwrap_or_default()
}

/// ¿Hay un runtime de JavaScript que yt-dlp pueda usar para descifrar las
/// firmas de YouTube? Prioridad como la de yt-dlp: deno antes que node.
fn js_runtime_en_path() -> Option<(&'static str, PathBuf)> {
    for nombre in ["deno", "node"] {
        if let Some(ruta) = which(nombre) {
            return Some((nombre, ruta));
        }
    }
    None
}

/// Recorre todas las comprobaciones y acumula el informe.
fn recoger() -> Datos {
    let rutas = RutasEstado::en(&config::state_dir());
    let mut failures = 0;
    let mut warnings = 0;

    // yt-dlp: ¿está? ¿responde? ¿es antigua?
    let ytdlp = downloader::ytdlp_version();
    let ytdlp_antigua = ytdlp.as_deref().is_some_and(ytdlp_es_antigua);
    if ytdlp.is_none() {
        failures += 1;
    }
    if ytdlp_antigua {
        warnings += 1;
    }

    // configuración propia de yt-dlp: synget antepone sus opciones a la del
    // usuario (las líneas de esta, p. ej. --js-runtimes, siguen valiendo).
    let ytdlp_config = yt_dlp_config_existentes().into_iter().next();

    // runtime de JavaScript: sin él yt-dlp puede perder formatos (solo
    // molesta si yt-dlp está, que es cuando se va a usar)
    let js_runtime = js_runtime_en_path();
    if ytdlp.is_some() && js_runtime.is_none() {
        warnings += 1;
    }

    // ffmpeg: ruta, primera línea de `-version` y errores.
    let (ffmpeg_ruta, ffmpeg_version, ffmpeg_error) = match which("ffmpeg") {
        None => (None, None, Some("ffmpeg no está en el PATH".to_string())),
        Some(binary) => match Command::new(&binary).arg("-version").output() {
            Ok(output) => {
                let primera = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(70)
                    .collect::<String>();
                if output.status.success() {
                    (Some(binary), Some(primera), None)
                } else {
                    (
                        Some(binary),
                        None,
                        Some(primera.chars().take(120).collect::<String>()),
                    )
                }
            }
            Err(err) => (
                Some(binary),
                None,
                Some(format!("no pude ejecutar ffmpeg ({err})")),
            ),
        },
    };
    if ffmpeg_version.is_none() {
        failures += 1;
    }

    // configuración: archivo, carga y avisos de validación.
    let config_ruta = config::config_path();
    let config_existe = config_ruta.is_file();
    if !config_existe {
        warnings += 1;
    }
    let (config, config_error, config_avisos) = match config::load() {
        Ok((config, avisos)) => {
            warnings += avisos.len();
            (Some(config), None, avisos)
        }
        Err(err) => {
            failures += 1;
            (None, Some(err.to_string()), Vec::new())
        }
    };

    // carpeta de destino: existe/creable/escribible (solo con config válida).
    let carpeta = config
        .as_ref()
        .map(|config| comprobar_carpeta(&config.music_dir));
    if let Some(carpeta) = &carpeta {
        failures += carpeta.fallos();
        warnings += carpeta.avisos();
    }

    // estado persistido: ¿hay historial acumulado?
    let historial_entradas = state::history_len(&rutas.historial).unwrap_or(0);

    Datos {
        ytdlp,
        ytdlp_antigua,
        ytdlp_config,
        js_runtime,
        ffmpeg_ruta,
        ffmpeg_version,
        ffmpeg_error,
        config_ruta,
        config_existe,
        config_error,
        config_avisos,
        config,
        carpeta,
        rutas,
        historial_entradas,
        failures,
        warnings,
    }
}

/// Comprueba la carpeta de destino sin imprimir nada (el llamador pinta).
fn comprobar_carpeta(directory: &Path) -> Carpeta {
    let mut carpeta = Carpeta::default();
    match std::fs::metadata(directory) {
        Ok(metadata) if metadata.is_file() => {
            carpeta.es_archivo = true;
            return carpeta;
        }
        Ok(_) => carpeta.existe = true,
        Err(_) => match std::fs::create_dir_all(directory) {
            Ok(()) => carpeta.creada_ahora = true,
            Err(err) => {
                carpeta.error = Some(err.to_string());
                return carpeta;
            }
        },
    }
    if let Some(home) = dirs::home_dir() {
        if directory.canonicalize().ok().as_deref() == Some(home.as_path()) {
            carpeta.es_home = true;
        }
    }
    let probe = directory.join(".synget-write-test");
    carpeta.escribible = match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    };
    carpeta
}

/// Pinta el informe como texto legible (✓/✗/! por sección).
fn render_humano(datos: &Datos) {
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

    println!("SYNGET · diagnóstico del entorno");
    let mut doctor = Doctor::new();

    doctor.section("yt-dlp");
    match &datos.ytdlp {
        Some(version) => {
            doctor.ok(&format!("yt-dlp {version}"));
            if datos.ytdlp_antigua {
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
    match &datos.js_runtime {
        Some((nombre, _)) => doctor.ok(&format!(
            "runtime JavaScript para yt-dlp: {nombre} (descifra las firmas de YouTube)"
        )),
        // solo molesta si yt-dlp está (lo mismo que contabiliza `recoger`)
        None if datos.ytdlp.is_some() => doctor.warn(
            "no encuentro node ni deno en el PATH; sin runtime de JavaScript yt-dlp \
             podría perder formatos en YouTube\n\
             instala uno: pacman -S nodejs · apt install nodejs · dnf install nodejs",
        ),
        None => {}
    }
    if let Some(ruta) = &datos.ytdlp_config {
        doctor.ok(&format!(
            "yt-dlp usa también tu configuración ({}): synget antepone sus opciones \
             a las tuyas, así que conviven bien",
            acortar_home(ruta)
        ));
    }

    doctor.section("FFmpeg");
    match (
        &datos.ffmpeg_ruta,
        &datos.ffmpeg_version,
        &datos.ffmpeg_error,
    ) {
        (Some(binary), Some(version), None) => {
            doctor.ok(&format!("ffmpeg en {}", binary.display()));
            doctor.ok(version);
        }
        (Some(binary), None, Some(error)) => {
            if error.contains("no está en el PATH") {
                doctor.fail(
                    error,
                    "SYNGET lo usa para convertir el audio y añadir la carátula.\n\
                     Arch: sudo pacman -S ffmpeg · Debian: sudo apt install ffmpeg\n\
                     Fedora: sudo dnf install ffmpeg",
                );
            } else {
                doctor.fail(
                    &format!("ffmpeg responde con error ({})", binary.display()),
                    error,
                );
            }
        }
        _ => doctor.fail("ffmpeg no está en el PATH", "revisa la instalación"),
    }

    doctor.section("Configuración");
    if datos.config_existe {
        doctor.ok(&format!(
            "archivo encontrado: {}",
            datos.config_ruta.display()
        ));
    } else {
        doctor.warn(&format!(
            "no existe {}; se usan los valores predeterminados \
             (copia config.example.toml para personalizar)",
            datos.config_ruta.display()
        ));
    }
    if let Some(error) = &datos.config_error {
        doctor.fail(
            error,
            "corrige el archivo y vuelve a ejecutar synget --doctor",
        );
    }
    for aviso in &datos.config_avisos {
        doctor.warn(aviso);
    }
    if let Some(config) = &datos.config {
        doctor.ok(&format!(
            "music_dir={} · format={} · quality={} · cookies_from_browser={} · proxy={}",
            config.music_dir.display(),
            config.format,
            config.quality,
            if config.cookies_from_browser.is_empty() {
                "(vacío)"
            } else {
                &config.cookies_from_browser
            },
            if config.proxy.is_empty() {
                "(directo)"
            } else {
                &config.proxy
            }
        ));
    }

    doctor.section("Carpeta de destino");
    match &datos.carpeta {
        None => doctor.warn("sin configuración válida no puedo comprobar la carpeta"),
        Some(carpeta) if carpeta.es_archivo => doctor.fail(
            &format!(
                "{} existe pero es un archivo",
                datos
                    .config
                    .as_ref()
                    .map(|c| c.music_dir.display().to_string())
                    .unwrap_or_default()
            ),
            "elige otra ruta en music_dir de la configuración",
        ),
        Some(carpeta) => {
            let directory = datos
                .config
                .as_ref()
                .map(|config| config.music_dir.clone())
                .unwrap_or_default();
            if carpeta.creada_ahora {
                doctor.ok(&format!("creada: {}", directory.display()));
            } else {
                doctor.ok(&format!("existe: {}", directory.display()));
            }
            if carpeta.es_home {
                doctor.warn(&format!(
                    "{} es tu carpeta personal; ¿seguro que la quieres?",
                    directory.display()
                ));
            }
            if carpeta.error.is_some() {
                doctor.fail(
                    &format!(
                        "no pude comprobar {}: {}",
                        directory.display(),
                        carpeta.error.as_deref().unwrap_or("")
                    ),
                    "revisa la propiedad (ls -ld) y ajústala con chmod/chown,\no cambia music_dir en la configuración",
                );
            } else if !carpeta.escribible {
                doctor.fail(
                    &format!(
                        "sin permiso de escritura en {}",
                        directory.display()
                    ),
                    "revisa la propiedad (ls -ld) y ajústala con chmod/chown,\no cambia music_dir en la configuración",
                );
            } else {
                doctor.ok("se puede escribir en la carpeta");
            }
        }
    }

    doctor.section("Estado persistido");
    if datos.config.as_ref().is_some_and(|config| config.persist) {
        doctor.ok(&format!(
            "estado: {} · historial: {} entrada(s)",
            acortar_home(&datos.rutas.estado),
            datos.historial_entradas
        ));
    } else {
        doctor.warn(
            "persist está apagado: la cola no se guarda entre arranques \
             (config: persist = true)",
        );
    }

    println!();
    if datos.failures > 0 {
        println!("Resultado: {} problema(s) que arreglar.", datos.failures);
    } else if datos.warnings > 0 {
        println!("Resultado: todo funciona, con {} aviso(s).", datos.warnings);
    } else {
        println!("Resultado: todo listo. ¡A descargar!");
    }
}

/// Pinta el informe como JSON técnico (para scripts). Solo datos no
/// sensibles: home colapsado a `~`, sin cookies ni enlaces privados.
fn render_json(datos: &Datos) -> String {
    let config = datos.config.as_ref();
    let informe = json!({
        "version": crate::VERSION,
        "todo_ok": datos.failures == 0,
        "problemas": datos.failures,
        "avisos": datos.warnings,
        "yt_dlp": {
            "instalado": datos.ytdlp.is_some(),
            "version": datos.ytdlp,
            "antigua": datos.ytdlp_antigua,
            "config_archivo": datos.ytdlp_config.as_ref().map(|ruta| acortar_home(ruta)),
        },
        "runtime_js": {
            "nombre": datos.js_runtime.as_ref().map(|(nombre, _)| (*nombre).to_string()),
            "ruta": datos.js_runtime.as_ref().map(|(_, ruta)| acortar_home(ruta)),
        },
        "ffmpeg": {
            "instalado": datos.ffmpeg_ruta.is_some(),
            "ruta": datos.ffmpeg_ruta.as_ref().map(|ruta| acortar_home(ruta)),
            "version": datos.ffmpeg_version,
        },
        "config": {
            "archivo": acortar_home(&datos.config_ruta),
            "existe": datos.config_existe,
            "valido": datos.config_error.is_none(),
            "error": datos.config_error,
            "avisos": datos.config_avisos,
            "music_dir": config.map(|config| acortar_home(&config.music_dir)),
            "format": config.map(|config| config.format.clone()),
            "quality": config.map(|config| config.quality.clone()),
            "persist": config.map(|config| config.persist),
            "retries": config.map(|config| config.retries),
            "cookies_from_browser": config
                .map(|config| config.cookies_from_browser.clone()),
            "proxy": config.map(|config| config.proxy.clone()),
        },
        "carpeta": datos.carpeta.as_ref().map(|carpeta| json!({
            "existe": carpeta.existe,
            "creada_ahora": carpeta.creada_ahora,
            "es_archivo": carpeta.es_archivo,
            "es_home": carpeta.es_home,
            "escribible": carpeta.escribible,
            "error": carpeta.error,
        })),
        "estado": {
            "persist": config.map(|config| config.persist),
            "archivo": acortar_home(&datos.rutas.estado),
            "historial": acortar_home(&datos.rutas.historial),
            "entradas_historial": datos.historial_entradas,
        },
    });
    informe.to_string()
}

/// Ejecuta el diagnóstico; `json` cambia la salida (sigue siendo 0/1).
pub fn run(json: bool) -> i32 {
    let datos = recoger();
    if json {
        println!("{}", render_json(&datos));
    } else {
        render_humano(&datos);
    }
    if datos.failures > 0 {
        1
    } else {
        0
    }
}

/// Ruta de la carpeta de destino resuelta (útil en pruebas y mensajes).
pub fn music_dir_of(config: &Config) -> &Path {
    &config.music_dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidatos_de_config_de_yt_dlp() {
        let dir = tempfile::tempdir().unwrap();
        let xdg = dir.path().join("xdg");
        let home = dir.path().join("home");
        // sin archivos, ninguno cuenta
        assert!(yt_dlp_config_candidates(Some(&xdg), &home).is_empty());
        // existe el de XDG: es el único reportado (home aún no tiene)
        let ruta_xdg = xdg.join("yt-dlp").join("config");
        std::fs::create_dir_all(ruta_xdg.parent().unwrap()).unwrap();
        std::fs::write(&ruta_xdg, "--js-runtimes node\n").unwrap();
        assert_eq!(
            yt_dlp_config_candidates(Some(&xdg), &home),
            vec![ruta_xdg.clone()]
        );
        // existe también el predeterminado: los dos, XDG primero
        let ruta_home = home.join(".config").join("yt-dlp").join("config");
        std::fs::create_dir_all(ruta_home.parent().unwrap()).unwrap();
        std::fs::write(&ruta_home, "").unwrap();
        let rutas = yt_dlp_config_candidates(Some(&xdg), &home);
        assert_eq!(rutas, vec![ruta_xdg, ruta_home]);
    }

    #[test]
    fn el_runtime_js_no_inventa_rutas() {
        // el entorno manda: si lo encuentra, debe ser un binario de verdad
        if let Some((nombre, ruta)) = js_runtime_en_path() {
            assert!(matches!(nombre, "deno" | "node"), "{nombre}");
            assert!(ruta.is_file(), "{ruta:?}");
        }
    }

    #[test]
    fn el_home_se_colapsa_a_tilde() {
        if let Some(home) = dirs::home_dir() {
            let ruta = home.join(".config/synget/config.toml");
            assert_eq!(acortar_home(&ruta), "~/.config/synget/config.toml");
        }
        // rutas ajenas al home pasan tal cual
        assert_eq!(acortar_home(Path::new("/opt/musica")), "/opt/musica");
    }

    #[test]
    fn versiones_antiguas_de_yt_dlp() {
        // de hoy hacia atrás: hace 10 meses → antigua; hace 2 → reciente.
        let hacia_atras = |meses: u32| {
            let (anio, mes) = fecha_hoy();
            let total = anio * 12 + mes as i64 - meses as i64;
            format!(
                "{:04}.{:02}.01",
                total.div_euclid(12),
                total.rem_euclid(12) + 1
            )
        };
        assert!(ytdlp_es_antigua(&hacia_atras(10)));
        assert!(!ytdlp_es_antigua(&hacia_atras(2)));
        // formatos raros no cuentan como antiguos
        assert!(!ytdlp_es_antigua("desconocida"));
        assert!(!ytdlp_es_antigua(""));
    }

    #[test]
    fn el_json_solo_lleva_datos_técnicos() {
        // con la configuración real del entorno de pruebas debe ser JSON
        // válido y no incluir el home literal del usuario.
        let datos = recoger();
        let texto = render_json(&datos);
        let valor: serde_json::Value = serde_json::from_str(&texto).expect("JSON válido");
        assert!(valor["yt_dlp"]["instalado"].is_boolean());
        assert!(valor["config"]["valido"].is_boolean());
        assert!(valor["estado"]["entradas_historial"].is_number());
        if let Some(home) = dirs::home_dir() {
            let literal = home.to_string_lossy().into_owned();
            assert!(!texto.contains(&literal), "el JSON no debe revelar el home");
        }
    }
}
