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

## Phase 1. Vocabulary

Typed IDs, `Host`/`Product`/`KernelOrigin`/`Elevation`/`Privilege`, `ProviderState`, `Remedy`,
`Grade`, `Diagnostic`, the layout types, the Proxmox consumer types, the root reader's request
list, and the 141-operation catalog from appendices A, B, E, and F. *Learned:* the catalog is
about 1,300 lines of typed data by itself, which the 4,000-line core budget did not allow for;
`OpId` is six family enums so each match stays exhaustive and no file passes 500 lines; a
zpool keyword such as `cache` cannot name a pool, so the Proxmox cache pool in the fixtures is
`hotcache`. Two diagnostic codes were added, INVALID_NAME and INVALID_GEOMETRY, because refused
names, mount paths, chunk sizes, repeated parents, and mismatched sectors had no code.

## Phase 2. Layout planner

T-1 to T-5 pass. Survival is computed from a small shape tree and checked against exhaustive
enumeration of every failure combination up to 12 disks (T-3). *Learned:* native RAID 10 with
an odd member count, and the far and offset layouts, lose data on any two cyclically adjacent
disks, so their best case is `n - ceil(n/2)`, not `n/2`; the Linux RAID extent leaves 1 MiB
free at the end (last LBA 3,907,026,943 on the sample disk, matching the screens), which lets
a slightly smaller replacement disk hold the same partition; the default dRAID geometry
(`data = disks / 2`, one distributed spare) reproduces appendix D but is otherwise arbitrary.

## Phase 3. Plan renderer

One renderer, with eleven golden files: the six the guide names plus partitioning, format,
mount, and export. *Learned:* a leg created earlier in the same plan has no kernel node yet,
so it renders as `@name` with one header line saying it is resolved by UUID (E-4), rather than
a guessed `/dev/md127` as in the spec's example; a displayed line (the `pvesm add` line) is
never wrapped, so it can be selected; the plan suffix is an FNV hash for display only and must
not be mistaken for the digest the executor will compare.

## Phase 4. Terminal in simulation

All nine screens render from fixtures at 120x36 and 80x24 (20 text snapshots), the section 7
acceptance trace runs key by key, and its three repeats pass (replaced drive, mdadm missing,
lookalike NVMe boot disk, before and after renumbering). The Proxmox stages cover the blocked
export, the passed-through disk whose VM is stopped, the unreadable configuration, and both
boot layouts. *Learned:* putting the reducer in core lets the same trace run without a
terminal, under the Pilot, and in a real pseudo-terminal; the Pilot tests found three real
bugs that the reducer tests had missed (a stray key closed a dialog, review pages overflowed
at 80x24, and R was ignored during a review); fixture stages are built by replaying plans
through the simulator, so a stage cannot drift from what the planner produces.

## Phase 5. Provider diagnosis

The apt adapter and `dockhand doctor` work live and read-only: T-20 to T-33, T-35, T-36, and
T-50 to T-53 pass. *Learned:* the launcher takes a closed enum of probes, so a `Remedy` cannot
reach it by construction (T-33); `zfs version` is not read-only when no module is loaded (it
tries to load one), so the tool version then comes from `dpkg-query`; Dockhand never runs
`apt update`, so it cannot see a refresh error, and the enterprise-repository notice (T-53) is
derived from the apt sources and the lists directory instead; on this host the whole diagnosis
takes about one second against a two-second deadline.

## Phase 6. Live inventory and MCP

Live read-only inventory, the `dockhand` executable, MCP over stdio (nine tools), the root
reader, and the privilege split. *Learned:* this host's NVMe drives have no EUI or NGUID, so
their identity derives from the serial; the USB bridge mangles the boot disk's model and WWN;
`/proc/mdstat` brackets are device numbers, not slots; `mdadm --detail --export` cannot yield
an array on its own (no state, size, or chunk), so sysfs and plain `--detail` are the sources;
serde's `deny_unknown_fields` does not reject extra fields on unit variants of a tagged enum,
so the root reader checks request keys by hand (T-71 caught a request carrying a path being
answered); the 22.04 fixture has CRLF line endings from the serial console.

## Gates and line counts (end of Phase 6)

