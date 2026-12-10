//! Control de procesos de la descarga: detener, reanudar y matar yt-dlp
//! **y todo su árbol**, sin dejar huérfanos.
//!
//! Cada descarga se lanza en su propio **grupo de procesos** (unix) o en su
//! propio **job object** (Windows); desde ahí las señales y la muerte caen
//! sobre todo lo que cuelgue de yt-dlp, sin necesidad de leer `/proc`:
//!
//! - **Unix (Linux, macOS, BSD)**: [`preparar`] pone al hijo en un grupo
//!   nuevo cuyo pgid es su propio pid; `killpg` detiene (`SIGSTOP`),
//!   continúa (`SIGCONT`) y mata (`SIGKILL`) el grupo entero (ffmpeg
//!   incluido). Funciona igual en Linux, macOS y BSD.
//! - **Windows**: no existe `SIGSTOP`, así que la **pausa no está
//!   disponible**: [`pause_soportada`] devuelve `false` y la interfaz lo
//!   dice (ofrece cancelar, no pausar). La cancelación sí es total: el hijo
//!   vive en un job object con `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`;
//!   terminarlo — o que SYNGET muera — se lleva por delante a todos los
//!   descendientes.

use std::io;
use std::process::Command;

/// Prepara el comando del hijo antes de lanzarlo: en unix lo pone en un
/// grupo de procesos nuevo (cuyo pgid es el pid del hijo). En Windows no
/// hace falta nada aquí: el job se adjunta después de lanzar.
pub fn preparar(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// ¿Esta plataforma puede pausar una descarga (SIGSTOP/SIGCONT)?
///
/// `true` en todo unix; `false` en Windows, donde no hay señal de parada:
/// la interfaz ofrece cancelar pero no pausar.
#[cfg(unix)]
pub const fn pause_soportada() -> bool {
    true
}

/// Igual, para plataformas sin señales de parada.
#[cfg(not(unix))]
pub const fn pause_soportada() -> bool {
    false
}

/// Controla el proceso de una descarga ya lanzada.
///
/// En unix guarda el pid raíz (que es el pgid del grupo) y manda señales
/// al grupo; en Windows guarda el handle del job object.
pub struct Grupo {
    #[cfg(unix)]
    pid: i32,
    /// Handle nativo del job object: en windows-sys `HANDLE` es un puntero
    /// opaco (`*mut c_void`), no un entero.
    #[cfg(windows)]
    job: windows_sys::Win32::Foundation::HANDLE,
}

/// Envuelve el handle nativo del job object de Windows (lo cierra al
/// soltarlo; con `KILL_ON_JOB_CLOSE`, eso mata a todos los descendientes).
#[cfg(windows)]
impl Drop for Grupo {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job);
        }
    }
}

impl Grupo {
    /// Adjunta el control al proceso recién lanzado: en unix basta con su
    /// pid (raíz del grupo); en Windows se crea el job object y se asigna
    /// el proceso.
    pub fn adjuntar(child: &mut std::process::Child) -> io::Result<Grupo> {
        #[cfg(unix)]
        {
            Ok(Grupo {
                pid: child.id() as i32,
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            let job = unsafe { crear_job() }?;
            let ok = unsafe {
                windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(
                    job,
                    child.as_raw_handle(),
                )
            };
            if ok == 0 {
                let err = io::Error::last_os_error();
                unsafe {
                    windows_sys::Win32::Foundation::CloseHandle(job);
                }
                return Err(err);
            }
            Ok(Grupo { job })
        }
    }

    /// Detiene la descarga con `SIGSTOP` a todo el grupo (pausa, Ctrl+P).
    /// En Windows no hay parada de procesos: no hace nada (la interfaz no
    /// ofrece la pausa allí, ver [`pause_soportada`]).
    pub fn detener(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::killpg(self.pid, libc::SIGSTOP);
        }
        #[cfg(not(unix))]
        {
            // sin mecánica de parada en esta plataforma
        }
    }

    /// Continúa una descarga detenida con `SIGCONT` al grupo (reanudar).
    pub fn continuar(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::killpg(self.pid, libc::SIGCONT);
        }
        #[cfg(not(unix))]
        {
            // sin mecánica de parada en esta plataforma
        }
    }

