//! Running external engines (LibreOffice, ffmpeg) safely: a timeout, output
//! captured, and every child tracked so quitting Spinvert kills them too.

use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

static CHILDREN: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

fn track(pid: u32) {
    CHILDREN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(pid);
}

fn untrack(pid: u32) {
    if let Some(set) = CHILDREN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        set.remove(&pid);
    }
}

/// Kill every engine still running. Called when the app exits.
pub fn kill_all() {
    let pids: Vec<u32> = CHILDREN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .map(|s| s.into_iter().collect())
        .unwrap_or_default();
    for pid in pids {
        kill_pid(pid);
    }
}

#[cfg(unix)]
fn kill_pid(pid: u32) {
    let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
}

#[cfg(windows)]
fn kill_pid(pid: u32) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

/// No console window flashing up on Windows.
pub fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

#[derive(Debug)]
#[allow(dead_code)] // read by the media module (Phase 4)
pub struct Finished {
    pub stdout: String,
    pub stderr: String,
}

/// Run to completion within `timeout`. Fails with the tail of stderr when the
/// command exits non-zero.
pub fn run(cmd: &mut Command, timeout: Duration, what: &str) -> Result<Finished> {
    run_streaming(cmd, timeout, what, |_| {})
}

/// Like `run`, calling `on_line` for each stdout line as it arrives (used for
/// ffmpeg's `-progress pipe:1`).
pub fn run_streaming(
    cmd: &mut Command,
    timeout: Duration,
    what: &str,
    mut on_line: impl FnMut(&str),
) -> Result<Finished> {
    let mut child: Child = quiet(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not start {what}"))?;
    let pid = child.id();
    track(pid);
    let guard = Untrack(pid);

    let stderr = child.stderr.take().expect("piped");
    let err_reader = thread::spawn(move || {
        let mut s = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut s);
        s
    });

    let stdout = child.stdout.take().expect("piped");
    let deadline = Instant::now() + timeout;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let out_reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut out = String::new();
    let status = loop {
        while let Ok(line) = rx.try_recv() {
            on_line(&line);
            out.push_str(&line);
            out.push('\n');
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{what} took too long and was stopped");
        }
        thread::sleep(Duration::from_millis(20));
    };
    let _ = out_reader.join();
    while let Ok(line) = rx.try_recv() {
        on_line(&line);
        out.push_str(&line);
        out.push('\n');
    }
    let err = err_reader.join().unwrap_or_default();
    drop(guard);

    if !status.success() {
        let tail: Vec<&str> = err
            .lines()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .take(2)
            .collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        bail!("{what} failed ({})", tail.join(" ").trim());
    }
    Ok(Finished {
        stdout: out,
        stderr: err,
    })
}

struct Untrack(u32);
impl Drop for Untrack {
    fn drop(&mut self) {
        untrack(self.0);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_reports_failure() {
        let ok = run(
            Command::new("sh").args(["-c", "echo one; echo two"]),
            Duration::from_secs(5),
            "sh",
        )
        .unwrap();
        assert_eq!(ok.stdout, "one\ntwo\n");
        let err = run(
            Command::new("sh").args(["-c", "echo bad >&2; exit 3"]),
            Duration::from_secs(5),
            "sh",
        )
        .unwrap_err();
        assert!(err.to_string().contains("bad"));
    }

    #[test]
    fn times_out() {
        let err = run(
            Command::new("sleep").arg("5"),
            Duration::from_millis(200),
            "sleep",
        )
        .unwrap_err();
        assert!(err.to_string().contains("took too long"));
    }
}
