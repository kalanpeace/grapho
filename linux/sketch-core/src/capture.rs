//! Supervise only the per-display recorder and deliberate still captures.
//! Keep the compositor and codec work in the existing command-line tools.
#[cfg(feature = "python")]
use pyo3::prelude::*;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
#[cfg(feature = "python")]
use std::thread;
use std::time::{Duration, Instant};

fn code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| -status.signal().unwrap_or(1))
}

#[cfg_attr(feature = "python", pyclass)]
pub struct Capture {
    child: Child,
    stop_signal: i32,
    stopping: Option<Instant>,
}

impl Capture {
    pub fn interrupt(&mut self) -> io::Result<()> {
        if self.stopping.is_none() && self.child.try_wait()?.is_none() {
            // SAFETY: this is our unreaped child with exclusive ownership, never
            // a PID from a caller, a file or a process-group identifier.
            let err = unsafe { libc::kill(self.child.id() as libc::pid_t, self.stop_signal) };
            if err != 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(libc::ESRCH) {
                    return Err(e);
                }
            }
            self.stopping = Some(Instant::now());
        }
        Ok(())
    }

    pub fn reap(&mut self, deadline: Duration) -> io::Result<Option<i32>> {
        if let Some(exit) = self.child.try_wait()? {
            return Ok(Some(code(exit)));
        }
        if self
            .stopping
            .is_some_and(|start| start.elapsed() >= deadline)
        {
            self.child.kill()?;
            return self.child.wait().map(|status| Some(code(status)));
        }
        Ok(None)
    }
}

impl Capture {
    pub fn start(argv: Vec<String>) -> io::Result<Self> {
        let names: Vec<&str> = argv.iter().map(String::as_str).collect();
        let (cmd, signal) = match names.as_slice() {
            ["setpriv", "--pdeathsig", "SIGINT", "wf-recorder", "-o", output, ..]
                if !output.is_empty() =>
            {
                (spawn(&[], &argv[1..])?, libc::SIGINT)
            }
            ["grim", "-o", output, ..] if !output.is_empty() => {
                (spawn(&["--pdeathsig", "SIGTERM"], &argv)?, libc::SIGTERM)
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Expected a scoped capture command",
                ))
            }
        };
        Ok(Self {
            child: cmd,
            stop_signal: signal,
            stopping: None,
        })
    }
}
#[cfg(feature = "python")]
#[pymethods]
impl Capture {
    #[new]
    fn new(argv: Vec<String>) -> PyResult<Self> {
        Self::start(argv).map_err(|err| match err.kind() {
            io::ErrorKind::InvalidInput => pyo3::exceptions::PyValueError::new_err(err.to_string()),
            _ => err.into(),
        })
    }
    fn stop(&mut self) -> io::Result<()> {
        self.interrupt()
    }

    fn poll(&mut self) -> io::Result<Option<i32>> {
        self.reap(Duration::from_secs(2))
    }

    fn finish(&mut self, py: Python<'_>) -> io::Result<i32> {
        py.detach(|| {
            self.interrupt()?;
            loop {
                if let Some(code) = self.reap(Duration::from_secs(4))? {
                    return Ok(code);
                }
                thread::sleep(Duration::from_millis(3));
            }
        })
    }
}

// Unwinding a failed session must not leave a recorder running.
impl Drop for Capture {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn spawn(prefix: &[&str], args: &[String]) -> io::Result<Child> {
    Command::new("setpriv")
        .args(prefix)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}
