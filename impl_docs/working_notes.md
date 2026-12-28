# Working notes

Discoveries go here. Changes to intended behavior go in the spec.

## Scaffold (2026-12-28)

- The seed was unpacked to the repository root: `CLAUDE.md`, `fixtures/`, and `lab/` at the
  root; the spec, screens, and HTML study under `design_docs/`. Path references in `CLAUDE.md`
  and spec section 4 were updated to match.
- Development host: Ubuntu 24.04.5, kernel 6.8.0-163, ordinary user without passwordless sudo.
  mdadm, blkid, and udevadm are installed; zpool is not. Rust 1.101.0 from rustup, with the
  `x86_64-unknown-linux-musl` target.
- The workspace has one crate per component of spec section 9, plus a thin `dockhand` binary
  crate that the component table does not list. Its budget is proposed in Phase 0.

## Phase 0. Recon (2026-12-28)

The spike lives in `spikes/phase0/` with its own lockfile. It is not product code and is not a
member of the workspace. Reproduce with:

```sh
cd spikes/phase0
cargo test                                               # Pilot: tabs, table, modal, timer
cargo build --release --target x86_64-unknown-linux-musl
python3 prove.py $PWD/target/x86_64-unknown-linux-musl/release/phase0-spike         # TUI in a pty + MCP
python3 prove.py $PWD/target/x86_64-unknown-linux-musl/release/phase0-spike split   # same, behind the filter
target/x86_64-unknown-linux-musl/release/phase0-spike udev                           # T-75 comparison
```

**Resolved versions.** Rust 1.101.0 (minimum for textual-rs is 1.88). textual-rs 0.11.1,
ratatui 0.30.2, crossterm 0.29.0, rmcp 3.17.0 (features `macros`, `server`, `schemars`,
`transport-io`; default features off, which drops chrono), gptman 3.1.1, tokio 1.x
(current-thread runtime), schemars 1.2.3, rustix 1.x, libc 0.2.

**Toolkit: textual-rs adopted.** Tabs (`TabbedContent`), `DataTable`, `ModalScreen`, and `Pilot`
compile and work together. rustual was not needed.

Differences from what the spec and docs led me to expect:

- `TestApp` is synchronous, as the spec says, but it owns a `LocalSet` and `Pilot::settle_until`
  drives timers and workers, so a background update *can* be asserted headlessly. The real
  pseudo-terminal proof was still done (below).
- Workers and timers run on a `LocalSet` on the UI thread (`ctx.run_worker`, `ctx.set_interval`).
  Blocking probes must go through `spawn_blocking` or a thread; a worker future that blocks would
  freeze the screen.
- `App::run` builds its own current-thread Tokio runtime. Dockhand must not call it from inside
  another runtime.
- Key input that matches no binding reaches the focused widget's `on_event` as a
  `crossterm::event::KeyEvent`. This is how text fields and the "1-4 outside text fields" rule
  can be implemented by one root widget.
- The toolkit reserves Ctrl+P (command palette) and F5 (theme cycle) and enables mouse capture.
  None of those collide with the spec's keys. The theme key is rebindable.
- The render loop redraws every 33 ms regardless of events, so state changed by a worker shows
  up without an explicit render request.
- crossterm reads keys from stdin when stdin is a terminal and only falls back to opening
  `/dev/tty` otherwise, which is what the privilege split needs (the front half keeps the
  inherited descriptors).

**Static build: adopted (DH-23).** `x86_64-unknown-linux-musl` needed only the rustup target, no
system package and no C compiler wrapper. The spike binary (textual-rs + rmcp + gptman) is a
4.1 MB static-pie with no dynamic dependencies. From that binary, in a real pseudo-terminal at
120x36: the alternate screen was entered, the table was drawn, the tick counter redrew with no
input sent, a key opened the modal, and `q` exited 0 with the terminal restored. The same
binary completed an MCP `initialize`, `tools/list`, and `tools/call` over stdio, with nothing
on stderr and only protocol messages on stdout. It also ran with an empty environment from an
empty directory. Not proven: the same on 22.04, 26.04, and Proxmox VE (T-75 says every target).

**udev reader (T-75).** A 10-line reader of `/run/udev/data/b<major>:<minor>` (the `E:` lines)
agreed with `udevadm info --query=property` for all 14 block devices on this host, after
setting aside the properties udevadm takes from the kernel uevent rather than the database
(DEVPATH, DEVNAME, DEVTYPE, MAJOR, MINOR, SUBSYSTEM, DEVLINKS, TAGS, CURRENT_TAGS,
USEC_INITIALIZED, DISKSEQ, PARTN, PARTNAME, PARTUUID). Device links are the `S:` lines of the
same file. Only udev 255 (Ubuntu 24.04) was compared.

**Privilege split: partly proven.** This host has no passwordless sudo, and unprivileged user
namespaces are blocked by AppArmor, so the root path could not be run at all.

- *Proven here, as an ordinary user:* the seccomp filter that answers EPERM to
  `ioctl(TIOCSTI)` and `ioctl(TIOCLINUX)` installs under no-new-privileges, and the TUI then
  draws, redraws, and takes keys normally on the inherited pseudo-terminal. The EPERM came from
  the filter, not the kernel: this kernel has `dev.tty.legacy_tiocsti=0`, which would answer EIO.
- *Written, NOT RUN:* clearing groups, `setresgid`/`setresuid` to nobody, the attempt to regain
  user ID 0, and the socket pair to a root half. `spikes/phase0/src/split.rs` holds the code.
- The filter is x86-64 only and refuses every system call made through another ABI.

**Other findings.**

- `git push` to origin is refused with HTTP 403 although `gh` reports the account as logged in:
  the token can read the repository but not write its contents. Commits stay local.
- The seed's hard limits forbid storage mutations on the development host; the owner has since
  allowed tests on the three NVMe drives. Without sudo that permission cannot be used yet.
