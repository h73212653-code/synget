//! Diagnóstico de errores: clasifica fallos y propone soluciones.
//!
//! La idea es que un mensaje como «no pude descargar» nunca aparezca solo: se
//! distingue si el problema es de red, una dependencia ausente (ffmpeg), las
//! cookies/verificación de YouTube, la conversión con FFmpeg o los permisos del
//! sistema de archivos.

use std::fmt;

/// Cadenas que indican verificación/cookies de YouTube.
const COOKIE_MARKERS: [&str; 5] = [
    "sign in to confirm",
    "cookies must be provided",
    "cookies are needed",
    "login to youtube",
    "account specific",
];

/// Errores de red (con o sin cadena de causas de yt-dlp).
const NETWORK_MARKERS: [&str; 11] = [
    "unable to download",
    "urlopen error",
    "getaddrinfo failed",
    "name or service not known",
    "temporary failure in name resolution",
    "network is unreachable",
    "connection reset",
    "connection refused",
    "connection aborted",
    "timed out",
    "no route to host",
];

/// ffmpeg/ffprobe ausente o dañado.
const DEPENDENCY_MARKERS: [&str; 6] = [
    "ffmpeg not found",
    "ffprobe not found",
    "install ffmpeg",
    "ffmpeg is not installed",
    "no such file or directory: 'ffmpeg",
    "executable ffmpeg",
];

/// La conversión/postprocesado con FFmpeg falló.
const FFMPEG_MARKERS: [&str; 8] = [
    "post-processing",
    "postprocessing",
    "postprocessor",
    "ffmpeg failed",
    "ffmpeg error",
    "conversion",
    "ffmpegextractaudio",
    "embedthumbnail",
];

/// Permisos del sistema de archivos.
const PERMISSION_MARKERS: [&str; 2] = ["permission denied", "read-only file system"];

/// Categoría de un fallo, para poder mostrar pistas útiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Network,
    Dependency,
    Cookies,
    Ffmpeg,
    Permissions,
    Unknown,
}

impl ErrorKind {
    /// Etiqueta en español para mostrar al usuario.
    pub fn label(&self) -> &'static str {
        match self {
            ErrorKind::Network => "red",
            ErrorKind::Dependency => "dependencia ausente",
            ErrorKind::Cookies => "verificación de YouTube",
            ErrorKind::Ffmpeg => "conversión con FFmpeg",
            ErrorKind::Permissions => "permisos",
            ErrorKind::Unknown => "desconocido",
        }
    }

    /// Pista concreta para resolver el problema.
    pub fn hint(&self) -> &'static str {
        match self {
            ErrorKind::Network => {
                "revisa tu conexión o vuelve a intentarlo más tarde; \
                 YouTube puede estar bloqueando tu IP temporalmente"
            }
            ErrorKind::Dependency => {
                "falta ffmpeg o está dañado; instálalo (Arch: sudo pacman -S ffmpeg, \
                 Debian: sudo apt install ffmpeg, Fedora: sudo dnf install ffmpeg)"
            }
            ErrorKind::Cookies => {
                "YouTube pide verificación; pon cookies_from_browser = \"firefox\" \
                 (o tu navegador) en la configuración y actualiza yt-dlp"
            }
            ErrorKind::Ffmpeg => {
                "la conversión con FFmpeg falló; comprueba que ffmpeg funciona \
                 (ffmpeg -version) y que el archivo de origen no esté dañado"
            }
            ErrorKind::Permissions => {
                "sin permisos de escritura; revisa la propiedad de la carpeta de \
                 destino (chmod/chown) o cambia music_dir"
            }
            ErrorKind::Unknown => "",
        }
    }
}

/// Resultado de diagnosticar un error: mensaje limpio + categoría + pista.
#[derive(Clone, Debug)]
pub struct Diagnosis {
    pub kind: ErrorKind,
    /// Primera línea del error original, limpia.
    pub message: String,
    /// Pista concreta para resolverlo.
    pub hint: &'static str,
}

/// Devuelve la primera línea del error, sin prefijos ruidosos.
pub fn clean_error(text: &str) -> String {
    let trimmed = text.trim();
    let text = trimmed
        .strip_prefix("ERROR: ")
        .or_else(|| trimmed.strip_prefix("Error: "))
        .unwrap_or(trimmed);
    let first_line = text.lines().next().unwrap_or("");
    let mut cleaned: String = first_line.chars().take(160).collect();
    if cleaned.is_empty() {
        cleaned.push_str("error desconocido");
    }
    cleaned
}

fn contains_any(text_lower: &str, markers: &[&str]) -> bool {
    markers.iter().any(|marker| text_lower.contains(marker))
}

