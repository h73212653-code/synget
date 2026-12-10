//! Carga y validación de la configuración de SYNGET.
//!
//! Orden de prioridad (de menor a mayor):
//!
//! 1. Valores predeterminados de este módulo.
//! 2. Archivo de configuración `$XDG_CONFIG_HOME/synget/config.toml`
//!    (o `~/.config/synget/config.toml` si no se define XDG_CONFIG_HOME).
//! 3. Variables de entorno `SYNGET_*`.
//! 4. Opciones de la línea de comandos (`--format`, `--quality`, …).

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use toml::{Table, Value};

pub const SUPPORTED_FORMATS: [&str; 3] = ["mp3", "m4a", "opus"];
pub const DEFAULT_MUSIC_DIR: &str = "~/Musica";
pub const DEFAULT_FORMAT: &str = "mp3";
pub const DEFAULT_QUALITY: &str = "192";
pub const DEFAULT_COOKIES_FROM_BROWSER: &str = "";
/// Proxy enviado a yt-dlp; vacío = conexión directa.
pub const DEFAULT_PROXY: &str = "";
/// La cola y el historial se guardan entre sesiones (v2.2.0).
pub const DEFAULT_PERSIST: bool = true;
/// Reintentos de red que yt-dlp hace por descarga (0-10).
pub const DEFAULT_RETRIES: i64 = 3;
/// Límites de `retries` para no pasar una locura a YouTube.
pub const RETRIES_RANGE: std::ops::RangeInclusive<i64> = 0..=10;
/// Esquemas de URL aceptados en `proxy`.
pub const PROXY_SCHEMES: [&str; 5] = [
    "http://",
    "https://",
    "socks4://",
    "socks5://",
    "socks5h://",
];

const KEYS: [&str; 7] = [
    "music_dir",
    "format",
    "quality",
    "cookies_from_browser",
    "proxy",
    "persist",
    "retries",
];

/// Límites razonables por formato para `quality` (kbps). "0" siempre vale:
/// significa «la mejor calidad posible» (VBR en mp3).
fn quality_limits(fmt: &str) -> (i64, i64) {
    match fmt {
        "mp3" | "m4a" => (32, 320),
        "opus" => (32, 512),
        _ => (32, 512),
    }
}

/// La configuración contiene un valor inválido.
#[derive(Debug)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

/// Configuración ya validada de SYNGET.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub music_dir: PathBuf,
    pub format: String,
    pub quality: String,
    pub cookies_from_browser: String,
    /// Proxy enviado a yt-dlp como `--proxy`; vacío = conexión directa.
    pub proxy: String,
    /// Guardar la cola y el historial entre sesiones.
    pub persist: bool,
    /// Reintentos de red que yt-dlp hace por descarga.
    pub retries: i64,
    pub config_file: Option<PathBuf>,
}

impl Config {
    /// music_dir con `~` desplegado en lugar del home del usuario.
    pub fn short_dir(&self) -> String {
        let text = self.music_dir.to_string_lossy();
        if let Some(home) = dirs::home_dir() {
            let home = home.to_string_lossy();
            if let Some(rest) = text.strip_prefix(home.as_ref()) {
                return format!("~{rest}");
            }
        }
        text.into_owned()
    }
}

/// Expande `~/…` respecto al home del usuario.
pub fn expand_user(text: &str) -> PathBuf {
    if let Some(rest) = text.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    } else if text == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    }
    PathBuf::from(text)
}

/// Ruta del archivo de configuración, respetando XDG_CONFIG_HOME.
pub fn config_path() -> PathBuf {
    config_path_with(std::env::var("XDG_CONFIG_HOME").ok().as_deref())
}

/// Versión inyectable de [`config_path`] (para pruebas).
pub fn config_path_with(xdg_config_home: Option<&str>) -> PathBuf {
    let base = xdg_config_home.unwrap_or("").trim();
    let root = if base.is_empty() {
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".config"))
    } else {
        expand_user(base)
    };
    root.join("synget").join("config.toml")
}

