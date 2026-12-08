//! Keep the private session leader waitable until the last group signal and witness EOF.
use crate::{Result, check_cancel};
use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
const TICK: Duration = Duration::from_millis(3);
const GRACE: Duration = Duration::from_millis(750);
const JOIN: Duration = Duration::from_secs(3);
fn observed(pid: i32) -> io::Result<bool> {
    // Darwin may leave siginfo untouched for WNOHANG. WNOWAIT reserves PID/PGID.
    loop {
        let mut info = unsafe { std::mem::zeroed::<libc::siginfo_t>() };
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as _,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if rc == 0 {
            return Ok(unsafe { info.si_pid() } == pid);
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}
fn signal(pid: i32, group: bool, sig: i32) -> io::Result<()> {
    if pid <= 1 {
        return Err(io::Error::other("Invalid owned group"));
    }
    if unsafe { libc::kill(if group { -pid } else { pid }, sig) } == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(io::Error::new(
            e.kind(),
            format!(
                "signal {sig} to owned {} {pid}: {e}",
                if group { "group" } else { "helper" }
            ),
        ))
    }
}
fn channel() -> io::Result<(UnixStream, Stdio)> {
    let (parent, child) = UnixStream::pair()?;
    parent.set_nonblocking(true)?;
    Ok((parent, Stdio::from(OwnedFd::from(child))))
}
fn ready<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
fn receive(s: &mut UnixStream, buf: &mut Vec<u8>, max: usize) -> Result<bool> {
    let mut part = [0u8; 32768];
    // Bounded per iteration so a noisy peer cannot starve cancellation or timeout.
    for _ in 0..16 {
        match ready(s.read(&mut part))? {
            Some(0) => return Ok(true),
            Some(n) => {
                if n > max - buf.len() {
                    return Err("Helper transport output byte limit".into());
                }
                buf.extend_from_slice(&part[..n]);
            }
            None => break,
        }
    }
    Ok(false)
}
#[derive(Debug)]
struct Owned {
    child: Child,
    witness: UnixStream,
}
// This error stops the collection. Retain the direct child/witness handles if
// the OS did not grant a join. No later code sends a signal to that PID/PGID.
#[derive(Debug)]
pub struct UnresolvedOwnership {
    reason: String,
    _owned: Owned,
}
impl std::fmt::Display for UnresolvedOwnership {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Helper ownership unresolved: {}", self.reason)
    }
}
impl std::error::Error for UnresolvedOwnership {}
impl Owned {
    fn join_with(
        mut self,
        wait: Duration,
        mut sweep: impl FnMut(i32) -> io::Result<()>,
    ) -> Result<std::process::ExitStatus> {
        let pid = self.child.id() as i32;
        // This process is the sole waiter. WNOWAIT reserves the numeric identity
        // throughout both sweeps. Fall back to a direct kill if the first sweep
        // fails or if the group has not stopped the leader by the first deadline.
        let exited = match observed(pid) {
            Ok(v) => v,
            Err(error) => return self.recover_wait_error(error, wait),
        };
        if !exited {
            let group = sweep(pid);
            let observe = if group.is_ok() {
                wait_leader(pid, wait)
            } else {
                observed(pid)
            };
            match observe {
                Ok(true) => (),
                Err(error) => return self.recover_wait_error(error, wait),
                Ok(false) => {
                    let direct = self.child.kill();
                    match wait_leader(pid, wait) {
                        Ok(true) => (),
                        Err(error) => return self.recover_wait_error(error, wait),
                        Ok(false) => {
                            return Err(self.unresolved(format!(
                                "leader exit deadline, group {group:?}, direct {direct:?}"
                            )));
                        }
                    }
                }
            }
        }
        // The observed leader can no longer spawn. A failed final signal may
        // race the last witness close. Only actual EOF resolves that case.
        let lifetime = (|| -> Result<()> {
            let mut b = [0; 1];
            if ready(self.witness.read(&mut b))? == Some(0) {
                return Ok(());
            }
            let group = sweep(pid);
            let until = Instant::now() + wait;
            loop {
                if ready(self.witness.read(&mut b))? == Some(0) {
                    return Ok(());
                }
                if Instant::now() >= until {
                    return Err(
                        format!("descendant witness deadline, group signal {group:?}").into(),
                    );
                }
                std::thread::sleep(TICK)
            }
        })();
        // Always reap an observed direct child, including witness/signal errors.
        let status = self.child.wait();
        match (lifetime, status) {
            (Ok(()), Ok(status)) => Ok(status),
            (lifetime, status) => Err(Box::new(UnresolvedOwnership {
                reason: format!("lifetime {lifetime:?}, direct wait {status:?}"),
                _owned: self,
            })),
        }
    }
    fn unresolved(self, reason: String) -> Box<dyn std::error::Error> {
        Box::new(UnresolvedOwnership {
            reason,
            _owned: self,
        })
    }
    // If the OS cannot confirm the WNOWAIT reservation, use only the direct
    // Child handle after try_wait confirms a running child. No group signal
    // is safe after try_wait has reaped it.
    fn recover_wait_error(
        mut self,
        error: io::Error,
        wait: Duration,
    ) -> Result<std::process::ExitStatus> {
        let deadline = Instant::now() + wait;
        let mut direct = None;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    let mut b = [0; 1];
                    if matches!(ready(self.witness.read(&mut b)), Ok(Some(0))) {
                        return Ok(status);
                    }
                    return Err(self.unresolved(format!(
                        "waitid {error}; reaped direct helper with unresolved descendant lifetime"
                    )));
                }
                Ok(None) if Instant::now() < deadline => {
                    if direct.is_none() {
                        direct = Some(self.child.kill())
                    }
                    std::thread::sleep(TICK)
                }
                result => {
                    return Err(self.unresolved(format!(
                        "waitid {error}; direct wait {result:?}, kill {direct:?}"
                    )));
                }
            }
        }
    }
}
fn wait_leader(pid: i32, wait: Duration) -> io::Result<bool> {
    let until = Instant::now() + wait;
    loop {
        if observed(pid)? {
            return Ok(true);
        }
        if Instant::now() >= until {
            return Ok(false);
        }
        std::thread::sleep(TICK)
    }
}
pub fn exchange(
    node: &OsStr,
    helper: &Path,
    input: &[u8],
    max_in: usize,
    max_out: usize,
    timeout: Duration,
) -> Result<(Vec<u8>, bool)> {
    check_cancel()?;
    if input.len() > max_in {
        return Err("Helper request byte limit".into());
    }
    let (mut tx, stdin) = channel()?;
    let (mut rx, stdout) = channel()?;
    let (mut err, stderr) = channel()?;
    let (witness, writer) = UnixStream::pair()?;
    witness.set_nonblocking(true)?;
    let fd = writer.as_raw_fd();
    let mut command = Command::new(node);
    command
        .arg(helper)
        .args([max_in.to_string(), max_out.to_string(), fd.to_string()])
        .env_clear()
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr);
    // Only async-signal-safe syscalls between fork and exec. Inherit exactly
    // this witness; the Node port passes it to its owned Pandoc child on fd4.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 || libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command
        .spawn()
        .map_err(|e| format!("Cannot start packaged helper with Node >=22: {e}"))?;
    drop(command);
    drop(writer);
    let owned = Owned { child, witness };
    let pid = owned.child.id() as i32;
    let mut out = vec![];
    let mut errors = vec![];
    let io = (|| -> Result<()> {
        let start = Instant::now();
        let mut offset = 0;
        let mut sent = false;
        let mut cancel_since = None;
        let mut terminal = None;
        loop {
            if cancel_since.is_none() {
                terminal = check_cancel().err();
                if terminal.is_none() && start.elapsed() >= timeout {
                    terminal = Some("Native helper deadline exceeded".into())
                }
                if terminal.is_some() {
                    cancel_since = Some(Instant::now());
                    signal(pid, false, libc::SIGTERM)?;
                }
            }
            if let Some(time) = cancel_since
                && time.elapsed() >= GRACE
            {
                return Err(terminal.unwrap());
            }
            if !sent && cancel_since.is_none() {
                match ready(tx.write(&input[offset..(offset + 65536).min(input.len())])) {
                    Ok(Some(n)) => offset += n,
                    Ok(None) => (),
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => sent = true,
                    Err(e) => return Err(e.into()),
                }
                if offset == input.len() {
                    tx.shutdown(Shutdown::Write)?;
                    sent = true;
                }
            }
            receive(&mut rx, &mut out, max_out)?;
            receive(&mut err, &mut errors, 65536)?;
            if observed(pid)? {
                return terminal.map_or(Ok(()), Err);
            }
            std::thread::sleep(TICK)
        }
    })();
    let status = owned.join_with(JOIN, |pid| signal(pid, true, libc::SIGKILL))?;
    io?;
    check_cancel()?;
    let drain = Instant::now() + JOIN;
    loop {
        let eof = receive(&mut rx, &mut out, max_out)?;
        let err_eof = receive(&mut err, &mut errors, 65536)?;
        if eof && err_eof {
            break;
        }
        if Instant::now() >= drain {
            return Err("Helper protocol drain deadline".into());
        }
        std::thread::sleep(TICK)
    }
    if out.is_empty() {
        return Err(format!(
            "Empty helper reply ({status}): {}",
            String::from_utf8_lossy(&errors)
        )
        .into());
    }
    Ok((out, status.success()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(exits: bool) -> (Owned, UnixStream) {
        let (witness, writer) = UnixStream::pair().unwrap();
        witness.set_nonblocking(true).unwrap();
        let mut command = if exits {
            Command::new("/usr/bin/true")
        } else {
            let mut c = Command::new("/bin/sleep");
            c.arg("10");
            c
        };
        command.process_group(0);
        let child = command.spawn().unwrap();
        if exits {
            while !observed(child.id() as i32).unwrap() {
                std::thread::sleep(TICK)
            }
        }
        (Owned { child, witness }, writer)
    }
    #[test]
    fn last_witness_close_during_failed_signal_still_reaps() {
        let (owned, writer) = fixture(true);
        let pid = owned.child.id() as i32;
        let mut writer = Some(writer);
        let status = owned
            .join_with(JOIN, |_| {
                drop(writer.take());
                Err(io::Error::from_raw_os_error(libc::EPERM))
            })
            .unwrap();
        assert!(status.success());
        assert_eq!(
            observed(pid).unwrap_err().raw_os_error(),
            Some(libc::ECHILD)
        );
    }
    #[test]
    fn signal_failure_recovers_direct_child_and_unresolved_lifetime_stops_collection() {
        let _guard = crate::SIGNAL_TEST.lock().unwrap();
        let (owned, writer) = fixture(false);
        let pid = owned.child.id() as i32;
        let mut attempts = 0;
        let mut owned = Some(owned);
        let books = [String::from("first"), String::from("second")];
        let err = crate::run_collection(books.iter().zip(&books), |_, _| {
            attempts += 1;
            owned
                .take()
                .unwrap()
                .join_with(Duration::from_millis(150), |_| {
                    Err(io::Error::from_raw_os_error(libc::EPERM))
                })?;
            Ok(())
        })
        .unwrap_err();
        assert!(err.is::<UnresolvedOwnership>());
        assert_eq!(attempts, 1);
        assert_eq!(
            observed(pid).unwrap_err().raw_os_error(),
            Some(libc::ECHILD)
        );
        drop(writer);
    }
}
