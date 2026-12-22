//! The `kuri-dot` program, started and stopped by a test.

use std::net::{Ipv4Addr, SocketAddr};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub const MINUTE: Duration = Duration::from_secs(60);

pub fn loopback() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
}

/// Kills the program when the test ends, passed or not.
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn start(state: &std::path::Path) -> Running {
    Running(
        Command::new(env!("CARGO_BIN_EXE_kuri-dot"))
            .arg(state)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("kuri-dot starts"),
    )
}
