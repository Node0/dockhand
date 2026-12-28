# Dockhand

Linux storage management from a terminal and over MCP: partitions, filesystems,
Linux MD (mdadm) arrays, and OpenZFS pools, with Proxmox VE awareness.

Dockhand drives the tools already installed on the host. The user states an
intent, a planner lowers it to ordered, explained steps, and nothing runs that
was not displayed first. Users should never have to compose a storage command.

> **Status: scaffold.** The workspace builds, but no feature is implemented yet.
> Progress is recorded phase by phase in [`impl_docs/working_notes.md`](impl_docs/working_notes.md).
> No operation performs a live write.

## Where things are

| Path | What it is |
|---|---|
| [`design_docs/Dockhand-spec.md`](design_docs/Dockhand-spec.md) | The specification (0.3). Authoritative over the code. |
| `design_docs/screens/`, `design_docs/Dockhand.html` | Visual references for the terminal interface. |
| [`CLAUDE.md`](CLAUDE.md) | Implementation guide: order of work, hard limits, known traps. |
| `fixtures/` | Real tool output captured in lab VMs. Parsers are tested against these first. |
| `lab/` | The scripts that produced the fixtures. All but `capture-proxmox.sh` destroy disks. |
| `impl_docs/` | Working notes: what was learned, what is unverified. |
| `crates/` | The Cargo workspace, one crate per component of spec section 9. |
| `xtask/` | Repository gates (`cargo xtask <name>`), spec section 11. |

## Workspace

| Crate | Responsibility |
|---|---|
| `dockhand-core` | Typed IDs, inventory graph, operation catalog, drafts, layout planner, safety decisions, plan rendering |
| `dockhand-linux` | sysfs, udev data files, mountinfo, swaps, host identity, low-level probes |
| `dockhand-provision` | Provider diagnosis, package manager adapters, install guidance grades |
| `dockhand-providers` | Partition, filesystem, MD, and ZFS providers, plus the simulation provider |
| `dockhand-proxmox` | Proxmox VE storage and guest configuration parsers, consumer edges |
| `dockhand-runtime` | Workers, snapshots, journal, narration |
| `dockhand-tui` | The terminal interface |
| `dockhand-mcp` | MCP server over stdio: inspect and propose only |
| `dockhand-executor` | The root half: privilege split, root reader, write executor |
| `dockhand` | The single executable that serves every mode |

## Build and test

Requires Rust (the version is pinned in `rust-toolchain.toml`; `rustup` installs it on first use).

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
```

## Safety

Dockhand is being built to manage real disks, so the rules are strict from the
first commit: live writes ship disabled until each operation has been verified
on the platform it runs on, Dockhand never runs a package manager or `sudo`,
and tests write only to files they created themselves. See the hard limits in
[`CLAUDE.md`](CLAUDE.md) and section 8 of the spec.

## License

Apache-2.0. See [`LICENSE`](LICENSE).