/// Carpeta de datos de SYNGET (la del config.toml): ahí viven también
/// `estado.toml` e `historial.jsonl` (ver [`crate::state`]).
pub fn state_dir() -> PathBuf {
    state_dir_with(std::env::var("XDG_CONFIG_HOME").ok().as_deref())
}

/// Versión inyectable de [`state_dir`] (para pruebas).
pub fn state_dir_with(xdg_config_home: Option<&str>) -> PathBuf {
    config_path_with(xdg_config_home)
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf()
}

fn default_table() -> Table {
    [
        (
            "music_dir".to_string(),
            Value::String(DEFAULT_MUSIC_DIR.to_string()),
        ),
        (
            "format".to_string(),
            Value::String(DEFAULT_FORMAT.to_string()),
        ),
        (
            "quality".to_string(),
            Value::String(DEFAULT_QUALITY.to_string()),
        ),
        (
            "cookies_from_browser".to_string(),
            Value::String(DEFAULT_COOKIES_FROM_BROWSER.to_string()),
        ),
        (
            "proxy".to_string(),
            Value::String(DEFAULT_PROXY.to_string()),
        ),
        ("persist".to_string(), Value::Boolean(DEFAULT_PERSIST)),
        ("retries".to_string(), Value::Integer(DEFAULT_RETRIES)),
    ]
    .into_iter()
    .collect()
}

/// Valor «vacío» para claves ausentes (toml 1.x no tiene variante Null).
fn empty_value() -> Value {
    Value::String(String::new())
}

fn read_file(path: &Path) -> Result<Table, ConfigError> {
    let content = std::fs::read_to_string(path)
        .map_err(|err| ConfigError(format!("{}: no se pudo leer ({err})", path.display())))?;
    let parsed: Value = toml::from_str(&content).map_err(|err| {
        ConfigError(format!(
            "{}: el archivo de configuración no es TOML válido ({err})",
            path.display()
        ))
    })?;
    match parsed {
        Value::Table(table) => Ok(table),
        _ => Err(ConfigError(format!(
            "{}: la raíz del archivo debe ser una tabla TOML",
            path.display()
        ))),
    }
}

fn describe_value(value: &Value) -> String {
    match value {
        Value::String(text) => format!("{text:?}"),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Boolean(flag) => flag.to_string(),
        other => other.to_string(),
    }
}

pub fn validate_format(value: &Value) -> Result<String, ConfigError> {
    let Value::String(raw) = value else {
        return Err(ConfigError(format!(
            "format debe ser un texto, se recibió {}",
            describe_value(value)
        )));
    };
    let text = raw.trim().to_lowercase();
    if !SUPPORTED_FORMATS.contains(&text.as_str()) {
        return Err(ConfigError(format!(
            "format {raw:?} no es admitido; usa uno de: {}",
            SUPPORTED_FORMATS.join(", ")
        )));
    }
    Ok(text)
}

pub fn validate_quality(fmt: &str, value: &Value) -> Result<String, ConfigError> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Integer(number) => number.to_string(),
        other => {
            return Err(ConfigError(format!(
                "quality debe ser un texto o número, se recibió {}",
                describe_value(other)
            )));
        }
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(ConfigError(
            "quality no puede estar vacío; usa p. ej. \"192\" o \"0\"".to_string(),
        ));
    }
    let quality: i64 = text.parse().map_err(|_| {
        ConfigError(format!(
            "quality {text:?} no es un número; usa p. ej. \"192\" o \"0\" (mejor calidad)"
        ))
    })?;
    if quality == 0 {
        return Ok("0".to_string());
    }
    let (low, high) = quality_limits(fmt);
    if !(low..=high).contains(&quality) {
        return Err(ConfigError(format!(
            "quality {quality} fuera de rango para format {fmt:?}; \
             usa entre {low} y {high}, o \"0\" para la mejor calidad"
        )));
    }
    Ok(quality.to_string())
}

