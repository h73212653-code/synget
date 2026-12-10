//! Pruebas de integración del descargador contra un servidor HTTP local.
//!
//! No tocan YouTube ni ninguna red externa: levantan un servidor en
//! 127.0.0.1 que sirve un WAV de prueba y verifican el flujo completo con
//! yt-dlp real (descarga → conversión con ffmpeg → ruta final) y la política
//! de «no sobrescribir» en la segunda pasada.
//!
//! Si `yt-dlp` o `ffmpeg` no están en PATH, la prueba se salta en desarrollo
//! local; en CI (entorno `CI`) falla, porque el workflow los instala
//! explícitamente y una prueba saltada en secreto engañaría a todos.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use synget::downloader::{Downloader, ProgressStatus};

/// ¿Está `yt-dlp` disponible en PATH?
fn yt_dlp_available() -> bool {
    std::process::Command::new("yt-dlp")
        .arg("--version")
        .output()
        .is_ok()
}

/// ¿Está `ffmpeg` disponible en PATH?
fn ffmpeg_available() -> bool {
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok()
}

/// Construye un WAV PCM mono de 1 segundo con un tono suave (440 Hz).
fn make_wav() -> Vec<u8> {
    let sample_rate: u32 = 8000;
    let samples: usize = 8000;
    let data_len = (samples * 2) as u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    bytes.extend_from_slice(&2u16.to_le_bytes()); // block align
    bytes.extend_from_slice(&16u16.to_le_bytes()); // bits por muestra
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for index in 0..samples {
        let value = ((index as f64 * 2.0 * std::f64::consts::PI * 440.0 / 8000.0).sin() * 2000.0)
            .round() as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// Sirve `body` en 127.0.0.1:0 (varias conexiones) y devuelve su dirección.
fn spawn_server(body: Vec<u8>) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("no pude abrir el puerto local");
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        // yt-dlp puede abrir varias conexiones (sondeo, descarga, …)
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                break;
            };
            let body = body.clone();
            std::thread::spawn(move || {
                // consume la petición (no nos interesan las cabeceras)
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            });
        }
    });
    address
}

#[test]
fn descarga_conversión_y_sin_duplicados() {
    if !yt_dlp_available() {
        if std::env::var_os("CI").is_some() {
            panic!("yt-dlp no está en PATH: el CI debe instalarlo (ci.yml)");
        }
        eprintln!("AVISO: yt-dlp no está en PATH; me salto la prueba de integración");
        return;
    }
    if !ffmpeg_available() {
        if std::env::var_os("CI").is_some() {
            panic!("ffmpeg no está en PATH: el CI debe instalarlo (ci.yml)");
        }
        eprintln!("AVISO: ffmpeg no está en PATH; me salto la prueba de integración");
        return;
    }

    let outdir = tempfile::tempdir().unwrap();
    let address = spawn_server(make_wav());
    let url = format!("http://{address}/cancion-de-prueba.wav");

    let downloader = Downloader::new(
        outdir.path().to_str().unwrap(),
        "mp3",
        "0", // máxima calidad
        "",
        3,
        "",
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let pause = Arc::new(AtomicBool::new(false));

    // Primera descarga: archivo fresco → descarga + conversión a mp3.
    let mut vistos = Vec::new();
    let path = downloader
        .download(
            &url,
            &mut |progress| vistos.push(progress),
            &cancel,
            &pause,
            &mut || {},
        )
        .expect("la descarga debería funcionar");
    assert!(path.exists(), "el archivo final existe: {}", path.display());
    assert_eq!(path.extension().unwrap(), "mp3", "ffmpeg convirtió a mp3");
    assert_eq!(
        path.file_stem().unwrap().to_string_lossy(),
        "cancion-de-prueba",
        "el nombre sale del título"
    );
    assert!(
        vistos
            .iter()
            .any(|progress| progress.status == ProgressStatus::Downloading),
        "el descargador reportó progreso"
    );
    assert!(!vistos.is_empty(), "hubo al menos un evento de progreso");

    // Segunda descarga: el archivo ya existe → yt-dlp lo salta y devuelve la
    // misma ruta (decisión documentada: nunca sobrescribir ni duplicar).
    let cancel2 = Arc::new(AtomicBool::new(false));
    let pause2 = Arc::new(AtomicBool::new(false));
    let path2 = downloader
        .download(&url, &mut |_| {}, &cancel2, &pause2, &mut || {})
        .expect("re-descargar un archivo existente no falla");
    assert_eq!(path, path2, "devuelve la ruta existente, sin duplicados");
}
