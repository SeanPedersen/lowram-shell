//! Single-instance control: a Unix socket in the runtime dir. Each connection carries one
//! command line (see `Command`); an empty connection is a liveness probe and does nothing.

use crate::backends::VolumeStep;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

const SOCKET_NAME: &str = "system-menu.sock";
const RECEIVE_TIMEOUT: Duration = Duration::from_millis(50);
const TOGGLE_WORD: &str = "toggle";
const VOLUME_PREFIX: &str = "volume ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Volume(VolumeStep),
}

impl Command {
    fn encode(self) -> String {
        match self {
            Self::Toggle => TOGGLE_WORD.to_owned(),
            Self::Volume(step) => format!("{VOLUME_PREFIX}{}", step.word()),
        }
    }

    fn decode(line: &str) -> Option<Self> {
        let line = line.trim();
        if line == TOGGLE_WORD {
            return Some(Self::Toggle);
        }
        line.strip_prefix(VOLUME_PREFIX).and_then(VolumeStep::parse).map(Self::Volume)
    }
}

fn socket_path() -> PathBuf {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    runtime_dir.join(SOCKET_NAME)
}

pub fn is_running() -> bool {
    UnixStream::connect(socket_path()).is_ok()
}

/// Sends a command to the resident instance; fails when none is running.
pub fn send(command: Command) -> io::Result<()> {
    UnixStream::connect(socket_path())?.write_all(command.encode().as_bytes())
}

/// Reads the command of one accepted connection; `None` for probes and garbage.
pub fn receive(mut stream: UnixStream) -> Option<Command> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(RECEIVE_TIMEOUT)).ok()?;
    let mut line = String::new();
    stream.read_to_string(&mut line).ok()?;
    Command::decode(&line)
}

pub fn bind() -> io::Result<UnixListener> {
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(path)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}
