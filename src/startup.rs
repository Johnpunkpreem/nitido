//! Iniciar con Windows. El registro es la única fuente: así coincide con el Administrador de tareas.

use std::io::Result;
use std::path::Path;

use windows_registry::CURRENT_USER;

/// Lo pasa Windows al iniciar sesión: Nítido arranca sin abrir el panel.
pub const BACKGROUND: &str = "--segundo-plano";

const NAME: &str = "Nitido";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Aquí anota Windows lo que se apaga desde el Administrador de tareas.
const APPROVED: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

pub fn enabled() -> bool {
    registered().is_some() && !blocked()
}

pub fn set(on: bool) -> Result<()> {
    if !on {
        return match registered() {
            Some(_) => Ok(CURRENT_USER.create(RUN)?.remove_value(NAME)?),
            None => Ok(()),
        };
    }
    register()?;
    if blocked() {
        CURRENT_USER.create(APPROVED)?.remove_value(NAME)?;
    }
    Ok(())
}

/// Si Nítido se movió de carpeta, Windows ya no lo encontraría: se corrige la ruta.
pub fn repair() {
    if registered().is_some_and(|c| program(&c).is_some_and(|p| !Path::new(p).is_file())) {
        let _ = register();
    }
}

fn register() -> Result<()> {
    let exe = std::env::current_exe()?;
    CURRENT_USER.create(RUN)?.set_string(NAME, command(&exe.to_string_lossy()))?;
    Ok(())
}

fn registered() -> Option<String> {
    CURRENT_USER.open(RUN).ok()?.get_string(NAME).ok()
}

fn blocked() -> bool {
    CURRENT_USER
        .open(APPROVED)
        .and_then(|k| k.get_value(NAME))
        .is_ok_and(|v| is_blocked(&v))
}

/// El primer byte es impar cuando está apagado.
fn is_blocked(value: &[u8]) -> bool {
    value.first().is_some_and(|b| b & 1 == 1)
}

fn command(exe: &str) -> String {
    format!("\"{exe}\" {BACKGROUND}")
}

fn program(command: &str) -> Option<&str> {
    command.strip_prefix('"')?.split('"').next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_ruta_puede_llevar_espacios() {
        let exe = r"C:\Mis cosas\Nitido.exe";
        assert_eq!(command(exe), r#""C:\Mis cosas\Nitido.exe" --segundo-plano"#);
        assert_eq!(program(&command(exe)), Some(exe));
    }

    #[test]
    fn respeta_el_administrador_de_tareas() {
        assert!(is_blocked(&[3, 0, 0, 0]));
        assert!(!is_blocked(&[2, 0, 0, 0]));
        assert!(!is_blocked(&[]));
    }

    /// Cambia el registro de verdad y lo restaura: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn enciende_y_apaga() {
        let before = registered();
        let was_blocked = blocked();
        set(true).unwrap();
        assert!(enabled());
        let approved = CURRENT_USER.create(APPROVED).unwrap();
        approved.set_value(NAME, &windows_registry::Value::from([3u8, 0, 0, 0])).unwrap();
        assert!(!enabled());
        set(true).unwrap();
        assert!(enabled());
        set(false).unwrap();
        assert!(!enabled() && registered().is_none());
        set(false).unwrap();
        // Una ruta que ya no existe se corrige; una válida no se toca.
        let run = CURRENT_USER.create(RUN).unwrap();
        run.set_string(NAME, command(r"C:\no existe\Nitido.exe")).unwrap();
        repair();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(registered().unwrap(), command(&exe.to_string_lossy()));
        let valid = command(r"C:\Windows\notepad.exe");
        run.set_string(NAME, &valid).unwrap();
        repair();
        assert_eq!(registered().unwrap(), valid);

        run.remove_value(NAME).unwrap();
        if let Some(b) = before {
            run.set_string(NAME, b).unwrap();
        }
        if was_blocked {
            approved.set_value(NAME, &windows_registry::Value::from([3u8, 0, 0, 0])).unwrap();
        }
    }
}
