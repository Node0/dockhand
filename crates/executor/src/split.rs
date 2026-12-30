//! Starting as root: DH-16. Before anything parses input, draws a screen, or
//! speaks MCP, the process splits. The front half gives up root permanently
//! and proves it. The root half keeps root, has no user interface, and
//! answers the closed request list over an inherited socket pair.
//!
//! NOT RUN AS ROOT YET: the development host has no root. The terminal filter
//! was proven as an ordinary user in Phase 0; the rest waits for a disposable VM.
use crate::reader::{RootHost, RootReader};
use dockhand_core::rootreq::{RootAnswer, RootRequest};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;
const AUDIT_ARCH_AARCH64: u32 = 0xC000_00B7;
const TIOCLINUX: u32 = 0x541C;
const NOBODY: u32 = 65534;

#[derive(Debug)]
pub struct SplitError(pub String);

impl std::fmt::Display for SplitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PRIVILEGE_SPLIT_FAILED: {}", self.0)
    }
}

fn check(ret: libc::c_int, what: &str) -> Result<(), SplitError> {
    if ret == 0 { Ok(()) } else { Err(SplitError(format!("{what}: {}", io::Error::last_os_error()))) }
}

/// The front half's end of the socket pair.
pub struct ReaderClient {
    stream: BufReader<UnixStream>,
}

impl ReaderClient {
    pub fn over(stream: UnixStream) -> Self {
        Self { stream: BufReader::new(stream) }
    }

    /// Asks one question. If the root half is gone, the answer is a refusal:
    /// the front half then stops offering live data that needs root.
    pub fn ask(&mut self, request: &RootRequest) -> RootAnswer {
        let gone = || RootAnswer::Refused { reason: "the root reader is not available".to_owned() };
        let Ok(line) = serde_json::to_string(request) else { return gone() };
        if writeln!(self.stream.get_mut(), "{line}").is_err() {
            return gone();
        }
        let mut reply = String::new();
        match self.stream.read_line(&mut reply) {
            Ok(n) if n > 0 => serde_json::from_str(&reply).unwrap_or_else(|_| gone()),
            _ => gone(),
        }
    }
}

pub enum Split {
    /// Started as an ordinary user: the same program without the root half.
    /// Whatever needs root is reported as "needs root", not as missing.
    Unprivileged,
    /// The front half, now unprivileged, with a line to the root reader.
    Front(ReaderClient),
}

pub struct PrivilegeSplit;

