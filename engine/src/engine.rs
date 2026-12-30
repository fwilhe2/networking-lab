// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding a container engine and running it: every call logged, none waited for forever.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, RwLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::render::{Flavor, shell_line};

/// In the order they are tried.
pub const CANDIDATES: [&str; 3] = ["podman", "docker", "nerdctl"];

/// Searched after PATH. A graphical program on macOS gets a PATH without any of these.
const EXTRA_DIRS: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/podman/bin"];

pub const QUICK: Duration = Duration::from_secs(30);
/// For what may pull or build an image.
pub const SLOW: Duration = Duration::from_secs(1800);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct EngineError(pub String);

/// One engine call, as it is shown and stored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub time: jiff::Timestamp,
    /// Exactly what a person would type.
    pub command: String,
    /// Whether it was meant to change something.
    pub changes: bool,
    /// None if it was killed for taking too long.
    pub exit: Option<i32>,
    pub seconds: f64,
    pub stderr: String,
}

/// Watches engine calls as they happen, for a command log a person can look at.
pub trait CommandObserver: Send + Sync {
    fn starts(&self, command: &str, changes: bool);
    fn ended(&self, record: &Record);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub exit: i32,
    pub stdout: String,
    pub stderr: String,
}

pub struct Engine {
    program: PathBuf,
    flavor: Flavor,
    log: Option<PathBuf>,
    observers: RwLock<Vec<Arc<dyn CommandObserver>>>,
}

/// Where the command log is kept. The log is a convenience: nothing is ever read back from it to
/// decide anything.
pub fn log_path() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let state = state.or_else(|| std::env::home_dir().map(|h| h.join(".local/state")))?;
    Some(state.join("networking-lab/commands.jsonl"))
}

/// Oldest first. Lines that cannot be read are skipped.
pub fn read_log(path: &Path) -> Vec<Record> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