`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and
`cargo test --workspace` are clean: 227 passed, 0 failed, 2 ignored.

| Gate | Result |
|---|---|
| catalog-check | green: 141 operations match 141 appendix rows; 139 help verbs map to an entry or one of 36 exclusions |
| hazard-check | green: 10 declared sites in 5 files, all catalog verb text or diagnosis probes |
| remedy-check | green |
| loc-check | green against the budgets proposed in spec section 9 (see below) |
| doc-check | **red by design**: it checks appendix rows, diagnostic codes, stage names, and enum variants, and stays red until key hints and the text mock-ups are covered |

Production lines (non-blank, non-comment, before the first test module): core 7,273, linux
1,561, provision 1,264, providers 3,208, proxmox 714, runtime 335, tui 1,133, mcp 615,
executor 530, dockhand 326, xtask 447. Total 17,406.

## Changes proposed to the spec, for the author's review

All are edits in `design_docs/Dockhand-spec.md`; `git diff 6c37a2e -- design_docs/Dockhand-spec.md` shows them.

1. Section 9 budgets: core 4,000 to 7,500 and tui 3,500 to 1,500 (the reducer moved to core;
   the catalog is large); provision 1,300; proxmox 750; mcp 650; a new `dockhand` row of 400.
   Total 20,700.
2. Section 10: INVALID_NAME and INVALID_GEOMETRY added to the code list.
3. Section 11: an `observe` entry at `simulated` needs a fixture but no golden plan; doc-check
   is described as partial.
4. Section 12: three variant stages named (pve_lookalike_boot, pve_cluster_fs_down, pve_boot_4kn).
5. Appendix of observations: E-28 and E-29 added, from the NVMe lab runs, and section 5 item 5 now names
   the phantom array that has to be stopped before `fs.clear_signature` can work.
6. Section 4: arrows are not captive to the list (the user's request, 2026-12-28). Up from the
   top row focuses the manager tabs; Left and Right choose a manager; Down returns.
7. Sections 4 and 10, the review page (the user's annotated screenshot, 2026-12-28): review opens
   on a summary (each device now and afterwards, hazards with their devices, what is lost, what
   comes next, what Apply does here); the rendered steps and commands moved behind `D`. **This
   relaxes one rule:** Apply used to require every page of the rendered plan to have been shown;
   it now requires every page of the summary. Core's budget goes from 7,500 to 7,900 for it.

## Unverified assumptions

- **Nothing was run as root.** The privilege drop, the socket pair to a root half, T-70, and
  T-73 are written and not run. Only the terminal filter was proven (as an ordinary user).
- **Nothing was observed on Proxmox VE.** Every Proxmox stage is synthetic and every S-n fact
  is still unconfirmed. `fixtures/proxmox-ve-9.3/` does not exist yet, so T-65 ran against the
  stand-in only.
- The static executable was run on Ubuntu 24.04 only. T-75 asks for every target.
- The live ZFS path has run on ZFS 2.2.2 only (the NVMe lab). The line-format parsers are also
  tested against captures from 2.1.5 and 2.4.1; the JSON adapter has never run live.
- JSON keys for special, log, cache, and spare vdevs are from memory of OpenZFS source; no
  capture contains them.
- The Proxmox cluster filesystem type is assumed to be a `fuse` mount; the real string is unobserved.
- GPT GUIDs in a plan are derived deterministically. A live writer must draw them from the
  system's random source and show those, or the displayed plan would not match what is written.

## Known gaps

- No write executor, no journal, no approval phrase, no host writer lock. Live writes are
  refused in every mode. `gptman` is not used yet because no GPT is written outside the simulator.
- A failed MD member loses its slot in sysfs (`slot=none state=faulty`), so the live view shows
  that slot as missing and does not name the faulty device. Health is still right. Naming it
  needs a place in `MdArray` for members that hold no slot.
- The root reader's `ProbeSignatures` and `ExamineMember` are implemented and tested but not
  yet called by the live session; signatures are as udev last recorded them.
- The missing-tool screen shows the product name and kernel release, not the spec mock-up's
  full `PRETTY_NAME`, package manager, and kernel personality lines; `dockhand doctor` does show them.
- No configuration file: protected identities, the mount root (`/srv`), and color mode are
  fixed or detected. Live mode protects no pool by name.
- Screens 01 to 04 do not show running operations, and there is no background refresh.
- **Reported by the user, 2026-12-28: the header's `(gen N)` is confusing.** It is the
  inventory generation that plans are checked against, and it goes up by one on every `R`, so it
  reads as a refresh counter nobody asked for. Requested instead: automatic refresh, with the
  interval set on a configuration screen, a sensible default, 5 s as the fastest and 90 s as
  the slowest (for the least load on a rebuilding array). Done so far: the header now
  says `inventory generation N, <age>` at the user's request (at 80 columns only the mode is
  shown, because the label does not fit). Still to do: the timer and the screen. The spec is silent on a refresh
  interval, so this also needs a spec edit.
- Several keys of section 4 are not bound yet (S scrub, D datasets, P properties, C pool
  builder as a separate mode). Export is on `X` and pool purpose on `G`, which the spec does not assign.
- Package manager adapters other than apt return documentation only.
- The cold-reader test (a local 30B-class model answering ten questions) was not run: no such model here.
- The capture script should also record `dev` files, `md/` attributes, and mountinfo, and
  allowlist `nodes` in `storage.cfg`; its stand-in `sysfs.log` is truncated by its own 20 s cap.
- A stale-device refusal names the vanished disk by its inventory identity, not a friendly name.

## MD lab on real NVMe drives (2026-12-28)

The user allowed the three blank NVMe drives for RAID testing and gave this account sudo.
`lab/nvme-md.sh` ran the rendered mdadm commands from the golden plans against them, with
stdin closed and no `--run`, and captured what mdadm, sysfs, udev, and `dockhand inventory`
(as an ordinary user) said at each step. Masked output is in `fixtures/ubuntu-24.04-nvme-lab/md/`.
Kernel 6.8.0-163, mdadm 4.3. The drives were wiped afterwards and read as blank again.

What ran: one full-size RAID partition per disk at Dockhand's geometry (LBA 2048 to
4,000,794,623 of 4,000,797,360; `sgdisk -v` found no problems), the cache RAID 0 with the exact
golden command, ext4 (stride 128, stripe width 384, as the plan says), a mount with
nodev,nosuid,noexec, 256 MiB written and read back identical after a remount, stop and
reassemble. Then on 4 GiB partitions: RAID 5 with fail, remove, and re-add; RAID 50 with one
and then two failures in a leg; RAID 60 with two failures in a leg; RAID 1; RAID 10 near-2; a
RAID 0 over two RAID 1 pairs. Every create exited 0 with no prompt, and `/dev/md/<name>` was
present when mdadm returned each time, so E-4 did not reproduce here.

What it found:

- **Three faults in the live reader, fixed, with unit tests from the observed values.** The
  array name kept udev's `host:` prefix, so `array_named("cache")` would have missed. A member
  being rebuilt holds a slot and says `spare`; it was read as a hot spare. The filesystem on an
  array was looked up as if the array were a disk, so it was never found.
- **`dockhand inventory` printed too little to check anything.** It now prints each array's
  node, UUID, chunk, state, slots, contents, and mounts.
- **E-10 confirmed on hardware.** With two of three members failed in one RAID 5 leg, mdadm
  says the outer RAID 0 is `clean`; Dockhand's computed health says FAILED.
- **E-9 confirmed, with one difference (proposed as E-28).** A RAID 6 leg built over partitions
  that had held a RAID 5 leg exposed the old outer superblock. On a normal host udev is running,
  so incremental assembly claimed the new leg into an inactive array within the settle, and the
  outer create failed with "Device or resource busy" rather than with mdadm's question. The
  remedy has two steps: stop the phantom array, then clear the signature on the leg. Dockhand
  sees both facts unprivileged: the leg's `linux_raid_member` signature, and an inactive array
  that makes the inventory incomplete.
- The RAID 60 run puts two partitions of one disk in a leg, because three disks cannot give
  eight independent members. It proves the commands and the readers, not the redundancy.

No operation was marked `lab_verified`: the commands were run by a script, not by Dockhand's
executor, which does not exist yet.

## ZFS lab on real NVMe drives (2026-12-28)

`dockhand doctor` on this host said ZFS was not installed, that its module was on disk and not
loaded, and that apt could install `zfsutils-linux` with 6 new packages and none removed. That
package was then installed with apt by hand (the user asked for ZFS testing on these drives);
doctor afterwards says tools and module 2.2.2, ready. Both outputs are in the fixture folder.
ZFS stays installed on the host.

`lab/nvme-zfs.sh` then ran the rendered `zpool create` lines with no `-f`: the three-disk cache
stripe on whole disks with a dataset, 256 MiB written, a scrub, an export, an import and a
destroy; then on 4 GiB partitions a stripe of two mirrors, a RAIDZ1, and two RAIDZ2 vdevs, each
with members taken offline. Masked output is in `fixtures/ubuntu-24.04-nvme-lab/zfs/`. The
drives were wiped afterwards and read as blank again.

- **The live ZFS reader ran for the first time, and was right at every step.** Pool state, vdev
  kinds, which device is in which vdev (from `zpool status -P`, the E-20 problem), member
  states, ashift, compatibility, datasets, and mountpoints all matched ZFS. No code fix was needed.
  `dockhand inventory` now prints all of that.
- **E-13 confirmed.** As an ordinary user, `zpool create -n` printed a layout and exited 0
  without opening the disks; the real create and `zpool import` both failed on permissions.
- **E-29 proposed.** A pool destroyed with one member offline leaves that member looking active,
  and the next create over it is refused without `-f`. `labelclear -f` on a device with no label
  exits 255.
- ZFS refused to take the last good member of a mirror or RAIDZ1 offline ("no valid replicas").
- The export with an open volume (E-25) was deliberately not tried on this host.
- The datasets were mounted under `/mnt/dockhand-lab`, not at `/hotcache/guests` as the golden
  plan shows, to leave nothing at the top of the host's filesystem.

No operation was marked `lab_verified`, for the same reason as the MD run.

## Blocked on this host

- `/dev/kvm` is not accessible to this user and unprivileged user namespaces are blocked by
  AppArmor, so T-70 and T-73 (the root half in a disposable VM) are still not run. Nothing
  for a VM or container was installed.
