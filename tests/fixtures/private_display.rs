//! Private Xvfb display shared by Linux CLI and recovery tests.
use std::process::Command;

pub(super) struct Display {
    pub(super) server: std::process::Child,
    pub(super) number: u16,
}

/// Xvfb writes its pid into the lock file of the display number it owns.
pub(super) fn lock_owner(number: u16) -> Option<u32> {
    std::fs::read_to_string(format!("/tmp/.X{number}-lock"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

impl Display {
    /// False while another server holds the number, as when this one lost a race.
    pub(super) fn owns_number(&self) -> bool {
        lock_owner(self.number) == Some(self.server.id())
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        use std::{process::Stdio, time::Duration};
        let mut exited = self.server.try_wait().ok().flatten().is_some();
        if !exited {
            // Ask first: on SIGTERM Xvfb removes its own lock file and socket.
            // `Child::kill` is SIGKILL, which leaves both behind. Only signal a
            // child that has not been reaped, so a recycled pid is never hit.
            let asked = Command::new("kill")
                .args(["-TERM", &self.server.id().to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            for _ in 0..100 {
                exited = self.server.try_wait().ok().flatten().is_some();
                if exited || !asked {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        if !exited {
            let _ = self.server.kill();
            let _ = self.server.wait();
        }
        // After SIGKILL (or a server that died on its own) clean up what it left
        // behind, but only when the lock names this server: after losing a race
        // the files belong to the winner.
        if self.owns_number() {
            let _ = std::fs::remove_file(format!("/tmp/.X{}-lock", self.number));
            let _ = std::fs::remove_file(format!("/tmp/.X11-unix/X{}", self.number));
        }
    }
}

/// Display numbers below this belong to real desktops: the login manager's X
/// server, and the XWayland that Wayland compositors start on :0 or :1. Test
/// servers must never be given a number a person could be using. `xvfb-run -a`
/// counts down from :99, so this range stays clear of it too.
pub(super) const PRIVATE_DISPLAYS: std::ops::RangeInclusive<u16> = 50..=98;

pub(super) fn start(screen: &str) -> Option<Display> {
    use std::{
        io::Read, os::unix::net::UnixStream, path::Path, process::Stdio, sync::Mutex,
        time::Duration,
    };
    // Tests run in parallel threads. Serialize claiming a number so two of
    // them cannot race for the same one.
    static CLAIM: Mutex<()> = Mutex::new(());
    let _claim = CLAIM.lock().unwrap_or_else(|e| e.into_inner());

    // Never `Xvfb -displayfd`: it picks the first free number, and on a Wayland
    // desktop that can be :1. Xvfb then replaces the compositor's XWayland
    // socket, and every new X11 app fails to start until the next login.
    for number in PRIVATE_DISPLAYS.rev() {
        let socket = format!("/tmp/.X11-unix/X{number}");
        if Path::new(&format!("/tmp/.X{number}-lock")).exists() || Path::new(&socket).exists() {
            continue;
        }
        let server = Command::new("Xvfb")
            .args([
                &format!(":{number}")[..],
                "-nolisten",
                "tcp",
                // Keep the display alive between the readiness probe and the
                // first X client, and retain window atoms after that client exits.
                "-noreset",
                "-screen",
                "0",
                screen,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        if matches!(&server, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            eprintln!("Skipping the isolated X11 check because Xvfb is unavailable.");
            return None;
        }
        let mut display = Display {
            server: server.unwrap(),
            number,
        };
        for _ in 0..400 {
            if display.owns_number() && UnixStream::connect(&socket).is_ok() {
                return Some(display);
            }
            if let Some(status) = display.server.try_wait().unwrap() {
                let mut why = String::new();
                if let Some(mut stderr) = display.server.stderr.take() {
                    let _ = stderr.read_to_string(&mut why);
                }
                // Another process (or a brief child holding the abstract X11 socket)
                // claimed the number between our check and the spawn. Try the next one.
                if lock_owner(number).is_some_and(|pid| pid != display.server.id())
                    || why.contains("server already running")
                {
                    break;
                }
                panic!("Xvfb :{number} exited with {status} before it was ready: {why}");
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if display.server.try_wait().unwrap().is_none() {
            panic!("Xvfb :{number} did not accept connections within 10 seconds");
        }
    }
    panic!("no free private X display number in {PRIVATE_DISPLAYS:?}");
}