impl Engine {
    /// The engine a person asked for, or else the first that is installed and answers.
    pub fn find(preferred: Option<&str>) -> Result<Engine, EngineError> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<PathBuf> =
            std::env::split_paths(&path).chain(EXTRA_DIRS.iter().map(PathBuf::from)).collect();
        Engine::find_in(preferred, &dirs, log_path())
    }

    fn find_in(
        preferred: Option<&str>,
        dirs: &[PathBuf],
        log: Option<PathBuf>,
    ) -> Result<Engine, EngineError> {
        let candidates = preferred.map_or(CANDIDATES.to_vec(), |p| vec![p]);
        let mut problems = Vec::new();
        for name in candidates {
            // Joining an absolute path replaces the directory, so a full path works too.
            let Some(program) = dirs.iter().map(|d| d.join(name)).find(|p| p.is_file()) else {
                problems.push(format!("{name}: not installed"));
                continue;
            };
            match Engine::at(&program, log.clone()).and_then(|e| e.probe().map(|()| e)) {
                Ok(engine) => return Ok(engine),
                Err(e) => problems.push(format!("{name}: {e}")),
            }
        }
        Err(EngineError(format!("no usable container engine\n  {}", problems.join("\n  "))))
    }

    /// The engine at a path, without asking whether it works.
    pub fn at(program: &Path, log: Option<PathBuf>) -> Result<Engine, EngineError> {
        let name = program.file_name().unwrap_or_default().to_string_lossy();
        let flavor = match name.as_ref() {
            "podman" => Flavor::Podman,
            "docker" => Flavor::Docker,
            "nerdctl" => Flavor::Nerdctl,
            _ => return Err(EngineError(format!("{name} is not podman, docker or nerdctl"))),
        };
        Ok(Engine { program: program.to_path_buf(), flavor, log, observers: RwLock::default() })
    }

    fn probe(&self) -> Result<(), EngineError> {
        let info = self.read(&["info".into()])?;
        if info.exit != 0 {
            let hint = match self.flavor {
                Flavor::Podman if cfg!(target_os = "macos") => "try `podman machine start`",
                Flavor::Podman => "`podman info` says more",
                Flavor::Docker => "is the daemon running, and may you use it?",
                Flavor::Nerdctl => "`nerdctl info` says more",
            };
            let said = info.stderr.trim().lines().last().unwrap_or("it gave no reason").to_string();
            return Err(EngineError(format!("installed, but does not answer: {said} ({hint})")));
        }
        if self.flavor == Flavor::Docker {
            let args = ["version", "--format", "{{.Server.Version}}"].map(String::from);
            let version = self.read(&args)?.stdout.trim().to_string();
            let major = version.split('.').next().and_then(|m| m.parse::<u32>().ok());
            if major.is_some_and(|m| m < 28) {
                return Err(EngineError(format!(
                    "version {version} is too old: networks without a gateway need 28"
                )));
            }
        }
        Ok(())
    }

    pub fn name(&self) -> String {
        self.program.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn flavor(&self) -> Flavor {
        self.flavor
    }

    pub fn observe(&self, observer: Arc<dyn CommandObserver>) {
        self.observers.write().unwrap().push(observer);
    }

    /// The command as a person would type it.
    pub fn shown(&self, args: &[String]) -> String {
        shell_line(&[&[self.name()], args].concat())
    }

    /// Runs something that changes the engine's state. Anything but success is an error.
    pub fn run(&self, args: &[String], timeout: Duration) -> Result<Output, EngineError> {
        let out = self.call(args, timeout, true, false)?;
        self.check(args, out)
    }

    /// Like [`Engine::run`], for work long enough to be watched: output goes to our stderr.
    pub fn run_streaming(&self, args: &[String]) -> Result<(), EngineError> {
        let out = self.call(args, SLOW, true, true)?;
        self.check(args, out).map(|_| ())
    }

    /// Asks a question. A failing exit status is an answer, not an error.
    pub fn read(&self, args: &[String]) -> Result<Output, EngineError> {
        self.call(args, QUICK, false, false)
    }

    fn check(&self, args: &[String], out: Output) -> Result<Output, EngineError> {
        if out.exit == 0 {
            return Ok(out);
        }
        let said = out.stderr.trim();
        let said = if said.is_empty() { format!("exit status {}", out.exit) } else { said.to_string() };
        Err(EngineError(format!("`{}` failed: {said}", self.shown(args))))
    }

    fn call(
        &self,
        args: &[String],
        timeout: Duration,
        changes: bool,
        streaming: bool,
    ) -> Result<Output, EngineError> {
        let shown = self.shown(args);
        let observers = self.observers.read().unwrap().clone();
        observers.iter().for_each(|o| o.starts(&shown, changes));

        let time = jiff::Timestamp::now();
        let start = Instant::now();
        let pipe = || if streaming { Stdio::from(std::io::stderr()) } else { Stdio::piped() };
        let mut child = Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(pipe())
            .stderr(pipe())
            .spawn()
            .map_err(|e| EngineError(format!("cannot run {}: {e}", self.program.display())))?;
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let exit = wait(&mut child, timeout);
        let exit = exit.map_err(|e| EngineError(format!("lost track of `{shown}`: {e}")))?;
        // A process the engine left behind may hold the pipes open, so the end of the output is
        // waited for only briefly.
        let (stdout, stderr) = (collect(&stdout), collect(&stderr));

        let mut tail = stderr.len().saturating_sub(2000);
        while !stderr.is_char_boundary(tail) {
            tail += 1;
        }
        let record = Record {
            time,
            command: shown.clone(),
            changes,
            exit,
            seconds: (start.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
            stderr: stderr[tail..].to_string(),
        };
        self.append(&record);
        observers.iter().for_each(|o| o.ended(&record));

        match exit {
            Some(exit) => Ok(Output { exit, stdout, stderr }),
            None => {
                Err(EngineError(format!("`{shown}` did not finish within {} seconds", timeout.as_secs_f32())))
            }
        }
    }

    /// A log that cannot be written must not stop the lab.
    fn append(&self, record: &Record) {
        let Some(path) = &self.log else { return };
        let _ = path.parent().map(std::fs::create_dir_all);
        if let (Ok(mut file), Ok(mut line)) =
            (OpenOptions::new().create(true).append(true).open(path), serde_json::to_string(record))
        {
            line.push('\n');
            let _ = file.write_all(line.as_bytes());
        }
    }
}

/// Reads a pipe to its end on a thread of its own, handing over each piece as it arrives.
fn drain(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    if let Some(mut pipe) = pipe {
        thread::spawn(move || {
            let mut buffer = [0; 16 * 1024];
            while let Ok(n @ 1..) = pipe.read(&mut buffer) {
                if send.send(buffer[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    receive
}

fn collect(pieces: &mpsc::Receiver<Vec<u8>>) -> String {
    let mut all = Vec::new();
    while let Ok(piece) = pieces.recv_timeout(Duration::from_millis(500)) {
        all.extend(piece);
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// The exit status, or None if it had to be killed.
fn wait(child: &mut Child, timeout: Duration) -> std::io::Result<Option<i32>> {
    let start = Instant::now();
    let mut pause = Duration::from_millis(1);
    loop {
        if let Some(status) = child.try_wait()? {
            // No code means a signal ended it.
            return Ok(Some(status.code().unwrap_or(-1)));
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            child.wait()?;
            return Ok(None);
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A stand-in engine that runs `body` as a shell script. See `tests/stub-engine`.
    pub(crate) fn stub(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(dir.join(format!("{name}.body")), body).unwrap();
        std::os::unix::fs::symlink(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stub-engine"), &path).unwrap();
        path
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn a_call_returns_its_output_and_is_logged() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("state/commands.jsonl");
        let e =
            Engine::at(&stub(dir.path(), "podman", "echo out $1; echo err >&2"), Some(log.clone())).unwrap();
        let out = e.run(&args(&["start", "two words"]), QUICK).unwrap();
        assert_eq!((out.stdout.as_str(), out.stderr.as_str()), ("out start\n", "err\n"));
        let records = read_log(&log);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].command, "podman start 'two words'");
        assert!(records[0].changes && records[0].exit == Some(0));
    }

    #[test]
    fn a_failure_names_the_command_and_repeats_the_engine() {
        let dir = tempfile::tempdir().unwrap();
        let e = Engine::at(&stub(dir.path(), "docker", "echo no such thing >&2; exit 3"), None).unwrap();
        let err = e.run(&args(&["start", "x"]), QUICK).unwrap_err().to_string();
        assert!(err.contains("docker start x") && err.contains("no such thing"), "{err}");
        assert_eq!(e.read(&args(&["inspect", "x"])).unwrap().exit, 3, "asking may be answered with no");
    }

    #[test]
    fn a_hanging_engine_is_given_up_on() {
        let dir = tempfile::tempdir().unwrap();
        // The child outlives its parent and keeps the pipes open, so killing alone is not enough.
        let e = Engine::at(&stub(dir.path(), "podman", "sleep 20 & sleep 20"), None).unwrap();
        let start = Instant::now();
        let err = e.run(&args(&["ps"]), Duration::from_millis(200)).unwrap_err().to_string();
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
        assert!(err.contains("podman ps") && err.contains("did not finish"), "{err}");
    }

    #[test]
    fn an_exit_with_the_pipes_still_held_is_an_exit() {
        let dir = tempfile::tempdir().unwrap();
        let e = Engine::at(&stub(dir.path(), "podman", "echo done; sleep 20 &"), None).unwrap();
        let start = Instant::now();
        assert_eq!(e.run(&args(&["ps"]), QUICK).unwrap().stdout, "done\n");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_large_output_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        let e =
            Engine::at(&stub(dir.path(), "podman", "head -c 300000 /dev/zero | tr '\\0' x"), None).unwrap();
        assert_eq!(e.read(&args(&["ps"])).unwrap().stdout.len(), 300_000);
    }

    #[test]
    fn the_first_engine_that_answers_is_used() {
        let dir = tempfile::tempdir().unwrap();
        stub(dir.path(), "podman", "echo connection refused >&2; exit 125");
        stub(dir.path(), "docker", "[ $1 = version ] && echo 29.1.0; exit 0");
        let e = Engine::find_in(None, &[dir.path().into()], None).unwrap();
        assert_eq!((e.name(), e.flavor()), ("docker".to_string(), Flavor::Docker));
        let err = Engine::find_in(Some("podman"), &[dir.path().into()], None).err().unwrap().to_string();
        assert!(err.contains("connection refused"), "{err}");
        let err = Engine::find_in(Some("nerdctl"), &[dir.path().into()], None).err().unwrap().to_string();
        assert!(err.contains("not installed"), "{err}");
    }

    #[test]
    fn an_old_docker_is_refused_with_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        stub(dir.path(), "docker", "[ $1 = version ] && echo 27.5.1; exit 0");
        let err = Engine::find_in(None, &[dir.path().into()], None).err().unwrap().to_string();
        assert!(err.contains("27.5.1") && err.contains("28"), "{err}");
    }

    #[test]
    fn observers_hear_about_every_call() {
        #[derive(Default)]
        struct Seen(Mutex<Vec<String>>);
        impl CommandObserver for Seen {
            fn starts(&self, command: &str, changes: bool) {
                self.0.lock().unwrap().push(format!("{command} {changes}"));
            }
            fn ended(&self, record: &Record) {
                self.0.lock().unwrap().push(format!("{:?}", record.exit));
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let e = Engine::at(&stub(dir.path(), "podman", ""), None).unwrap();
        let seen = Arc::new(Seen::default());
        e.observe(seen.clone());
        e.read(&args(&["ps"])).unwrap();
        assert_eq!(*seen.0.lock().unwrap(), ["podman ps false", "Some(0)"]);
    }
}