impl PrivilegeSplit {
    /// The account the front half becomes: `dockhand` if the administrator
    /// created one, otherwise `nobody`. Read from the passwd text directly.
    pub fn front_account(passwd: &str) -> (u32, u32) {
        passwd
            .lines()
            .filter_map(|line| {
                let mut fields = line.split(':');
                let (name, _, uid, gid) = (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
                (name == "dockhand").then_some((uid.parse().ok()?, gid.parse().ok()?))
            })
            // An account with user ID 0 would not be a drop at all.
            .find(|(uid, _)| *uid != 0)
            .unwrap_or((NOBODY, NOBODY))
    }

    /// Denies ioctl(TIOCSTI) and ioctl(TIOCLINUX), so the front half cannot
    /// push keystrokes back to the root shell that launched it. The kernel
    /// truncates the ioctl command to 32 bits, so only the low word is
    /// compared. Any other ABI is refused outright. T-72.
    pub fn install_tty_filter() -> Result<(), SplitError> {
        use libc::{BPF_ABS, BPF_JEQ, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W, sock_filter as F};
        let native = if cfg!(target_arch = "x86_64") {
            AUDIT_ARCH_X86_64
        } else if cfg!(target_arch = "aarch64") {
            AUDIT_ARCH_AARCH64
        } else {
            return Err(SplitError("no terminal filter exists for this architecture".to_owned()));
        };
        let stmt = |code: u32, k: u32| F { code: code as u16, jt: 0, jf: 0, k };
        let jeq = |k: u32, jt: u8, jf: u8| F { code: (BPF_JMP | BPF_JEQ | BPF_K) as u16, jt, jf, k };
        let deny = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
        let filter = [
            stmt(BPF_LD | BPF_W | BPF_ABS, 4),
            jeq(native, 1, 0),
            stmt(BPF_RET | BPF_K, deny),
            stmt(BPF_LD | BPF_W | BPF_ABS, 0),
            jeq(libc::SYS_ioctl as u32, 0, 4),
            stmt(BPF_LD | BPF_W | BPF_ABS, 24),
            jeq(libc::TIOCSTI as u32, 1, 0),
            jeq(TIOCLINUX, 0, 1),
            stmt(BPF_RET | BPF_K, deny),
            stmt(BPF_RET | BPF_K, libc::SECCOMP_RET_ALLOW),
        ];
        let program = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_ptr() as *mut F };
        // SAFETY: prctl with valid constant arguments and a pointer to a
        // program that outlives the call.
        unsafe {
            check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), "no-new-privileges")?;
            check(libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program), "terminal filter")?;
        }
        // Prove it. The filter answers EPERM before the kernel looks at the descriptor.
        let byte = b'x';
        // SAFETY: ioctl with a pointer to one valid byte; the filter refuses it.
        let ret = unsafe { libc::ioctl(0, libc::TIOCSTI, &byte) };
        if ret != -1 || io::Error::last_os_error().raw_os_error() != Some(libc::EPERM) {
            return Err(SplitError("the terminal filter did not block TIOCSTI".to_owned()));
        }
        Ok(())
    }

    /// Permanently becomes an unprivileged account with no groups and no
    /// capabilities, then proves it by trying to regain user ID 0. T-70.
    fn drop_root(uid: u32, gid: u32) -> Result<(), SplitError> {
        // SAFETY: plain system calls with valid arguments; each result is checked.
        unsafe {
            check(libc::setgroups(0, std::ptr::null()), "clearing supplementary groups")?;
            check(libc::setresgid(gid, gid, gid), "setresgid")?;
            check(libc::setresuid(uid, uid, uid), "setresuid")?;
            // Changing every user ID away from 0 clears the permitted and
            // effective capability sets. Clear the bounding set's effect too.
            check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), "no-new-privileges")?;
            check(libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0), "non-dumpable")?;
            if libc::setresuid(0, 0, 0) == 0 || libc::getuid() == 0 || libc::geteuid() == 0 {
                return Err(SplitError("user ID 0 could be regained".to_owned()));
            }
            if libc::getgroups(0, std::ptr::null_mut()) != 0 {
                return Err(SplitError("supplementary groups remain".to_owned()));
            }
        }
        Ok(())
    }

    /// Whether write mode may run from this executable: owned by root and
    /// writable by nobody else. T-74.
    pub fn executable_is_trustworthy(owner_uid: u32, mode: u32) -> Result<(), SplitError> {
        if owner_uid != 0 {
            return Err(SplitError("the executable is not owned by root".to_owned()));
        }
        if mode & 0o022 != 0 {
            return Err(SplitError("the executable is writable by users other than root".to_owned()));
        }
        Ok(())
    }

    /// Splits if started as root. Call this first, before parsing input.
    /// In the root half this never returns: it serves the reader until the
    /// front half goes away, then exits with the front half's status.
    pub fn enter(make_host: impl FnOnce() -> Box<dyn RootHost>) -> Result<Split, SplitError> {
        // SAFETY: getuid has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            return Ok(Split::Unprivileged);
        }
        let (front, root) = UnixStream::pair().map_err(|e| SplitError(format!("socket pair: {e}")))?;
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let (uid, gid) = Self::front_account(&passwd);
        // SAFETY: fork in a single-threaded process, before any runtime starts.
        match unsafe { libc::fork() } {
            -1 => Err(SplitError(format!("fork: {}", io::Error::last_os_error()))),
            0 => {
                // The front half keeps the terminal it inherited.
                drop(root);
                Self::drop_root(uid, gid)?;
                Self::install_tty_filter()?;
                Ok(Split::Front(ReaderClient::over(front)))
            }
            child => {
                drop(front);
                let host = make_host();
                Self::serve(host.as_ref(), root);
                // The front half is gone. Leave no root process behind: T-73.
                let mut status = 0;
                // SAFETY: waitpid on our own child with a valid status pointer.
                unsafe { libc::waitpid(child, &mut status, 0) };
                let code = if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { 1 };
                std::process::exit(code);
            }
        }
    }

    /// The root half's loop: one line in, one line out, until the socket closes.
    pub fn serve(host: &dyn RootHost, stream: UnixStream) {
        let Ok(mut writer) = stream.try_clone() else { return };
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            if writeln!(writer, "{}", RootReader::answer_line(host, &line)).is_err() {
                break;
            }
        }
    }
}