pub fn validate_music_dir(value: &Value) -> Result<PathBuf, ConfigError> {
    let Value::String(raw) = value else {
        return Err(ConfigError(
            "music_dir no puede estar vacío; usa p. ej. \"~/Musica\"".to_string(),
        ));
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(ConfigError(
            "music_dir no puede estar vacío; usa p. ej. \"~/Musica\"".to_string(),
        ));
    }
    let path = expand_user(raw);
    if path.exists() && !path.is_dir() {
        return Err(ConfigError(format!(
            "music_dir {} existe pero no es una carpeta",
            path.display()
        )));
    }
    Ok(path)
}

/// Valida una tabla completa (con claves ya fusionadas) y devuelve un [`Config`].
pub fn validate(data: &Table, origin: &str) -> Result<Config, ConfigError> {
    let get = |key: &str| data.get(key).cloned().unwrap_or_else(empty_value);
    let music_dir = validate_music_dir(&get("music_dir"))?;
    let fmt = validate_format(&get("format"))?;
    let quality = validate_quality(&fmt, &get("quality"))?;
    let cookies = match data.get("cookies_from_browser") {
        None => String::new(),
        Some(Value::String(text)) => text.trim().to_string(),
        Some(other) => {
            return Err(ConfigError(format!(
                "{origin}: cookies_from_browser debe ser un texto, se recibió {}",
                describe_value(other)
            )));
        }
    };
    let proxy = match data.get("proxy") {
        None => String::new(),
        Some(other) => {
            validate_proxy(other).map_err(|err| ConfigError(format!("{origin}: {err}")))?
        }
    };
    let persist = validate_persist(&get("persist"))?;
    let retries = validate_retries(&get("retries"))?;
    Ok(Config {
        music_dir,
        format: fmt,
        quality,
        cookies_from_browser: cookies,
        proxy,
        persist,
        retries,
        config_file: None,
    })
}

/// `proxy` admite vacío (conexión directa) o una URL con uno de los
/// esquemas de [`PROXY_SCHEMES`]; eso es justo lo que entiende yt-dlp.
pub fn validate_proxy(value: &Value) -> Result<String, ConfigError> {
    let Value::String(raw) = value else {
        return Err(ConfigError(format!(
            "proxy debe ser un texto, se recibió {}",
            describe_value(value)
        )));
    };
    let text = raw.trim().to_string();
    if text.is_empty() {
        return Ok(String::new());
    }
    if text.chars().any(char::is_whitespace) {
        return Err(ConfigError(format!(
            "proxy {text:?} lleva espacios; usa p. ej. \"http://127.0.0.1:8080\""
        )));
    }
    if !PROXY_SCHEMES.iter().any(|scheme| text.starts_with(scheme)) {
        return Err(ConfigError(format!(
            "proxy {text:?} necesita esquema; usa uno de: {}",
            PROXY_SCHEMES.join(", ")
        )));
    }
    Ok(text)
}

/// `persist` acepta booleano o texto («true»/«1»/«sí», «false»/«0»/«no»).
pub fn validate_persist(value: &Value) -> Result<bool, ConfigError> {
    match value {
        Value::Boolean(flag) => Ok(*flag),
        Value::String(raw) => match raw.trim().to_lowercase().as_str() {
            "true" | "1" | "si" | "sí" | "yes" => Ok(true),
            "false" | "0" | "no" => Ok(false),
            other => Err(ConfigError(format!(
                "persist debe ser true o false, se recibió {other:?}"
            ))),
        },
        other => Err(ConfigError(format!(
            "persist debe ser true o false, se recibió {}",
            describe_value(other)
        ))),
    }
}

/// `retries` acepta número o texto numérico, dentro de [`RETRIES_RANGE`].
pub fn validate_retries(value: &Value) -> Result<i64, ConfigError> {
    let text = match value {
        Value::Integer(number) => number.to_string(),
        Value::String(text) => text.trim().to_string(),
        other => {
            return Err(ConfigError(format!(
                "retries debe ser un número, se recibió {}",
                describe_value(other)
            )));
        }
    };
    let retries: i64 = text.parse().map_err(|_| {
        ConfigError(format!(
            "retries {text:?} no es un número; usa entre {} y {}",
            RETRIES_RANGE.start(),
            RETRIES_RANGE.end()
        ))
    })?;
    if !RETRIES_RANGE.contains(&retries) {
        return Err(ConfigError(format!(
            "retries {retries} fuera de rango; usa entre {} y {}",
            RETRIES_RANGE.start(),
            RETRIES_RANGE.end()
        )));
    }
    Ok(retries)
}