/// Clasifica el texto de un error (típicamente stderr de yt-dlp) en un
/// [`ErrorKind`], siguiendo los mismos marcadores que la versión anterior.
pub fn classify(text: &str) -> ErrorKind {
    let lower = text.to_lowercase();
    if contains_any(&lower, &PERMISSION_MARKERS) {
        return ErrorKind::Permissions;
    }
    if contains_any(&lower, &COOKIE_MARKERS) {
        return ErrorKind::Cookies;
    }
    if contains_any(&lower, &DEPENDENCY_MARKERS) {
        return ErrorKind::Dependency;
    }
    if contains_any(&lower, &NETWORK_MARKERS) {
        return ErrorKind::Network;
    }
    if contains_any(&lower, &FFMPEG_MARKERS) {
        return ErrorKind::Ffmpeg;
    }
    ErrorKind::Unknown
}

/// Combina el mensaje limpio del error con su categoría y una pista.
pub fn diagnose(text: &str) -> Diagnosis {
    let kind = classify(text);
    Diagnosis {
        kind,
        message: clean_error(text),
        hint: kind.hint(),
    }
}

/// Mensaje final para mostrar al usuario: error + pista opcional.
pub fn describe_error(text: &str) -> String {
    let diagnosis = diagnose(text);
    if diagnosis.hint.is_empty() {
        diagnosis.message
    } else {
        format!("{} · {}", diagnosis.message, diagnosis.hint)
    }
}

/// Error de descarga ya con su diagnóstico hecho.
#[derive(Debug)]
pub struct DescribedError {
    pub kind: ErrorKind,
    pub message: String,
    pub hint: &'static str,
}

impl fmt::Display for DescribedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.hint.is_empty() {
            f.write_str(&self.message)
        } else {
            write!(f, "{} · {}", self.message, self.hint)
        }
    }
}

impl std::error::Error for DescribedError {}

impl DescribedError {
    pub fn new(text: &str) -> Self {
        let diagnosis = diagnose(text);
        DescribedError {
            kind: diagnosis.kind,
            message: diagnosis.message,
            hint: diagnosis.hint,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limpia_prefijos_y_trunca() {
        assert_eq!(clean_error("ERROR: algo roto\nmás líneas"), "algo roto");
        assert_eq!(clean_error("Error: otro"), "otro");
        assert_eq!(clean_error(""), "error desconocido");
        let largo = "x".repeat(300);
        assert_eq!(clean_error(&largo).chars().count(), 160);
    }

    #[test]
    fn clasifica_cookies() {
        let text = "ERROR: Sign in to confirm you're not a bot";
        assert_eq!(classify(text), ErrorKind::Cookies);
        assert_eq!(classify("cookies must be provided"), ErrorKind::Cookies);
    }

    #[test]
    fn clasifica_red() {
        assert_eq!(
            classify("ERROR: Unable to download webpage: urlopen error timed out"),
            ErrorKind::Network
        );
        assert_eq!(classify("connection refused"), ErrorKind::Network);
        assert_eq!(
            classify("Temporary failure in name resolution"),
            ErrorKind::Network
        );
    }

    #[test]
    fn clasifica_dependencias_y_ffmpeg() {
        assert_eq!(classify("ffmpeg not found"), ErrorKind::Dependency);
        assert_eq!(
            classify("ERROR: PostProcessing: Conversion failed"),
            ErrorKind::Ffmpeg
        );
        assert_eq!(classify("postprocessor exploded"), ErrorKind::Ffmpeg);
    }

    #[test]
    fn clasifica_permisos() {
        assert_eq!(
            classify("Permission denied: /home/x/Musica"),
            ErrorKind::Permissions
        );
        assert_eq!(classify("read-only file system"), ErrorKind::Permissions);
    }

    #[test]
    fn desconocido_por_defecto() {
        assert_eq!(classify("ERROR: algo rarísimo"), ErrorKind::Unknown);
        assert_eq!(ErrorKind::Unknown.hint(), "");
    }

    #[test]
    fn describe_con_pista() {
        let text = "ERROR: Sign in to confirm you're not a bot";
        let described = describe_error(text);
        assert!(described.starts_with("Sign in to confirm"));
        assert!(described.contains("cookies_from_browser"));

        let sin_pista = describe_error("ERROR: cosa extrana");
        assert_eq!(sin_pista, "cosa extrana");
    }

    #[test]
    fn prioridades_de_marcadores() {
        // «permission denied» gana a marcadores de red aunque aparezcan después.
        let text = "ERROR: unable to download: permission denied on /tmp";
        assert_eq!(classify(text), ErrorKind::Permissions);
        // Las cookies se mencionan en muchos errores de YouTube: ganan a red.
        let text = "ERROR: Unable to download: Sign in to confirm";
        assert_eq!(classify(text), ErrorKind::Cookies);
    }
}
