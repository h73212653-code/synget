//! Funciones puras sin dependencias pesadas (fáciles de probar).

/// Determina si `text` parece un enlace (no valida que exista).
pub fn is_url(text: &str) -> bool {
    text.starts_with("http://")
        || text.starts_with("https://")
        || text.starts_with("www.")
        || text.contains("youtu.be/")
}

/// Segundos a `m:ss` o `h:mm:ss`; vacío si no hay duración.
pub fn format_duration(seconds: Option<f64>) -> String {
    let value = match seconds {
        Some(value) if value > 0.0 => value,
        _ => return String::new(),
    };
    let total = value as i64;
    let secs = total % 60;
    let minutes_total = total / 60;
    let minutes = minutes_total % 60;
    let hours = minutes_total / 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconoce_enlaces() {
        assert!(is_url("https://www.youtube.com/watch?v=abc"));
        assert!(is_url("http://ejemplo.com/a"));
        assert!(is_url("www.youtube.com/watch?v=abc"));
        assert!(is_url("algo youtu.be/abc final"));
        assert!(!is_url("lofi hip hop"));
        assert!(!is_url("youtube.com/watch?v=abc")); // sin esquema ni www.
        assert!(!is_url(""));
    }

    #[test]
    fn formatea_duracion() {
        assert_eq!(format_duration(None), "");
        assert_eq!(format_duration(Some(0.0)), "");
        assert_eq!(format_duration(Some(205.0)), "3:25");
        assert_eq!(format_duration(Some(59.0)), "0:59");
        assert_eq!(format_duration(Some(3725.0)), "1:02:05");
    }
}
