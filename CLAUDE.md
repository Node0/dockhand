# Dockhand | Implementation session guide

Read `design_docs/Dockhand-spec.md` in full before writing code. It is authoritative. Section 16 covers Proxmox VE, which shapes the types from Phase 1 even though its live testing comes later. Then inspect `design_docs/screens/01` through `06` and skim `fixtures/README.md`. The PNGs are visual references. `design_docs/Dockhand.html` is an offline design study only. Do not embed a browser.

Keep the names, four tabs, ownership boundaries, keyboard paths, and warnings. Cite tags (DH-n, E-n, S-n, T-n) in comments and commits instead of re-explaining them. E-n was observed in the lab. S-n was only read in Proxmox source, so it can justify a refusal but never an enabled write.

## Order of work

**Phase 0. Recon, no product code.** Compile textual-rs tabs, table, modal, and Pilot together, then rmcp over stdio. TestApp does not run the full async loop, so also prove redraw during a background update in a real pseudo-terminal. Record resolved versions, features, minimum Rust version, and any differences from the docs in `impl_docs/working_notes.md`. Commit a lockfile. If textual-rs fails the spike, switch to rustual and record why.

Also prove two designs from section 9, and record the result of each:

1. *Static build.* Build for a static target with no libudev or libblkid. Run the real TUI in a pseudo-terminal and complete an MCP handshake from that binary, not just a link test. Compare a small `/run/udev/data` reader with `udevadm info` (T-75). If it fails, use the dynamic fallback and say why. If the static target needs a toolchain component, `rustup` is fine. If it needs a system package, name it and ask.
2. *Privilege split.* The spike must work when started as an ordinary user. The root path needs a disposable VM or container, never the development host. Show that the front half keeps drawing on the inherited terminal after dropping root. If no such environment is available, write the test, mark it not run, and continue.

**Phase 1. Vocabulary.** Typed IDs, `Hazard`, `Operation`, `OpId`, `Remedy`, `ProviderState`, `Grade`, `Diagnostic`, the layout types, and the complete catalog from appendices A, B, E, and F with status `planned`. Include `Host`, `Product`, `KernelOrigin`, `Elevation`, and `Privilege` from section 6, the Proxmox consumer types from section 16, and the root reader's closed request list from section 9. Commands are stored bare from the first line of code, and only the renderer knows about sudo (T-35). Create all Proxmox fixture stages now, including the boot disk that matches the cache disks. Build `catalog-check`, `hazard-check`, and `loc-check` now, while they are cheap.

**Phase 2. Layout planner.** Pure code. T-1 to T-5 green, including exhaustive failure enumeration.

**Phase 3. Plan renderer.** One renderer with golden files for the cache RAID 0, a RAID 50, a RAID 60, a stripe of mirrors, a striped RAIDZ2, and the Proxmox cache as a three-disk ZFS stripe with its registration line.

**Phase 4. Terminal in simulation.** All nine screens from fixtures, then the acceptance trace in section 7, including the run that starts with mdadm missing and the run with a look-alike NVMe boot disk. Then the Proxmox stages: the blocked export, a passed-through disk whose VM is stopped, an unreadable configuration, and both boot layouts. T-54 to T-63 run against fixtures here.

**Phase 5. Provider diagnosis.** The apt adapter and `dockhand doctor`, live and read-only. T-20 to T-36 and T-50 to T-53. Run the apt dry run unprivileged, always. Test parsers against `fixtures/` before trusting them on a host.

**Phase 6. Live inventory and MCP.** Read-only, unprivileged. MD through sysfs and udev, ZFS through the line-format adapter, with the JSON adapter tested against the 26.04 fixtures. Build the root reader and its parsers, tested with fixtures and T-64, T-66, and T-71. Its live use waits for a disposable VM.

Stop there unless told otherwise. Milestones C to E need disposable VMs. Milestone P needs a real Proxmox VE host. When its capture arrives in `fixtures/proxmox-ve-9.3/`, run T-65 against it, compare it with every S-n fact, and report each difference before changing code.

At the end of each phase, run all gates, report the line counts, and add one paragraph to `impl_docs/working_notes.md` saying what was learned. Discoveries go in the notes. Changes to intended behavior go in the spec, as an edit the author can review.

Proceed without waiting for routine design choices. The open decisions in section 15 have defaults, so use them. If blocked on one provider, leave its operations visibly `planned` and continue elsewhere.

## Hard limits

- Never run a storage mutation on the development host. Never use sudo, install a privileged service, or infer permission from this file.
- Never run a system package manager transaction (apt, dnf, and similar). Cargo is fine. If the build needs a system library, name it and ask. Dockhand displays install commands and does not execute them, and neither do you on its behalf.
- Live writes on Proxmox VE stay disabled until they are `lab_verified` on Proxmox VE. Passing on Ubuntu does not count, and neither does the stand-in capture.
- Never write code that runs `pvesm`, `pvesh`, `qm`, `pct`, or `proxmox-boot-tool`, or that opens `/etc/pve/priv`.
- Local write tests touch only regular files that the test itself created.
- No mocked result may appear as live success. No operation is `lab_verified` without captured output from that platform.
- Never weaken a check, gate, or test to make it pass. If one is wrong, say so and propose the spec change.
- The demo must run as an ordinary user with no disks, privileges, ZFS packages, or network.

## Traps already found, so do not rediscover them

- mdadm can exit 0 before `/dev/md/<name>` exists. Resolve by UUID. (E-4)
- The outer array of a RAID 50 says "clean" while a leg is dead. (E-10)
- mdadm 4.2 on 22.04 can lose an array while reporting that it refused. (E-18)
- `zpool list -v -H` does not show which disk belongs to which vdev. (E-20 and section 9)
- An unprivileged `zpool create -n` does not look at the disks. (E-13)
- Neither LTS release has ZFS JSON output. (E-20)
- A pool made on 24.04 with default features will not open on 22.04. (E-15)
- "Try modprobe zfs" is wrong when the module is not on disk. (E-16)
- An apt dry run as root writes to disk. As an ordinary user it does not. (E-23)
- Exporting a pool with an open volume can hang beyond SIGKILL, and then finish later. Check first. (E-25)
- The default portable pool cannot use RAIDZ expansion. (E-26)
- On Proxmox VE, asking for storage status can import a pool. Read the files instead. (S-7)
- Proxmox undoes an export or unmount of registered storage within seconds. (S-6, E-27)
- A container disk directly under a mountpoint=none pool root cannot be mounted. VM disks work, so the mistake hides. (E-24)
- A passed-through NVMe drive can look blank while its VM is stopped. (S-14)
- The boot disk may be an NVMe drive identical to the cache disks. (DH-21)

## Deliver

Source, a README with exact build, run, and test commands, the capability matrix printed by `dockhand catalog`, real terminal snapshots, test results including skipped tests, and unverified assumptions. Document runtime packages, the permission model, and known gaps. Include the shortest keystroke path from three blank simulated disks to a mounted cache, the shortest path to a simulated RAID 60, a stale-device rejection trace, a blocked Proxmox export trace, and `dockhand doctor` output for each missing-provider and Proxmox fixture. Report which form of the executable was adopted, static or dynamic, and what was and was not proven about the privilege split.
