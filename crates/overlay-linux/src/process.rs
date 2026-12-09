//! Running other programs: playerctl, parec, pw-record, curl. Plain std; callbacks run on background
//! threads, so callers hand their results to the UI thread themselves.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};

/// Finds `name` on PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    which_in(name, std::env::var("PATH").ok().as_deref())
}

pub fn which_in(name: &str, path: Option<&str>) -> Option<PathBuf> {
    path.unwrap_or("/usr/local/bin:/usr/bin:/bin").split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|c| is_executable(c))
}

fn is_executable(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// Children still running, so quitting leaves no `playerctl --follow` behind. Each leads a process group of
/// its own, and the whole group is killed: a child's own children would otherwise keep its output open.
static RUNNING: Mutex<Option<HashSet<i32>>> = Mutex::new(None);
static HOOK: Once = Once::new();

extern "C" fn kill_all() {
    if let Ok(mut g) = RUNNING.lock() {
        for pid in g.take().unwrap_or_default() {
            // SIGKILL: readers like `playerctl --follow` have nothing to clean up.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

fn track(pid: i32) {
    HOOK.call_once(|| unsafe {
        libc::atexit(kill_all);
    });
    if let Ok(mut g) = RUNNING.lock() {
        g.get_or_insert_with(HashSet::new).insert(pid);
    }
}

fn untrack(pid: i32) {
    if let Ok(mut g) = RUNNING.lock() {
        if let Some(s) = g.as_mut() {
            s.remove(&pid);
        }
    }
}

fn command<S: AsRef<OsStr>>(exe: &Path, args: &[S]) -> Command {
    let mut c = Command::new(exe);
    c.args(args);
    #[cfg(target_os = "linux")]
    unsafe {
        // If we crash, the kernel takes the children with us. (Tied to the spawning thread: spawn from the main one.)
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    c
}

/// A long-running child process whose stdout is read on a background thread.
pub struct StreamingProcess {
    pid: i32,
    alive: Arc<AtomicBool>,
}

impl StreamingProcess {
    /// `on_data` and `on_exit` run on a background thread. None when the program can't start.
    pub fn spawn<S: AsRef<OsStr>>(
        exe: &Path,
        args: &[S],
        mut on_data: impl FnMut(&[u8]) + Send + 'static,
        on_exit: impl FnOnce() + Send + 'static,
    ) -> Option<StreamingProcess> {
        let mut child = command(exe, args)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let pid = child.id() as i32;
        track(pid);
        let alive = Arc::new(AtomicBool::new(true));
        let flag = alive.clone();
        let mut out = child.stdout.take()?;
        // Held so the child never sees its stdin close.
        let stdin = child.stdin.take();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match out.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => on_data(&buf[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = child.wait();
            flag.store(false, Ordering::SeqCst);
            untrack(pid);
            drop(stdin);
            on_exit();
        });
        Some(StreamingProcess { pid, alive })
    }

    pub fn terminate(&self) {
        if self.alive.load(Ordering::SeqCst) {
            // The whole group: the child and anything it started, which may hold its output open too.
            unsafe { libc::kill(-self.pid, libc::SIGKILL) };
        }
    }
}

impl Drop for StreamingProcess {
    fn drop(&mut self) {
        self.terminate();
    }
}

/// Runs a short command and ignores its output.
pub fn run_detached<S: AsRef<OsStr>>(exe: &Path, args: &[S]) {
    let spawned = command(exe, args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Ok(mut child) = spawned {
        // Reap it, so it doesn't linger as a zombie.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Runs a short command on a background thread and hands its whole stdout to `done` there.
pub fn run_capturing<S: AsRef<OsStr> + Send + 'static>(exe: PathBuf, args: Vec<S>, done: impl FnOnce(Vec<u8>) + Send + 'static) {
    std::thread::spawn(move || {
        let data = command(&exe, &args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .map(|o| o.stdout)
            .unwrap_or_default();
        done(data);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn finds_programs_on_the_path() {
        assert!(which("sh").is_some());
        assert!(which("definitely-not-a-program").is_none());
        assert_eq!(which_in("sh", Some("/nonexistent:/bin")), Some(PathBuf::from("/bin/sh")));
    }

    #[test]
    fn streams_output_and_reports_exit() {
        let (tx, rx) = mpsc::channel();
        let tx2 = tx.clone();
        let p = StreamingProcess::spawn(
            Path::new("/bin/sh"),
            &["-c", "printf hello; printf ' world'"],
            move |d| tx.send(Some(d.to_vec())).unwrap(),
            move || tx2.send(None).unwrap(),
        );
        assert!(p.is_some());
        let mut got = Vec::new();
        while let Some(chunk) = rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            got.extend(chunk);
        }
        assert_eq!(String::from_utf8(got).unwrap(), "hello world");
    }

    #[test]
    fn dropping_kills_the_child() {
        let (tx, rx) = mpsc::channel();
        let p = StreamingProcess::spawn(Path::new("/bin/sh"), &["-c", "sleep 30"], |_| {}, move || tx.send(()).unwrap()).unwrap();
        drop(p);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn dropping_kills_the_childs_own_children_too() {
        // `; :` keeps the shell from replacing itself with sleep, so sleep is a grandchild holding stdout open.
        let (tx, rx) = mpsc::channel();
        let p = StreamingProcess::spawn(Path::new("/bin/sh"), &["-c", "sleep 30; :"], |_| {}, move || tx.send(()).unwrap()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        drop(p);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "a grandchild kept the output open");
    }

    #[test]
    fn a_missing_program_is_none() {
        assert!(StreamingProcess::spawn(Path::new("/nonexistent/prog"), &[] as &[&str], |_| {}, || {}).is_none());
    }

    #[test]
    fn captures_output() {
        let (tx, rx) = mpsc::channel();
        run_capturing(PathBuf::from("/bin/echo"), vec!["hi"], move |d| tx.send(d).unwrap());
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), b"hi\n");
    }
}