/// Carga la configuración con la prioridad documentada al inicio.
///
/// Devuelve la configuración y los avisos (claves desconocidas del archivo).
/// `path` permite probar con un archivo concreto y `env` inyectar variables
/// de entorno; si algo es inválido se devuelve [`ConfigError`] con un mensaje
/// claro.
pub fn load_config(
    path: Option<&Path>,
    env: &HashMap<String, String>,
) -> Result<(Config, Vec<String>), ConfigError> {
    let path = path.map(PathBuf::from).unwrap_or_else(config_path);
    let mut data = default_table();
    let mut config_file = None;
    let mut warnings = Vec::new();

    if path.is_file() {
        config_file = Some(path.clone());
        let table = read_file(&path)?;
        for (key, value) in table {
            if KEYS.contains(&key.as_str()) {
                data.insert(key, value);
            } else {
                warnings.push(format!(
                    "{}: clave desconocida «{key}» ignorada (válidas: {})",
                    path.display(),
                    KEYS.join(", ")
                ));
            }
        }
    }

    // Variables de entorno (SYNGET_*).
    let env_map = [
        ("SYNGET_MUSIC_DIR", "music_dir"),
        ("SYNGET_FORMAT", "format"),
        ("SYNGET_QUALITY", "quality"),
        ("SYNGET_COOKIES_FROM_BROWSER", "cookies_from_browser"),
        ("SYNGET_PROXY", "proxy"),
        ("SYNGET_PERSIST", "persist"),
        ("SYNGET_RETRIES", "retries"),
    ];
    for (var, key) in env_map {
        let value = env.get(var).map(|value| value.trim()).unwrap_or("");
        if !value.is_empty() {
            data.insert(key.to_string(), Value::String(value.to_string()));
        }
    }

    let mut config = validate(&data, "configuración")?;
    config.config_file = config_file;
    Ok((config, warnings))
}

/// Carga con el entorno real del proceso.
pub fn load() -> Result<(Config, Vec<String>), ConfigError> {
    let env: HashMap<String, String> = std::env::vars().collect();
    load_config(None, &env)
}

/// Opciones de la línea de comandos que pueden sobrescribir la configuración.
#[derive(Clone, Debug, Default)]
pub struct CliOverrides {
    pub format: Option<String>,
    pub quality: Option<String>,
    pub output_dir: Option<String>,
    pub cookies_from_browser: Option<String>,
    pub proxy: Option<String>,
}

