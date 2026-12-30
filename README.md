# Dockhand

Linux storage management from a terminal and over MCP: partitions, filesystems,
Linux MD (mdadm) arrays, and OpenZFS pools, with Proxmox VE awareness.

Dockhand drives the tools already installed on the host. The user states an
intent, a planner lowers it to ordered, explained steps, and nothing runs that
was not displayed first. Users should never have to compose a storage command.

> **Status: Phases 0 to 6 of the implementation guide.** Inspection, planning,
> provider diagnosis, MCP, and the whole interface work. **No operation
> performs a live write**: every one of the 141 catalogued operations is
> `planned` or `simulated`, and live writes stay disabled until an operation is
> `lab_verified` on the platform it runs on. The specification is
> [`design_docs/Dockhand-spec.md`](design_docs/Dockhand-spec.md) and is
> authoritative over the code.

## Build, run, test

Requires Rust; the version is pinned in `rust-toolchain.toml` and `rustup`
installs it on first use. No system library and no C compiler are needed.

```sh
cargo build --workspace                       # debug build
cargo test --workspace                        # 235 tests; 2 more need root in a VM and are ignored
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo xtask all                               # the gates of spec section 11

# The single static executable (5.2 MB, no dynamic dependencies):
cargo build --release --target x86_64-unknown-linux-musl -p dockhand
```

Run it as an ordinary user. No disks, privileges, ZFS packages, or network are
needed for the demo.

```sh
dockhand demo                         # the interface over synthetic disks; changes nothing
dockhand demo --stage pve_storage_registered   # start from a fixture stage
dockhand demo --stages                # list the 22 fixture stages
dockhand                              # live inspection of this host, read-only
dockhand inventory                    # the live inventory as plain text
dockhand doctor                       # provider diagnosis for this host
dockhand doctor --stage mdadm_missing # the same for a fixture stage
dockhand catalog                      # every operation, its hazard, and its status
dockhand mcp                          # MCP over stdio, live and read-only
dockhand mcp --demo                   # MCP over the prepared fixture (generation 42)
dockhand tui --write                  # refuses: live writes are disabled
```

Tests that rewrite golden files or snapshots after an intended change:
`DOCKHAND_BLESS=1 cargo test -p dockhand-providers --test golden_plans` and
`DOCKHAND_BLESS=1 cargo test -p dockhand-tui --test screens`. Review the diff.

## Shortest paths in the demo

Measured by `cargo run -p dockhand-providers --example traces`, at 120x36.

**Three blank disks to a mounted cache, 50 keys.**
`3 Space ↓ Space ↓ Space W` asks for a RAID 0 of three blank disks; `Enter`
follows the handoff to the Partition Manager; `W Tab Enter Enter`
reviews, applies, and returns. `2 E hotcache Enter /srv/cache Enter F Enter`
drafts the format against the pending array and follows the handoff back.
`W Tab Space Tab Enter Enter` reviews the array, accepts the RAID 0
acknowledgement, applies, and returns. `F Tab Enter Enter` formats, and
`M Tab Enter Enter` mounts.

**Eight blank disks to a RAID 60, 45 keys.** `3`, `↓` four times, then
`Space ↓` eight times; `L`, `↓` eleven times, `Enter` picks RAID 60;
`W Enter W PgDn Tab Enter Enter` partitions and returns;
`W Tab Enter Enter` creates both legs and the outer array.

**Eight blank disks to a stripe of mirrors, 29 keys.** `4`, `↓` four times,
`Space ↓` eight times, `L ↓ ↓ Enter W Tab Enter Enter`.

Keys: `1`-`4` choose a manager, `Space` checks a row, `W` reviews, `L` compares
layouts, `E` edits a name or the format form, `U` undoes, `R` rescans, `?`
helps, `Q` quits. `↑` from the top row reaches the manager tabs, where `←` `→`
choose a manager and `↓` returns. A review opens on a summary of what changes;
`D` shows every step and its exact command. Confirmation defaults to Cancel,
and every page of the summary must be shown before Apply is accepted.

## Permission model

- The terminal and MCP run unprivileged. Whatever needs root is reported as
  "needs root", not as missing.
- Started as root, every mode splits before it parses input: the interface
  drops to `dockhand` (or `nobody`), clears groups, sets no-new-privileges,
  proves it cannot regain root, and installs a filter against terminal input
  injection. A separate root half keeps root and answers a closed list of six
  read-only questions over an inherited socket pair. *The root path has not
  been run as root yet*; see the notes.
- Dockhand displays install commands and Proxmox commands. It never runs them,
  never invokes sudo, and never runs a package manager transaction. Stored
  commands are bare; `sudo` is added only when a command is displayed.
- MCP exposes inspect and propose only: no apply tool, no paths, no raw commands.

## Runtime packages

None are required to start. To be useful on a host Dockhand reads `sysfs`,
`/run/udev/data`, and `/proc`, and uses these when present: `mdadm`, `zpool` and
`zfs` (OpenZFS), `apt-get`, `dpkg-query`, `modinfo`, `modprobe` (dry run only),
and `udevadm` as a fallback. As root the root half also uses `blkid`.

## Where things are

| Path | What it is |
|---|---|
| [`design_docs/Dockhand-spec.md`](design_docs/Dockhand-spec.md) | The specification (0.3). Authoritative over the code. |
| `design_docs/screens/`, `design_docs/Dockhand.html` | Visual references for the terminal interface. |
| [`CLAUDE.md`](CLAUDE.md) | Implementation guide: order of work, hard limits, known traps. |
| [`impl_docs/working_notes.md`](impl_docs/working_notes.md) | What was learned in each phase, what is unverified, known gaps. |
| `impl_docs/` | The capability matrix, test results, traces, fixture doctor output, real terminal snapshots. |
| `fixtures/` | Real tool output captured in lab VMs, and in `ubuntu-24.04-nvme-lab/` on real NVMe drives. Parsers are tested against these first. |
| `lab/` | The scripts that produced the fixtures. All but `capture-proxmox.sh` destroy disks. `nvme-md.sh` and `nvme-zfs.sh` are for real spare NVMe drives. |
| `spikes/phase0/` | The Phase 0 recon spike. Not product code. |
| `xtask/` | Repository gates (`cargo xtask <name>`). |

| Crate | Responsibility |
|---|---|
| `dockhand-core` | Typed IDs, inventory graph, the operation catalog, layout planner, intent planner, plan renderer, and the session reducer |
| `dockhand-linux` | Unprivileged block inventory from sysfs and udev data files, mounts, swaps, host facts |
| `dockhand-provision` | Provider diagnosis, the apt adapter, install guidance grades, `doctor` text |
| `dockhand-providers` | Argument vectors, ZFS and MD parsers, and the simulation provider with its fixture stages |
| `dockhand-proxmox` | Proxmox VE storage and guest configuration parsers |
| `dockhand-runtime` | Live inventory assembly, the read-only command runner, the live session |
| `dockhand-tui` | The terminal interface: one textual-rs widget over a pure cell grid |
| `dockhand-mcp` | MCP server over stdio |
| `dockhand-executor` | The root half: privilege split and root reader. The write executor is not built |
| `dockhand` | The single executable |

## Safety

Live writes ship disabled until each operation has been verified on the
platform it runs on. Tests write only to files they created themselves. See
the hard limits in [`CLAUDE.md`](CLAUDE.md) and section 8 of the spec.

## License

Apache-2.0. See [`LICENSE`](LICENSE).
