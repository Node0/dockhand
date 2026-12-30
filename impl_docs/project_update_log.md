# Dockhand | Project update log

A dated record of what was done, newest entry first. Detail, lab findings, and reasoning live in
`working_notes.md`; this file says what happened and where things stand.

## Where things stand (2026-12-30)

- **Branch and review.** All work is on `phase-0-6`, pushed, and open as pull request #1
  against `main`. The last commit is `7a4956d`.
- **Scope finished.** Phases 0 to 6 of the session guide, plus the follow-up work listed
  under 2026-12-28 below. The guide says to stop after Phase 6 unless told otherwise.
- **Dockhand does not write to disks.** Every mode refuses live writes. There is no write
  executor, journal, approval phrase, or writer lock yet. No operation is `lab_verified`.
- **Checks at the last commit.**

  | Check | Result |
  |---|---|
  | `cargo fmt --check` | clean |
  | `cargo clippy --workspace --all-targets -- -D warnings` | clean |
  | `cargo test --workspace` | 235 passed, 0 failed, 2 ignored (T-70, T-73: need root in a disposable VM) |
  | catalog-check, hazard-check, remedy-check, loc-check | green |
  | doc-check | red by design, until key hints and text mock-ups are covered |

- **Executable form.** Static (`x86_64-unknown-linux-musl`), run on Ubuntu 24.04 only.
- **Privilege split.** The ordinary-user path and the terminal filter are proven. Nothing
  has run as root: the root half, T-70, and T-73 are written and not run.

## Waiting on the author

1. **Review of the proposed spec edits** (`git diff 6c37a2e -- design_docs/Dockhand-spec.md`).
   Two deserve a deliberate yes or no:
   - Apply now requires every page of the review *summary* plus the acknowledgements. It no
     longer requires paging through every step. This relaxes an earlier rule.
   - The line budget for `core` went from 7,500 to 7,900 (total 21,100) to fit the review summary.
2. **Whether to install KVM with apt and build a throwaway VM** so T-70 and T-73 can run.
   Not authorized so far, so not done.
3. **Whether to start the path to live writes** (see "Not started" below).

## 2026-12-28

### Phases 0 to 6

| Phase | Outcome | Commits |
|---|---|---|
| Scaffold | Design seed unpacked to the repo root, workspace and README | `ac6de76` |
| 0. Recon | textual-rs 0.11.1 and rmcp 3.17.0 proven together; static build adopted; terminal filter proven as an ordinary user | `6c37a2e` |
| 1 and 2. Vocabulary, planner | Typed catalog of 141 operations, layout planner, intent planner | `236070f` |
| 3. Renderer | One renderer with golden files; simulation provider; fixture stages | `bd78f68` |
| 4. Terminal in simulation | Session reducer in core, nine screens from fixtures, the section 7 acceptance trace, Proxmox stages, pilot tests on the real widget | `4096cf6`, `93c2feb`, `f5e3e52` |
| 5. Provider diagnosis | apt adapter and `dockhand doctor`, read-only | `e2433b4` |
| 6. Live inventory and MCP | Unprivileged block, MD, and ZFS inventory; MCP over stdio (inspect and propose only); root reader and privilege split | `f063b4e`, `171a4bd`, `40120e7`, `1825d4a` |
| Gates and delivery | Five gates, README, notes, catalog, traces, terminal snapshots, fixture doctor output | `b61493d`, `bef9491`, `694417e`, `9d2b40b` |

### Lab on the three NVMe drives

Run with the author's permission, by guarded scripts (`lab/nvme-md.sh`, `lab/nvme-zfs.sh`)
that refuse the system disk, mounted disks, and anything that is not NVMe. The drives were
wiped back to blank after each lab and checked. Captures are in
`fixtures/ubuntu-24.04-nvme-lab/` with the host name, user name, and serial numbers masked.

- **MD** (kernel 6.8.0-163, mdadm 4.3; `3cf71d0`). RAID 0 with the golden command, ext4, mount,
  and a 256 MiB read-back; RAID 5 fail, remove, re-add; RAID 50; RAID 60; RAID 1; RAID 10;
  stripe of mirrors. E-9 and E-10 confirmed. E-4 did not reproduce. New observation E-28:
  udev assembles a stale superblock inside a new leg into a phantom array, and the outer
  create then fails "busy". Three live-reader fixes came out of it (array name without the
  host prefix, a slotted spare reads as rebuilding, signature from udev).
- **ZFS** (2.2.2; `14dd7e7`). Whole-disk stripe with dataset, scrub, export, import, destroy;
  stripe of mirrors; RAIDZ1; striped RAIDZ2 with members offline. The live reader matched
  at every step. E-13 confirmed. New observation E-29: destroying a pool with an offline
  member leaves a label that reads "potentially active".
- **Host changes outside the repo.** `zfsutils-linux` 2.2.2 was installed with apt for this
  lab and is still installed. Nothing else was installed.
- The seven "Disk failure" lines on the server console were the lab's seven deliberate
  `mdadm --fail` commands. There were no I/O or NVMe errors.

### Changes from the author's feedback on the live TUI

| Request | What changed | Commit |
|---|---|---|
| `(gen N)` in the header is confusing | Header says `inventory generation N, <age>`; at 80 columns it shows the mode only | `8af6b21` |
| Arrows should not be captive to the list | Up from the top row focuses the manager tabs; Left and Right choose a manager; Down, Enter, or Esc returns to the list | `fb31ec4` |
| Review should explain the task, not dump steps | Every manager's review opens on a summary: what changes, what is lost, what comes next, on this host. Steps and exact commands are one key away on `D` | `7a4956d` |
| Screenshots should not be committed | `design_docs/screenshot_annotations/` is in `.gitignore` | `7a4956d` |

Shortest keystroke paths after these changes: 50 keys to a mounted cache, 45 to a simulated
RAID 60, 29 for the stale-device rejection (`impl_docs/traces.txt`).

## Not started

- **Automatic refresh and its configuration screen** (requested: a default interval, 5 s
  fastest, 90 s slowest). Needs a spec edit first, because the spec names no interval.
- **Naming a failed MD member.** The live view shows the slot as missing and does not name
  the faulty device. Health is reported correctly.
- **Live writes.** Write executor, journal, approval phrase, writer lock; then the root
  tests in a VM; then the lab re-run through Dockhand so operations can be marked `lab_verified`.
- **Proxmox VE.** Nothing has been observed on a real host. Every S-n fact is unconfirmed,
  and T-65 has run against the stand-in capture only.

The full list of gaps and unverified assumptions is in `working_notes.md`.