/// Devuelve una copia de `config` con las opciones CLI aplicadas y validadas.
pub fn apply_cli(config: &Config, overrides: &CliOverrides) -> Result<Config, ConfigError> {
    let mut data = default_table();
    data.insert(
        "music_dir".to_string(),
        Value::String(config.music_dir.to_string_lossy().into_owned()),
    );
    data.insert("format".to_string(), Value::String(config.format.clone()));
    data.insert("quality".to_string(), Value::String(config.quality.clone()));
    data.insert(
        "cookies_from_browser".to_string(),
        Value::String(config.cookies_from_browser.clone()),
    );
    data.insert("proxy".to_string(), Value::String(config.proxy.clone()));
    // La CLI no tiene banderas para estas dos claves: se conservan tal cual.
    data.insert("persist".to_string(), Value::Boolean(config.persist));
    data.insert("retries".to_string(), Value::Integer(config.retries));
    if let Some(dir) = overrides.output_dir.as_deref() {
        data.insert("music_dir".to_string(), Value::String(dir.to_string()));
    }
    if let Some(fmt) = overrides.format.as_deref() {
        data.insert("format".to_string(), Value::String(fmt.to_string()));
    }
    if let Some(quality) = overrides.quality.as_deref() {
        data.insert("quality".to_string(), Value::String(quality.to_string()));
    }
    if let Some(cookies) = overrides.cookies_from_browser.as_deref() {
        data.insert(
            "cookies_from_browser".to_string(),
            Value::String(cookies.to_string()),
        );
    }
    if let Some(proxy) = overrides.proxy.as_deref() {
        data.insert("proxy".to_string(), Value::String(proxy.to_string()));
    }
    let mut merged = validate(&data, "opciones de la CLI")?;
    merged.config_file = config.config_file.clone();
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn write_config(dir: &Path, text: &str) -> PathBuf {
        let path = dir.join("config.toml");
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn ruta_respetando_xdg() {
        let path = config_path_with(Some("/tmp/xdg-prueba"));
        assert_eq!(path, PathBuf::from("/tmp/xdg-prueba/synget/config.toml"));
        // con tilde se expande
        let expanded = config_path_with(Some("~/otro"));
        assert!(expanded.ends_with("otro/synget/config.toml"));
    }

    #[test]
    fn valores_predeterminados_sin_archivo() {
        let dir = tempfile::tempdir().unwrap();
        let (config, warnings) =
            load_config(Some(&dir.path().join("no-existe.toml")), &env_map(&[])).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(config.format, "mp3");
        assert_eq!(config.quality, "192");
        assert_eq!(config.cookies_from_browser, "");
        assert_eq!(config.music_dir, expand_user("~/Musica"));
        assert_eq!(config.config_file, None);
    }

    #[test]
    fn archivo_sobrescribe_predeterminados() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(
            dir.path(),
            "music_dir = \"/tmp/musica-config\"\nformat = \"opus\"\nquality = \"0\"\n",
        );
        let (config, _) = load_config(Some(&path), &env_map(&[])).unwrap();
        assert_eq!(config.music_dir, PathBuf::from("/tmp/musica-config"));
        assert_eq!(config.format, "opus");
        assert_eq!(config.quality, "0");
        assert_eq!(config.config_file, Some(path));
    }

    #[test]
    fn entorno_gana_al_archivo() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "format = \"opus\"\n");
        let env = env_map(&[("SYNGET_FORMAT", "m4a"), ("SYNGET_QUALITY", " 256 ")]);
        let (config, _) = load_config(Some(&path), &env).unwrap();
        assert_eq!(config.format, "m4a");
        assert_eq!(config.quality, "256");
    }

    #[test]
    fn claves_desconocidas_avisan() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "format = \"mp3\"\nzona_horaria = \"Madrid\"\n");
        let (_, warnings) = load_config(Some(&path), &env_map(&[])).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("zona_horaria"));
        assert!(warnings[0].contains("ignorada"));
    }

    #[test]
    fn proxy_valida_y_recorta() {
        assert_eq!(
            validate_proxy(&Value::String(" http://127.0.0.1:8080 ".into())).unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(validate_proxy(&Value::String("  ".into())).unwrap(), "");
        assert!(validate_proxy(&Value::String("socks5h://127.0.0.1:9050".into())).is_ok());
        // sin esquema
        let sin = validate_proxy(&Value::String("127.0.0.1:8080".into())).unwrap_err();
        assert!(sin.to_string().contains("necesita esquema"));
        // con espacios dentro
        let espacios = validate_proxy(&Value::String("http://a b".into())).unwrap_err();
        assert!(espacios.to_string().contains("lleva espacios"));
        // tipo equivocado
        let tipo = validate_proxy(&Value::Integer(5)).unwrap_err();
        assert!(tipo.to_string().contains("proxy debe ser un texto"));

        // desde el archivo de configuración y con el entorno por encima
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "proxy = \"http://127.0.0.1:8080\"\n");
        let (config, _) = load_config(Some(&path), &env_map(&[])).unwrap();
        assert_eq!(config.proxy, "http://127.0.0.1:8080");
        let env = env_map(&[("SYNGET_PROXY", "socks5://127.0.0.1:9050")]);
        let (config, _) = load_config(Some(&path), &env).unwrap();
        assert_eq!(config.proxy, "socks5://127.0.0.1:9050");
        // sin proxy por defecto: conexión directa
        let (config, _) =
            load_config(Some(&dir.path().join("no-existe.toml")), &env_map(&[])).unwrap();
        assert_eq!(config.proxy, "");
        // el archivo con un proxy inválido da error claro
        let malo = write_config(&dir.path().join("malo"), "proxy = \"127.0.0.1\"\n");
        let error = load_config(Some(&malo), &env_map(&[])).unwrap_err();
        assert!(error.to_string().contains("necesita esquema"));
    }

    #[test]
    fn toml_invalido_da_error_claro() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "music_dir = [roto\n");
        let error = load_config(Some(&path), &env_map(&[])).unwrap_err();
        assert!(error.to_string().contains("no es TOML válido"));
    }

    #[test]
    fn formato_invalido() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "format = \"flac\"\n");
        let error = load_config(Some(&path), &env_map(&[])).unwrap_err();
        assert!(error.to_string().contains("\"flac\" no es admitido"));
        assert!(error.to_string().contains("mp3, m4a, opus"));
    }

    #[test]
    fn formato_no_texto() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "format = 7\n");
        let error = load_config(Some(&path), &env_map(&[])).unwrap_err();
        assert!(error.to_string().contains("format debe ser un texto"));
    }

    #[test]
    fn calidad_valida_rangos() {
        assert_eq!(
            validate_quality("mp3", &Value::String("320".into())).unwrap(),
            "320"
        );
        assert_eq!(
            validate_quality("opus", &Value::Integer(512)).unwrap(),
            "512"
        );
        assert_eq!(
            validate_quality("mp3", &Value::String("0".into())).unwrap(),
            "0"
        );
        // «0» vale para cualquier formato
        assert_eq!(validate_quality("opus", &Value::Integer(0)).unwrap(), "0");

        let fuera = validate_quality("mp3", &Value::Integer(321)).unwrap_err();
        assert!(fuera.to_string().contains("fuera de rango"));
        let opus_alto = validate_quality("opus", &Value::Integer(600)).unwrap_err();
        assert!(opus_alto.to_string().contains("512"));
        let no_numero = validate_quality("mp3", &Value::String("muchos".into())).unwrap_err();
        assert!(no_numero.to_string().contains("no es un número"));
        let vacia = validate_quality("mp3", &Value::String("  ".into())).unwrap_err();
        assert!(vacia.to_string().contains("no puede estar vacío"));
        let tipo = validate_quality("mp3", &Value::Boolean(true)).unwrap_err();
        assert!(tipo.to_string().contains("texto o número"));
    }

    #[test]
    fn music_dir_imposible() {
        let dir = tempfile::tempdir().unwrap();
        // vacío
        let error = validate_music_dir(&Value::String("  ".into())).unwrap_err();
        assert!(error.to_string().contains("no puede estar vacío"));
        // archivo en lugar de carpeta
        let file = dir.path().join("soy-un-archivo");
        std::fs::write(&file, b"x").unwrap();
        let error =
            validate_music_dir(&Value::String(file.to_string_lossy().into_owned())).unwrap_err();
        assert!(error.to_string().contains("existe pero no es una carpeta"));
    }

    #[test]
    fn tilde_se_expande() {
        let expanded = expand_user("~/Musica");
        assert!(expanded.is_absolute());
        assert!(expanded.to_string_lossy().ends_with("/Musica"));
        assert_eq!(
            expand_user("/ruta/absoluta"),
            PathBuf::from("/ruta/absoluta")
        );
    }

    #[test]
    fn cli_gana_a_todo() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "format = \"opus\"\nquality = \"96\"\n");
        let env = env_map(&[("SYNGET_FORMAT", "m4a")]);
        let (config, _) = load_config(Some(&path), &env).unwrap();
        let overrides = CliOverrides {
            format: Some("mp3".to_string()),
            quality: Some("0".to_string()),
            output_dir: Some("/tmp/salida-cli".to_string()),
            cookies_from_browser: Some("firefox".to_string()),
            proxy: Some("http://127.0.0.1:8080".to_string()),
        };
        let merged = apply_cli(&config, &overrides).unwrap();
        assert_eq!(merged.format, "mp3");
        assert_eq!(merged.quality, "0");
        assert_eq!(merged.music_dir, PathBuf::from("/tmp/salida-cli"));
        assert_eq!(merged.cookies_from_browser, "firefox");
        assert_eq!(merged.proxy, "http://127.0.0.1:8080");
        assert_eq!(merged.config_file, Some(path));
    }

    #[test]
    fn cli_invalida_se_detecta() {
        let config = Config {
            music_dir: PathBuf::from("/tmp/x"),
            format: "mp3".to_string(),
            quality: "192".to_string(),
            cookies_from_browser: String::new(),
            proxy: String::new(),
            persist: true,
            retries: 3,
            config_file: None,
        };
        let overrides = CliOverrides {
            quality: Some("9999".to_string()),
            ..Default::default()
        };
        let error = apply_cli(&config, &overrides).unwrap_err();
        assert!(error.to_string().contains("fuera de rango"));
    }

    #[test]
    fn cookies_que_no_son_texto() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "cookies_from_browser = 5\n");
        let error = load_config(Some(&path), &env_map(&[])).unwrap_err();
        assert!(error
            .to_string()
            .contains("cookies_from_browser debe ser un texto"));
    }

    #[test]
    fn persist_y_retries_por_defecto() {
        let dir = tempfile::tempdir().unwrap();
        let (config, _) =
            load_config(Some(&dir.path().join("no-existe.toml")), &env_map(&[])).unwrap();
        assert!(config.persist);
        assert_eq!(config.retries, DEFAULT_RETRIES);
    }

    #[test]
    fn persist_y_retries_desde_archivo_y_env() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "persist = false\nretries = 7\n");
        let (config, _) = load_config(Some(&path), &env_map(&[])).unwrap();
        assert!(!config.persist);
        assert_eq!(config.retries, 7);
        // el entorno gana al archivo
        let env = env_map(&[("SYNGET_PERSIST", "1"), ("SYNGET_RETRIES", "0")]);
        let (config, _) = load_config(Some(&path), &env).unwrap();
        assert!(config.persist);
        assert_eq!(config.retries, 0);
        // apply_cli las conserva (la CLI no tiene banderas para eso)
        let merged = apply_cli(&config, &CliOverrides::default()).unwrap();
        assert!(merged.persist);
        assert_eq!(merged.retries, 0);
    }

    #[test]
    fn persist_acepta_textos_y_rechaza_otros() {
        // textos que activan
        for text in ["true", "TRUE", "1", "sí", "yes"] {
            assert!(
                validate_persist(&Value::String(text.into())).unwrap(),
                "{text}"
            );
        }
        // textos que desactivan
        for text in ["false", "0", "no"] {
            assert!(
                !validate_persist(&Value::String(text.into())).unwrap(),
                "{text}"
            );
        }
        assert!(validate_persist(&Value::Boolean(true)).unwrap());
        let malo = validate_persist(&Value::String("quizá".into())).unwrap_err();
        assert!(malo.to_string().contains("true o false"));
        let tipo = validate_persist(&Value::Integer(1)).unwrap_err();
        assert!(tipo.to_string().contains("true o false"));
    }

    #[test]
    fn retries_valida_rango() {
        assert_eq!(validate_retries(&Value::Integer(10)).unwrap(), 10);
        assert_eq!(validate_retries(&Value::String(" 5 ".into())).unwrap(), 5);
        let alto = validate_retries(&Value::Integer(11)).unwrap_err();
        assert!(alto.to_string().contains("fuera de rango"));
        let negativo = validate_retries(&Value::Integer(-1)).unwrap_err();
        assert!(negativo.to_string().contains("fuera de rango"));
        let texto = validate_retries(&Value::String("muchos".into())).unwrap_err();
        assert!(texto.to_string().contains("no es un número"));
        let dir = tempfile::tempdir().unwrap();
        let path = write_config(dir.path(), "retries = \"x\"\n");
        assert!(load_config(Some(&path), &env_map(&[])).is_err());
    }
}