    /// Mata la descarga entera: primero despierta el grupo si estaba
    /// detenido (para que el `SIGKILL` no quede pendiente) y después
    /// termina todo el grupo — o el job object en Windows.
    pub fn matar(&mut self, detenido: bool) {
        #[cfg(unix)]
        {
            if detenido {
                unsafe {
                    libc::killpg(self.pid, libc::SIGCONT);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            unsafe {
                libc::killpg(self.pid, libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        {
            // sin pausa en Windows: «detenido» nunca llega como true
            let _ = detenido;
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(self.job, 1);
            }
        }
    }
}

/// Abre `ruta` con el explorador de archivos nativo y no espera a que
/// termine. Devuelve `Err` solo si ningún explorador arranca; la interfaz
/// lo convierte en un aviso, nunca en pánico.
pub fn abrir_carpeta(ruta: &std::path::Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        // xdg-open es el estándar freedesktop; gio (GLib) como respaldo
        let intento = Command::new("xdg-open")
            .arg(ruta)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match intento {
            Ok(_) => Ok(()),
            Err(error_xdg) => Command::new("gio")
                .arg("open")
                .arg(ruta)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map(|_| ())
                .map_err(|_| error_xdg),
        }
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(ruta)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
    }
    #[cfg(windows)]
    {
        // `cmd /c start "" "carpeta"`: el título vacío es obligatorio o
        // start se come la primera comilla como título de la ventana
        Command::new("cmd")
            .args(["/C", "start", "", &ruta.to_string_lossy()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = ruta;
        Err(io::Error::other(
            "sin explorador de archivos conocido en esta plataforma",
        ))
    }
}

/// Crea el job object de Windows con `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// Devuelve su handle nativo (`HANDLE`, un puntero opaco).
#[cfg(windows)]
unsafe fn crear_job() -> io::Result<windows_sys::Win32::Foundation::HANDLE> {
    use std::mem;
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }

    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let ok = SetInformationJobObject(
        job,
        JobObjectExtendedLimitInformation,
        &mut info as *mut _ as _,
        mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as _,
    );
    if ok == 0 {
        let err = io::Error::last_os_error();
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(job);
        }
        return Err(err);
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn matar_el_grupo_no_deja_huérfanos() {
        // «sleep 5 &» deja un hijo vivo cuyo pid se anota en un archivo;
        // tras matar el grupo, ese hijo debe haber muerto también.
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("hijo.pid");
        let script = format!("sleep 5 & echo $! > {}; wait", pidfile.display());
        let mut comando = Command::new("sh");
        comando.args(["-c", &script]);
        preparar(&mut comando);
        let mut sh = comando.stdout(std::process::Stdio::null()).spawn().unwrap();
        let mut grupo = Grupo::adjuntar(&mut sh).unwrap();

        // dar tiempo al hijo a nacer y anotar su pid
        for _ in 0..40 {
            if pidfile.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let hijo: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        grupo.matar(false);
        let _ = sh.wait();

        // el hijo ya no existe: kill(pid, 0) acaba fallando con ESRCH
        let mut muerto = false;
        for _ in 0..80 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            if unsafe { libc::kill(hijo, 0) } != 0 {
                muerto = true;
                break;
            }
        }
        assert!(muerto, "el hijo del grupo debe morir con el grupo");
    }

    #[cfg(unix)]
    #[test]
    fn detener_y_continuar_el_grupo() {
        // El script emite «paso» cada 300 ms: al detener el grupo dejan de
        // llegar líneas; al continuar, vuelven a llegar. La lectura viaja
        // por un hilo + canal con temporizador (como en producción): el
        // bucle comprueba líneas sin bloquearse.
        use std::sync::mpsc;

        let mut comando = Command::new("sh");
        comando.args([
            "-c",
            "i=0; while [ $i -lt 30 ]; do echo paso; i=$((i+1)); sleep 0.3; done",
        ]);
        preparar(&mut comando);
        let mut sh = comando
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut grupo = Grupo::adjuntar(&mut sh).unwrap();
        let mut lines = std::io::BufReader::new(sh.stdout.take().unwrap());
        let (line_tx, line_rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            use std::io::BufRead;
            let mut linea = String::new();
            loop {
                linea.clear();
                match lines.read_line(&mut linea) {
                    Ok(0) => break, // EOF: sh murió
                    Ok(_) => {
                        if linea.trim().is_empty() {
                            continue;
                        }
                        if line_tx.send(linea.clone()).is_err() {
                            break; // el receptor ya no escucha
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let espera = |d: u64| -> Option<String> {
            line_rx
                .recv_timeout(std::time::Duration::from_millis(d))
                .ok()
        };

        // la primera línea llega sin problema
        assert_eq!(espera(2000).as_deref(), Some("paso\n"), "primera línea");

        grupo.detener();
        std::thread::sleep(std::time::Duration::from_millis(900));
        // detenido: el hilo se queda bloqueado en read (toda la señal cae
        // sobre el grupo, incluido sh, que es quien escribe el tubo)
        assert!(
            espera(200).is_none(),
            "detenido: no debe llegar ninguna línea"
        );

        grupo.continuar();
        assert_eq!(
            espera(2000).as_deref(),
            Some("paso\n"),
            "reanudado: las líneas vuelven"
        );

        grupo.matar(true);
        let _ = sh.wait();
    }

    #[test]
    fn abrir_carpeta_no_falla_en_silencio() {
        // Ctrl+O: sin explorador instalado (típico en contenedores de CI)
        // debe devolver un error con texto, nunca quedarse colgado ni panicar
        let dir = tempfile::tempdir().unwrap();
        match abrir_carpeta(dir.path()) {
            Ok(()) => {}
            Err(err) => assert!(!err.to_string().is_empty()),
        }
    }
}
