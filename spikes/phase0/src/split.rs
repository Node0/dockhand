//! Privilege split spike (DH-16). The front half drops root, installs a
//! system-call filter against terminal input injection, proves both, then draws.
//! As an ordinary user only the filter half can be exercised.
use std::io;

const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;
const TIOCLINUX: u32 = 0x541C;

fn check(ret: libc::c_int, what: &str) -> io::Result<()> {
    if ret == 0 { Ok(()) } else { Err(io::Error::other(format!("{what}: {}", io::Error::last_os_error()))) }
}

/// Deny ioctl(TIOCSTI) and ioctl(TIOCLINUX) with EPERM. The kernel truncates the
/// ioctl command to 32 bits, so only the low word is compared.
fn install_tty_filter() -> io::Result<()> {
    use libc::{BPF_ABS, BPF_JEQ, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W, sock_filter as F};
    let stmt = |code: u32, k: u32| F { code: code as u16, jt: 0, jf: 0, k };
    let jeq = |k: u32, jt: u8, jf: u8| F { code: (BPF_JMP | BPF_JEQ | BPF_K) as u16, jt, jf, k };
    let deny = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    let filter = [
        stmt(BPF_LD | BPF_W | BPF_ABS, 4),                 // seccomp_data.arch
        jeq(AUDIT_ARCH_X86_64, 1, 0),
        stmt(BPF_RET | BPF_K, deny),                       // any other ABI: refuse
        stmt(BPF_LD | BPF_W | BPF_ABS, 0),                 // seccomp_data.nr
        jeq(libc::SYS_ioctl as u32, 0, 4),
        stmt(BPF_LD | BPF_W | BPF_ABS, 24),                // args[1], low word
        jeq(libc::TIOCSTI as u32, 1, 0),
        jeq(TIOCLINUX, 0, 1),
        stmt(BPF_RET | BPF_K, deny),
        stmt(BPF_RET | BPF_K, libc::SECCOMP_RET_ALLOW),
    ];
    let prog = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_ptr() as *mut F };
    unsafe {
        check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), "no_new_privs")?;
        check(libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog), "seccomp")
    }
}

/// Permanently become `uid:gid`, with no groups and no capabilities.
fn drop_root(uid: libc::uid_t, gid: libc::gid_t) -> io::Result<()> {
    unsafe {
        check(libc::setgroups(0, std::ptr::null()), "setgroups")?;
        check(libc::setresgid(gid, gid, gid), "setresgid")?;
        check(libc::setresuid(uid, uid, uid), "setresuid")?;
        // Prove it: regaining user ID 0 must fail.
        if libc::setresuid(0, 0, 0) == 0 || libc::getuid() == 0 || libc::geteuid() == 0 {
            return Err(io::Error::other("root could be regained"));
        }
        let mut groups = [0 as libc::gid_t; 1];
        if libc::getgroups(1, groups.as_mut_ptr()) != 0 {
            return Err(io::Error::other("supplementary groups remain"));
        }
    }
    Ok(())
}

pub fn front_half() -> io::Result<String> {
    let mut report = String::new();
    let was_root = unsafe { libc::getuid() } == 0;
    if was_root {
        drop_root(65534, 65534)?;
        report.push_str("dropped root to nobody; ");
    } else {
        report.push_str("not root: drop NOT RUN; ");
    }
    install_tty_filter()?;
    unsafe { check(libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0), "dumpable")? };
    // Prove the filter on the inherited terminal (or any fd: the filter answers first).
    let byte = b'x';
    let ret = unsafe { libc::ioctl(0, libc::TIOCSTI, &byte) };
    let errno = io::Error::last_os_error().raw_os_error();
    if ret != -1 || errno != Some(libc::EPERM) {
        return Err(io::Error::other(format!("TIOCSTI was not blocked: ret {ret} errno {errno:?}")));
    }
    report.push_str("TIOCSTI blocked by filter");
    Ok(report)
}
