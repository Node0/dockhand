# Dockhand 0.3
## Linux storage management from a terminal and MCP

Revised December 27, 2026. Supersedes 0.2.

## 0. How to read this document

This specification is authoritative over the code. Where they disagree, the code is wrong until the spec is changed. Known gaps are listed openly in section 15 and are never smoothed over.

Four kinds of tag appear throughout. **DH-n** marks a decision, collected in section 14. **E-n** marks a behavior observed on real tools in a lab VM, collected in section 13. **S-n** marks something read in Proxmox source or documentation and not yet observed on a running Proxmox host, collected in section 17. **T-n** marks a required test, collected in section 12. An S-n fact may shape a design or cause a refusal. It may never justify enabling a write. Code comments and commit messages cite the tag instead of re-explaining the reasoning.

What changed since 0.2:

- Proxmox VE is a first-class target with its own identity, remedies, safety checks, fixtures, and validation status (section 16). Ubuntu remains the first gate.
- Displayed commands carry sudo only when it is needed and present (section 6).
- Starting as root is a defined path: the interface gives up root, and a small root half keeps it (section 9).
- Protection of the boot disk never relies on device type (section 9).
- An operation that cannot be interrupted is checked before launch, because a timeout does not stop it (E-25).

What changed in 0.2:

- A missing mdadm or missing ZFS is now a guided, solvable state, with an install command that Dockhand has checked on this host (section 6).
- The complete mdadm and OpenZFS feature sets are in scope, including RAID 50, RAID 60, stripes of mirrors, RAIDZ1/2/3, striped RAIDZ, and dRAID (section 5, appendices A and B). LVM2 comes later, then btrfs.
- Ubuntu 22.04 LTS and 24.04 LTS are both required validation targets.
- Working practices from DiamondJS shape the code so that a human and an LLM can both follow it (sections 1, 9, 10, and 11).

**First use case.** On the four-RTX-3090 server, turn three dedicated NVMe devices into a disposable Linux MD RAID 0 cache. Preserve the boot device, whatever kind of device it is, and the eight HDDs intended for ZFS. On Proxmox VE the recommended cache is a three-disk ZFS stripe instead (section 16). Also support independent creation and administration of an OpenZFS pool. Users should never have to compose a storage command.

**Design assumptions.** Linux host, local interactive terminal, no network listener. One Rust application with separate TUI, MCP, and privileged execution modes. Dockhand drives the host's installed mdadm, zpool, and zfs programs. It does not bundle, link, or build them. One executable serves every mode. A missing provider degrades only the capabilities that need it. A missing safety probe blocks every write whose eligibility it decides.

## 1. The Zen of Dockhand

These are tie-breakers with consequences, adapted from DiamondJS.

**Show your work.** A plan is compiled output. The user states an intent, the planner lowers it to ordered steps, and each step carries a comment saying what it does, why that value was chosen, and how success will be verified. Nothing runs that was not displayed.

**The planner absorbs complexity.** Geometry, slot order, chunk math, version differences, and prerequisites belong in the planner. The executor is deliberately dull: it runs one listed step, checks it, and stops on surprise.

**A name promises a state.** `verified` means Dockhand re-read the system and the postcondition held. It never means "the command exited 0". The same rule governs phases, install guidance, and capability status.

**One vocabulary per concept.** Every "you cannot do that yet, here is what to do" answer uses one type, `Remedy`, whether the cause is a missing partition, a missing package, or a protected disk.

**Closed world, declared as data.** Every operation Dockhand can perform is an entry in one typed catalog. If it is not in the catalog, it does not exist. There is no plugin registry, string dispatch, or raw-argument escape hatch.

**Fail closed, and say why.** A check that throws, times out, or returns something unrecognized is a refusal, with a message that names the fix.

**Few settings.** Configuration covers protected identities, the mount root, and color mode. Behavior is decided here, not in a file of switches.

**Barely noticed is victory.** Finding the next safe step should feel obvious.

## 2. Validated hosts

There are two independent gates (DH-2). An operation goes live on Ubuntu after it passes on both LTS releases, and on Proxmox VE after it passes on Proxmox VE. Ubuntu is worked on first, but neither gate waits for the other, and passing one never counts toward the other.

### Ubuntu, the first gate

Ubuntu keeps the storage tools fixed for the life of a release while the optional HWE kernel moves ahead, so each release has two real combinations.

| Target | Kernel | mdadm | ZFS tools | ZFS module |
|---|---|---|---|---|
| 22.04 GA | 5.15 | 4.2 | 2.1.5 | 2.1.5 |
| 22.04 HWE | 6.8 | 4.2 | 2.1.5 | 2.2.2 |
| 24.04 GA | 6.8 | 4.3 | 2.2.2 | 2.2.2 |
| 24.04 HWE | 7.0 | 4.3 | 2.2.2 | 2.4.1 |

### Proxmox VE, the second gate

| Target | Kernel | mdadm | ZFS tools | ZFS module |
|---|---|---|---|---|
| Proxmox VE 9.3 | 7.0 | 4.4, not preinstalled | 2.4 | 2.4 |

These versions come from source and package listings (S-1), not from a running host. Proxmox VE has its own `lab_verified` status. Until it is earned, every write there stays disabled, while inventory, planning, and guidance work.

### Look-ahead and other systems

Ubuntu 26.04 (kernel 7.0, mdadm 4.5, ZFS 2.4.1) is a look-ahead target. It is where JSON output and RAIDZ expansion can be tested, and it is the closest stand-in for Proxmox VE until a real host is available. It does not gate the release.

Other distributions receive read-only inventory and install guidance. Live writes stay disabled there until someone runs the lab suite on that distribution and commits the captured output.

Capability is probed, never inferred from the release name. The same release behaves differently on its two kernels, as the linear personality shows (E-3).

## 3. What to build first

| Milestone | Exit test |
|---|---|
| A. Terminal | All four managers, the layout picker, and the missing-tool screens render from fixtures. A user can stage, undo, meet a prerequisite, go there, return, and complete the simulated cache workflow, a simulated RAID 60, and a simulated stripe of mirrors. Fake writes change only the fixture. |
| B. Inspect and diagnose | Live read-only inventory and MCP agree on topology, eligibility, and blockers. Provider diagnosis gives the correct remedy for every row of T-20 to T-32 and T-50 to T-53. No root needed to launch. Unknowns stay visible. |
| C. MD | In a disposable VM: create three GPT members and one RAID 0, format only the assembled device, mount, verify a file, unmount, stop, and reassemble by UUID. Then every level, then RAID 1+0, 50, and 60, then member replacement, growth, and reassembly after reboot. |
| D. OpenZFS | In a disposable VM: every vdev type, striped variants, support vdevs, datasets, snapshots, send and receive, replacement, export, and import by GUID. |
| E. Retire and salvage | Destroy, clear metadata, forced assembly, and pool recovery, each against deliberately damaged lab storage. |
| P. Proxmox VE | On a real Proxmox VE 9.3 host with spare disks: confirm every S-n fact, then run milestones C and D there, plus T-50 to T-66. Runs whenever the host is ready, in parallel with C to E. |

Live mutations stay behind provider switches that ship disabled until their integration tests pass. The catalog is complete from the first day. What grows is each entry's status: `planned`, `simulated`, then `lab_verified` for named platforms. The UI shows planned entries with their status, so nobody has to wonder whether a feature was forgotten. An operation is live only when `lab_verified` covers the running combination of product, mdadm, kernel, ZFS tools, and ZFS module, compared at major.minor.

This is a scope contract, not a promise that everything lands in one session. A realistic first session is milestone A, the diagnosis half of B, and the catalog as typed data. Proxmox shapes the types, fixtures, and screens from that first session, even though its live milestone comes later.

## 4. Terminal contract

The six PNGs in `design_docs/screens/` are independent simulated moments. The offline Dockhand.html study supports 1–4, F on tab 2, W on tab 3, Enter, Esc, and ?. Other hints describe Rust actions. Figures, names, health, serials, and node assignments are synthetic. The images predate 0.3: they show a USB boot disk and no product name. The USB disk is sample data and never a rule for finding the boot disk (DH-21), and the header needs the product added. The reference grid is 120 columns by 36 rows. Aim for cell alignment, not font-specific pixels.

| Screen | Contract |
|---|---|
| 01 Partition | Inventory on left, selected disk and proposed GPT on right, inclusive sector extent below. Label observed and pending states separately. |
| 02 Filesystem | A pending MD output can carry a form draft. No format action can target an unresolved output. |
| 03 MDADM | Checked rows show slot order. The cursor is independent of selection. The stripe preview follows slot order. |
| 04 ZFS | Expand pool, then vdev, then leaf. Show raw pool allocation separately from dataset space. |
| 05 Handoff | Offer navigation, explain missing state, preserve the originating form. |
| 06 Review | Opens on a summary in the user's terms: each device now and afterwards, each hazard with the devices it applies to, what is lost, what comes next, and what Apply does on this host. The rendered steps and commands are one key away (D). Live review must also offer full target details and a separate confirmation step. |
| 07 Missing tool | New, text mock-up in section 6. Reuses the dialog of screen 05. |
| 08 Layout picker | New, described in section 5. |
| 09 In use by Proxmox | New, text mock-up in section 16. Reuses the dialog of screen 05. |

The header always identifies host, product (such as Ubuntu 24.04 or Proxmox VE 9.3), mode (SIMULATION, LIVE READ-ONLY, or LIVE WRITE), inventory freshness, and MCP policy. Reserve the bottom two rows for context actions and navigation. Use dark navy #0c1521, panels #122031, active mint #5ae2ca, focus #1c4050, text #edf5ff, muted #96acc0, warning #ffbf78, and error #ff938c. Supply ANSI-16 and plain alternatives. Use text and symbols, not color alone, for locked, dirty, stale, and failed. Escape control characters, including terminal sequences in labels and backend output. Fit by display cells. At 100×30 collapse details into an inspector. At 80×24 use a single scrolling pane and numbered short tabs. Below that allow inspection and resizing only. Never elide a destructive target in confirmation. Paginate long reviews and require all pages visited.

Keys 1–4 select managers outside text fields. Tab and Shift-Tab cycle panes. Arrows move, and they are not captive to the list: Up from the top row moves focus to the manager tabs, where Left and Right choose a manager and Down returns to its list. No row action works while focus is on the tabs. Space toggles, Enter inspects or follows the focused safe choice, Esc backs out, R refreshes, L opens the layout picker in tabs 3 and 4, ? opens contextual help, and Q offers discard on dirty exit. Each manager owns its cursor, filters, scroll, form, validation, and undo stack. W opens review for the current manager only. Never write on tab change. Keep focus inside dialogs. Live confirmation defaults to Cancel. Show running operations across tabs and prevent conflicting changes. Restore terminal state on error or panic.

### Partition Manager

Select a disk, then N for a new extent, E for staged edits, D for removal from the draft, U to undo, and W for review. A blank disk offers an explicit GPT initialization. Offer "Linux RAID member" spanning the aligned usable region. Generate distinct disk and partition GUIDs. The Linux RAID type GUID is A19D880F-05FC-4D3B-A006-743F0F84911E. Compute from device geometry, never from sample LBAs. Align to at least 1 MiB while honoring physical sector and alignment offset. Use checked integer byte math, convert to logical LBAs at boundaries, and reserve both GPT copies. Show old and new partition entries, table and header regions, protective MBR, and exact changed sector ranges using a scratch overlay. Re-open and verify both CRCs, geometry, and expected kernel partition nodes before offering a member. A successful table write with a failed reread is partial success, not permission to continue.

The first live scope covers blank disks and adding into verified free space on valid GPTs with no in-use children. Existing partition deletion, moving, shrinking, hybrid or legacy MBR writes, and repair remain disabled. Never change filesystem boundaries by changing GPT alone. Support cloning the proposed layout onto other eligible blank disks with regenerated GUIDs and individual geometry validation. Show each target and its independent outcome.

### Filesystem Manager

Inspect signatures, UUID, label, capacity, use, owner, and mount options. F opens format, M mounts, U unmounts, and I inspects. Start with ext4 on verified empty standalone partitions or an assembled idle MD device. XFS follows when its adapter is tested. Use an explicit filesystem and validated label. Show the target and old signatures. Probe again afterward, capture the new UUID, and require a separate mount review. Mount only onto a verified empty directory under a configured local root with no symlink traversal, initially /srv. Use safe options such as nodev, nosuid, and noexec where compatible, and display them before approval. No lazy or forced unmount. No automatic fstab or initramfs edits. Show that a session mount does not survive reboot.

An MD member goes to MDADM for array inspection. A ZFS dataset or member goes to ZFS. A blank disk needing an extent goes to Partition. Ambiguous, stale, or existing signatures block fresh formatting. Show the detected type and offsets where known. Clearing a stale signature is its own catalogued destructive operation, `fs.clear_signature`, which names one device, one signature type, and one offset. It is never implied by Format or Create. A signature-free probe does not establish that an arbitrary disk has no valuable data.

On a striped array, show the stride and stripe width that mkfs will pick up from the block device, and verify them afterward (E-7).

### MDADM Manager

Two modes: existing arrays, and create draft.

For existing arrays show UUID, kernel node, name, level, metadata, chunk, layout, consistency policy, per-member state, degraded state, and sync progress. Every MD operation in appendix A is reachable from here. Never assemble by broad scan.

For create, choose name, level, ordered members, chunk, layout, consistency policy, spares, and metadata, or start from the layout picker. Reject repeated parents, overlapping extents, absent members, names already used, mismatched logical sectors, unsupported geometry, and conflicting signatures. Unequal members are allowed only with the wasted space shown. Support explicit slot reordering. Never suggest parity or spares for RAID 0.

The sample uses the name cache, metadata 1.2, three Linux RAID partitions, and 512 KiB chunks. The full stripe is 3 × 512 KiB = 1.5 MiB. Chunk is editable and illustrative, not a benchmark result. Capacity is an estimate until MD reports the actual size. Never promise summed drive throughput. For RAID 0, require explicit acknowledgement that losing one member destroys the array. Verify array UUID, slots, level, chunk, count, state, new holder relationships, and size.

Resolve every array by UUID, never by its /dev/md name, because the name link can be absent after a successful create (E-4). Offer "Continue in Filesystem Manager" only after verification. Provide a reboot readiness report covering the initramfs, mdadm.conf, and mount configuration, with the exact lines to add shown for the user to apply.

### ZFS Manager

Own pool, vdev, dataset, and snapshot actions. Show health, scan state, errors, capacity, GUIDs, ashift where observable, inherited versus local properties, and mountpoints. C opens the pool builder, S scrub review, D datasets, and P properties. Every operation in appendix B is reachable from here.

Whole disks can go directly to ZFS. Explain that OpenZFS will partition them. Reject duplicate parents and boot, MD, LVM, or foreign members. Never route a pool member through mkfs or stack a pool on the cache array.

Show the ordered topology, stable paths, raw bytes, parity count, approximate space with an overhead caveat, the sector-derived ashift proposal, mount behavior, and feature compatibility. Run `zpool create -n` as an additional preflight and compare its topology with the plan. The unprivileged form previews the shape only and does not examine the disks, so the preflight that counts runs in the executor (E-13). Fail closed on mismatch.

Keep the pool root unmounted with mountpoint=none, then explicitly create a dataset with a reviewed mountpoint. On Proxmox VE that child dataset, never the pool root, is what gets registered as guest storage (section 16). Start with compression=lz4 and leave dedup off. Verify pool GUID, vdev shape, leaves, health, and actual properties.

Block an import when the pool may be active elsewhere, ownership is ambiguous, encryption keys are unavailable, or features are unsupported. Name the unsupported feature. Never import with automatic mounts. A pool listed as protected in the configuration, such as the production vault, allows no mutation by default.

**Pool portability.** Ask once, in plain words, which hosts must be able to open this pool. Because both 22.04 and 24.04 are in use, the default answer sets `compatibility=openzfs-2.1-linux`, so either machine can import it. The alternative is "this host's newest features". See E-15 for what happens without it. For a RAIDZ layout, say what the portable answer costs: RAIDZ expansion stays off, even on a host whose ZFS supports it (E-26). `zpool upgrade` is a one-way operation and its review repeats this question.

## 5. Layouts

### The model

A layout is a small typed tree, not a level number. The same composer serves both tabs.

```rust
pub enum MdNode { Member(MemberId), Array(Box<MdArraySpec>) }

pub enum MdLevel { Linear, Raid0, Raid1, Raid4, Raid5, Raid6, Raid10(Raid10Layout) }

pub enum Vdev {
    Disk(DiskId),
    Mirror(Vec<DiskId>),
    Raidz { parity: Parity, disks: Vec<DiskId> },      // Parity::{One, Two, Three}
    Draid { parity: Parity, data: u8, spares: u8, disks: Vec<DiskId> },
}

pub struct PoolSpec {
    pub data: Vec<Vdev>,        // two or more entries means striped
    pub special: Vec<Vdev>,
    pub dedup: Vec<Vdev>,
    pub logs: Vec<Vdev>,
    pub cache: Vec<DiskId>,
    pub spares: Vec<DiskId>,
    pub portability: Portability,
    // name, ashift, and root properties omitted here
}
```

A nested MD array has exactly two layers: an outer array whose slots are inner arrays, called legs. Deeper nesting is rejected.

### What can be built

**Linux MD.** Linear, RAID 0, 1, 4, 5, 6, and native RAID 10 with near, far, or offset layout and two or more copies. Native RAID 10 accepts odd member counts. Nested recipes are RAID 1+0, 0+1, 50, and 60, and any other legal two-layer pair can be composed by hand. Options include spares, write-intent bitmap, partial parity log for RAID 5, write journal for RAID 4/5/6, and write-mostly members for RAID 1.

**OpenZFS.** Single disk, stripe, two-way or wider mirror, stripe of mirrors, RAIDZ1, RAIDZ2, RAIDZ3, stripes of any RAIDZ level, and dRAID1/2/3 with distributed spares. Support classes are log, cache, special, dedup, and hot spare.

Neither mdadm nor the kernel has a level called 50 or 60. Dockhand presents them as one array because that is how a person thinks of them, and shows the legs because that is what is on the disks.

### The layout picker

L opens a table of every layout for the checked disks, legal or not. Each row shows usable space, guaranteed failures survived, best-case failures survived, how a failed disk is rebuilt, and whether the layout can grow later. Illegal rows stay visible with the reason, such as "RAID 60 needs 8 disks, 6 checked". This is the screen that answers "can I do that here?" without a search engine.

Always show the two survival numbers separately. RAID 50 across two legs survives one failure for certain, and two only if they land in different legs. Calling that "up to 2" on its own is misleading.

Appendix D holds the reference table for eight equal disks. It doubles as the test vector for the capacity planner.

### Rules for composites

1. **Order of construction.** Create and verify each leg, then create the outer array from the verified legs. Resolve each leg through its UUID to a kernel node (E-4).
2. **Order of teardown.** Stop the outer array first, then the legs. The kernel refuses the reverse (E-5).
3. **Assembly.** Assemble the legs, then look for the outer array before trying to assemble it. udev may already have done so, in which case mdadm reports the legs as busy and exits 2. An array already present with the expected UUID and members is success (E-6).
4. **Outer chunk.** Default to one full data stripe of a leg: inner chunk × data members per leg. For two three-disk RAID 5 legs with 64 KiB chunks, that is 128 KiB. Odd widths such as 192 KiB are covered by E-8.
5. **Stale signatures inside a leg.** A freshly built leg can expose an old superblock left by an earlier nested array. Probe every leg after creating it. If something is found, stop and offer `fs.clear_signature` on that leg (E-9). On a host with udev running, the leg will already have been claimed by an inactive array, which must be stopped first (E-28).
6. **Health is computed from the leaves.** The outer RAID 0 reports clean, and `mdadm --detail --test` exits 0, even when a leg has failed and reads return I/O errors. Composite health is the worst consequence of any leg, and is never read from the outer array (E-10).
7. **Failure domains.** When legs have a choice, prefer spreading each leg across controllers or enclosures. Show which shared component would take out a leg.
8. **Growth.** Show before creation what can grow later. A nested outer RAID 0 grows by adding a leg. A pool grows by adding a vdev.

### Rules for pools

ZFS refuses some mismatched layouts, but not all. It accepted a mirror striped with a RAIDZ1, and a three-disk RAIDZ1 striped with a four-disk RAIDZ1, without asking for `-f` (E-11). The planner therefore makes its own uniformity check and requires every data vdev to share type, width, and parity. A deliberate exception is a separate acknowledgement on the review page.

A special or dedup vdev must have at least the redundancy of the data vdevs, because losing it loses the pool. ZFS adds a vdev permanently when the pool contains RAIDZ, so `zpool add` is classed as one-way and previewed with `-n`.

RAIDZ expansion needs ZFS 2.3 in both tools and module. On both LTS releases the attach is refused (E-12). It also needs the pool feature to be enabled, which the portable feature set leaves off (E-26). Show the actual reason, "needs OpenZFS 2.3" with the version found, or "turned off to keep this pool portable", and not an error after the fact.

## 6. When a tool is missing

The goal is simple: a person who lacks mdadm or ZFS should see one command that will work on their machine, know why Dockhand believes it, and lose nothing they typed.

### Know the host first

Three facts are established once at startup and shape every remedy.

```rust
pub struct Host { pub product: Product, pub kernel: KernelOrigin, pub elevation: Elevation }

pub enum Product { Ubuntu(Version), Debian(Version), ProxmoxVe(Version), Other(String) }
pub enum KernelOrigin { Ubuntu, Debian, Proxmox, Other }
pub enum Elevation { AlreadyRoot, SudoPresent, NoSudo }
```

Product and kernel are separate because they can disagree. A Proxmox host can be booted into a Debian kernel, and other Proxmox products run the Proxmox kernel without being Proxmox VE. Section 16 says how Proxmox VE is recognized.

### Diagnose in layers

"Not installed" is several different problems. Check them in this order and stop at the first failure, because the remedy differs for each.

1. **Environment.** Detect containers and WSL. A container shares the host's kernel, so installing a package inside it cannot supply a kernel module. Say so and stop.
2. **Tool.** Look in the usual absolute paths (/usr/sbin, /sbin, /usr/bin, /bin, and /run/current-system/sw/bin), not only in PATH. On Debian-family systems the sbin directories are often absent from an ordinary user's PATH.
3. **Kernel module.** Look for /sys/module/zfs or, for MD, the needed personality in /proc/mdstat. If it is not loaded, ask `modinfo` whether it exists for the running kernel. Loadable and absent are different answers.
4. **Version pair.** For ZFS, compare tools and module. Record both.
5. **Access.** Distinguish "needs root" from "missing". An ordinary user gets "must be super-user" from `mdadm --detail` even when everything is installed (E-14).

The result is one of these states:

```rust
pub enum ProviderState {
    Ready { tool: Version, module: Option<Version> },
    ToolMissing { module: ModuleState },
    ModuleNotLoaded,                       // on disk, not loaded
    ModuleAbsent { kernel: String },       // no module for the running kernel
    VersionSkew { tool: Version, module: Version },
    EnvironmentBlocked { reason: String }, // container, WSL
    Unknown { evidence: Vec<ProbeResult> },
}
```

**The trap to design for.** On 26.04 the ZFS module lives in its own package. With only the tools installed, ZFS itself advises running `modprobe zfs`, which cannot work because the module is not on the disk (E-16). Dockhand must not repeat that advice. The 24.04 HWE kernel uses the same split packaging, so this can happen on an LTS host.

**Version skew is a notice, not a blocker.** Both LTS HWE kernels ship a newer module than the tools (section 2). E-17 records how that pair behaved. Show both versions in the provider panel, and rely on `lab_verified` to decide which operations are live.

### Identify the package manager that owns the system

A binary in PATH is weak evidence. Ubuntu's own repositories contain dnf, zypper, and pacman, so any of them can exist on an apt system (E-1). `/etc/os-release` alone is weak in the other direction, because derivatives invent new IDs.

Ask each manager's installed-package database who owns the os-release file itself. The one that answers is the one that manages this system. The queries are read-only, fast, and need no root.

| Manager | Ownership query | Status |
|---|---|---|
| apt | `dpkg-query -S /usr/lib/os-release` | captured on 24.04 |
| rpm family | `rpm -qf /usr/lib/os-release` | not captured |
| pacman | `pacman -Qo /usr/lib/os-release` | not captured |
| apk | `apk info --who-owns /etc/os-release` | not captured |
| xbps | `xbps-query -o /usr/lib/os-release` | not captured |

Exactly one owner selects the adapter. None or several means `Unknown`, and the remedy is documentation. Check for NixOS and for /run/ostree-booted first, because both change what "install" means. Use PRETTY_NAME only for display.

### Verify the command, and be honest about how far

The guidance carries a grade, and the wording is tied to the grade (DH-6).

Ask for the dry run as an unprivileged user, even when Dockhand was started as root. As root, the same dry run writes to apt's cache or log files (E-23), which would break the promise that inspection changes nothing.

| Grade | What Dockhand actually did | What the screen may say |
|---|---|---|
| `Simulated` | The package manager resolved this exact install as a dry run, just now | "Checked: apt can install this now" |
| `Indexed` | The package is in the local index, but no dry run was possible | "Found in your package index" |
| `IndexMissing` | The local index is empty | "Your package index is empty. Refresh it first" |
| `NotOffered` | The index is populated and does not have it | "Your enabled repositories do not offer this", then the repository remedy |
| `Documented` | Nothing was checked on this host | "From the distribution's documentation, not checked here" |

On apt, `apt-get -s install mdadm` performs the full resolution as an ordinary user, takes no lock, and prints the version, the repository, and every extra package (E-2). That is much stronger than `apt-cache show`, which proves only that a record exists. An empty index and an unknown package give the same "not found" and the same exit code 100 (E-2), so Dockhand must look at the index itself to tell them apart: are there any package lists, and how old are they?

Rules for the probe and the displayed command:

- Never touch the network. Cached data only, closed stdin, C locale, two-second deadline. A timeout yields `Documented`, never a guess.
- Show only the next verified step. With an empty index, show `apt update` alone. After the user refreshes and presses R, Dockhand re-checks and shows a verified install command. Do not chain an unverified install onto the refresh.
- Do not add `-y` or `--noconfirm`. The user should see what their package manager proposes.
- If the lists are older than seven days, keep the verified command but suggest a refresh first, because the indexed version may have left the mirror.
- If the dry run would remove packages, say so prominently and list them.
- After a refresh, judge the index by what it now contains, not by whether the refresh reported an error. One unreachable repository does not spoil the others.
- Dockhand never runs the install, never invokes sudo, and never edits repositories. It shows the command and re-checks.

### Sudo is added at display time

A remedy stores the bare command and whether it needs root. The screen decides how to show it (DH-15):

| Situation | What the user sees |
|---|---|
| Dockhand was started as root | `apt install mdadm` |
| Ordinary user, sudo is installed | `sudo apt install mdadm` |
| Ordinary user, no sudo | "Run this as root:" followed by `apt install mdadm` |

The identity that counts is the one that started Dockhand, recorded before any privilege is dropped. Finding sudo does not prove that this user may use it, so the screen does not claim so. No `Remedy`, catalog entry, test, or document table contains the word sudo inside a command.

### The screens

Missing mdadm on 24.04, with a RAID 0 draft in progress. An ordinary user started Dockhand and sudo is installed, so the prefix is shown:

```
┌─ MDADM Manager / missing tool ─────────────────────────────────────────┐
│                                                                        │
│  mdadm is not installed on this host                                   │
│                                                                        │
│  Host       Ubuntu 24.04.5 LTS, managed by apt                         │
│  Kernel     6.8.0-163-generic has RAID 0, 1, 10, and 4/5/6             │
│             linear is not in this kernel                               │
│  Package    mdadm 4.3-1ubuntu2.1 from noble-updates                    │
│  Checked    apt can install this now: 13 new packages, 0 removed       │
│                                                                        │
│  Run this in another terminal:                                         │
│                                                                        │
│  sudo apt install mdadm                                                │
│                                                                        │
│  Kept in draft    cache  •  RAID 0  •  3 members                       │
│                                                                        │
│  [ C  Copy command ]    R  Check again    D  Details    Esc  Back      │
└────────────────────────────────────────────────────────────────────────┘
```

ZFS tools present, but no module for the running kernel. Dockhand was started as root, so there is no prefix:

```
┌─ ZFS Manager / missing kernel module ──────────────────────────────────┐
│                                                                        │
│  The ZFS tools are installed, but this kernel has no ZFS module        │
│                                                                        │
│  Tools      zfsutils-linux 2.2.2                                       │
│  Kernel     7.0.0-56-generic, no zfs module on disk                    │
│  Note       modprobe zfs will not help until the module is installed   │
│  Package    linux-main-modules-zfs-7.0.0-56-generic                    │
│  Checked    apt can install this now: 1 new package, 0 removed         │
│                                                                        │
│  Run this in another terminal:                                         │
│                                                                        │
│  apt install linux-main-modules-zfs-7.0.0-56-generic                   │
│                                                                        │
│  [ C  Copy command ]    R  Check again    D  Details    Esc  Back      │
└────────────────────────────────────────────────────────────────────────┘
```

The command sits alone on its line so it can be selected with a mouse. C copies through OSC 52 and says "sent to clipboard" rather than "copied", because terminals may ignore the request. Details lists each probe, its exit status, and its age. After a successful re-check, return the user to the exact field they left, using the same return stack as any other handoff.

### Remedies for ZFS on Ubuntu

| Found | Remedy |
|---|---|
| Module available, tools missing | `apt install zfsutils-linux` |
| Tools present, module on disk but not loaded | `modprobe zfs` |
| Module absent, `linux-main-modules-zfs-` plus the kernel release is indexed | Install that exact package |
| Module absent, no such package | Check that `linux-modules-` plus the kernel release is installed |
| Module absent on a custom or mainline kernel | Offer the stock Ubuntu kernel first, then zfs-dkms with its caveats |

Both mdadm and zfsutils-linux come from Ubuntu's main component. The kernel module comes with the stock kernel. No DKMS build is needed on a stock LTS host. Proxmox VE has its own table in section 16, and zfs-dkms is never suggested there.

### Other distributions

Appendix C holds the adapter table. These adapters ship as `Documented` until someone captures real output. Three cases have their own remedy shape:

- **Repository needed.** Debian keeps ZFS in contrib. Fedora and RHEL need the OpenZFS release package. Arch has no official ZFS package. Present the reason and the official OpenZFS page. Do not present a multi-line recipe that adds a third-party repository as if it were a verified command.
- **Declarative.** On NixOS, show the configuration lines to add.
- **Reboot needed.** On ostree systems, say that the change takes effect in the next boot.

For any out-of-tree module, compare the running kernel with the highest kernel that the packaged OpenZFS release supports. A kernel newer than the release supports is a common reason for a failed DKMS build. If Secure Boot is on, say that a locally built module must be signed with an enrolled key before it will load.

### The remedy type

Handoffs, missing tools, and MCP all return the same type. The tag is always explicit and is never inferred from the shape of a string.

```rust
pub enum Remedy {
    GoTo { manager: Manager, predicate: Predicate, targets: Vec<StableId> },
    RunCommand { argv: Vec<String>, privilege: Privilege, grade: Grade, evidence: Evidence },
    EditConfig { file: String, lines: Vec<String>, then: String },
    ReadDocs { url: &'static str, because: String },
    Reboot { because: String },
    NoneAvailable { because: String },
}
```

`argv` never contains sudo. `Privilege` is `Root` or `AnyUser`, and the renderer combines it with `Elevation`. `RunCommand` is display data. No code path passes it to a process launcher, and T-33 enforces that.

## 7. Handoffs and state

Use a single inventory graph and four independent drafts. Model storage dependencies explicitly. A physical disk contains partitions. A partition can back an MD slot. An MD array can back a slot of another MD array. An assembled array can hold a filesystem. A ZFS leaf belongs to a vdev and pool. Datasets have separate mount and snapshot relationships. Represent mounts, swap, device mapper, LVM, multipath, and unknown holders even when they cannot be managed. On Proxmox VE, registered storage, guest volumes, and devices passed through to guests are consumers in the same graph (section 16).

A planner returns `Ready(Plan)`, `Needs(Vec<Remedy>)`, or `Blocked(Vec<Diagnostic>)`. Needs opens a two-choice dialog: follow the remedy, or stay here. Navigation never applies an operation. Save the origin, focused field, draft ID, selected identities, required predicate, and generation. Keep a bounded return stack and refuse cycles. After each successful operation, rescan, evaluate the predicate, and offer Return. Preserve harmless text on failure or cancellation. Never transfer an approval. Resolve a planned output through its verified producing operation, never through a guessed path.

| Request | Owner and required result |
|---|---|
| Create MD on blank disks with the partition-based recipe | Partition creates and verifies all Linux RAID partitions. Return to MD with ordered candidates. |
| Create a nested array | MD creates and verifies each leg, then the outer array. One review, one approval, separate step outcomes. |
| Format pending cache | MDADM creates the array and verifies its UUID. Return to Filesystem with the actual array selected. |
| Any operation whose tool or module is missing | The section 6 remedy. Return to the same field once the provider is ready. |
| Edit a disk with an ordinary mounted child | Filesystem may separately unmount if safe. Re-evaluate all other consumers. |
| Format an MD or ZFS member | Go to the owner for inspection. No automatic dismantling or wipe. |
| Manage a dataset mount | ZFS handles the dataset directly. |
| Change a root, boot, or protected vault member | Hard block with the dependency path. No navigation loop or override. |
| Take away storage that Proxmox VE or a guest uses | Block, naming the storage and guests. The remedy is a displayed Proxmox command, then re-check. |

**Acceptance trace.** Begin with three blank lab NVMes. In MD select all three, request Linux RAID partitions, follow the dialog, review all GPTs, apply in simulation, return. Start a format draft against the pending array, enter hotcache and /srv/cache, press F, then Enter. In MD inspect all slots, press W, simulate creation, and verify. Return, confirm the preserved form, review ext4 separately, then mount separately. The final graph has exactly one mount at /srv/cache on the MD filesystem. No individual slot is formatted. The boot device and vault fingerprints are unchanged. Repeat with the second drive replaced mid-dialog: the approval must expire and the replacement must remain unselected. Repeat once more with mdadm missing at the start: the draft must survive the install and re-check. Repeat with an NVMe boot disk of the same model and size as the cache disks: it must never be selectable, including after the kernel renumbers the drives.

## 8. Operations and hazard classes

Every operation is one entry in a typed catalog. The authored list is in appendices A, B, E, and F.

```rust
pub struct Operation {
    pub id: OpId,                      // an enum, so every match is exhaustive
    pub does: &'static str,            // one plain sentence, shown in the UI
    pub hazard: Hazard,
    pub needs: Requirement,            // tool version, module version, kernel feature
    pub checks: &'static [CheckId],    // predicates that must hold just before launch
    pub verify: &'static [CheckId],    // predicates that must hold afterward
    pub status: Status,                // Planned, Simulated, LabVerified(&[Platform])
}
```

`OpId` is an enum rather than a string so that adding an operation without planning, narrating, and verifying it is a compile error. This is the Rust form of "complexity belongs in the compiler".

| Hazard | Promise |
|---|---|
| `observe` | Changes nothing. |
| `reversible` | Another catalogued operation undoes it without data loss. |
| `one_way` | Keeps data, but cannot be undone. |
| `destructive` | Discards data or metadata on the named devices. |
| `salvage` | A last resort for damaged storage, which may discard recent writes. |

The review screen names the hazard and the devices it applies to. Adding a disk to an array is destructive to that disk even though it is safe for the array, and the review says exactly that.

**Force flags are not options.** There is no generic force switch. Where a real recovery needs one, it is its own salvage operation with its own evidence. `zpool.import_foreign` shows which host last used the pool, and when. `md.assemble_forced` shows each member's event count and what would be discarded. `zpool.import_recover` runs the dry-run form first and shows how much time would be lost.

**Dockhand owns the redundancy check.** Asked to fail a second member of a degraded RAID 5, mdadm 4.3 refuses. mdadm 4.2 on 22.04 prints an error, exits 2, and the array is lost anyway (E-18). Before `md.fail`, `md.remove`, `zpool.offline`, `zpool.detach`, or any similar operation, compute the redundancy that would remain. Block the operation if the array or pool would be lost.

**Some commands cannot be stopped once started.** On ZFS 2.4.1, exporting a pool while a virtual disk on it is open does not fail. It waits in the kernel, ignores SIGKILL, and then completes later, when the disk is closed. On 2.2.2 the same command fails at once with "pool is busy" (E-25). Before `zpool.export` or `zpool.destroy`, the executor therefore checks for open volumes itself and refuses. If such a command still exceeds its deadline, the outcome is `uncertain`, the writer lock stays held, and reconciliation watches for the late completion. Never report a timeout as "nothing happened".

**Let mdadm's own refusal work.** Never pass `--run` to create. With stdin closed and `--run` absent, mdadm aborts when it finds an existing signature, which gives a second line of defense behind Dockhand's own probe (E-9). Always pass `--metadata`. For every level with redundancy, also state the consistency choice: a bitmap setting, a partial parity log, or a journal. Defaults and prompts differ between versions (E-19).

## 9. Implementation shape

Use a Cargo workspace with a single installable dockhand executable. Keep the domain independent of widgets, subprocesses, and JSON-RPC.

| Component | Responsibility | Budget, production lines |
|---|---|---|
| core | Typed IDs, graph, catalog, intents, drafts, layout planner, safety decisions, plan rendering, plan summary, reducer | 7,900 |
| linux | sysfs, udev data files, mountinfo, swaps, host identity, low-level probes | 1,700 |
| provision | Provider diagnosis, package manager adapters, grades, elevation display | 1,300 |
| providers | Partition, filesystem, MD, ZFS: inspect, build argv, parse, verify. Separate simulation implementation | 3,500 |
| proxmox | Storage and guest configuration parsers, consumer edges, registration lines | 750 |
| runtime | Live inventory assembly, the read-only command runner, the live session. Later: workers, reservations, journal | 1,300 |
| tui | One textual-rs widget, the cell grid, the nine screens. Sends keys to the reducer in core, renders what it holds | 1,500 |
| mcp | rmcp over stdio, translating typed tools to the same services | 650 |
| executor | The root half: privilege split, root reader, and the write executor, with a small, versioned, allowlisted protocol | 1,400 |
| dockhand | The single executable: mode dispatch, glue, and plain-text reports | 400 |
| xtask | The gates in section 11 | 700 |

The total is 21,100 lines, up from 18,400 as first written for 0.3 and 17,000 in 0.2. *Proposed after Phases 0 to 6, for the author's review:* core grew from 4,000 to 7,500 because the catalog is about 1,300 lines of typed data on its own, and because the reducer (four drafts, dialogs, the return stack) lives in core so that the terminal holds no state and the acceptance trace runs without a terminal; tui shrank from 3,500 to 1,500 for the same reason. provision, proxmox, and mcp each came in slightly over their first estimates. The `dockhand` row is new: the table had no place for the executable itself. The budgets exist so that any one component, with its tests, fits comfortably in a model's context. They are first estimates. Report actuals at each milestone. If a budget is wrong, change it here with a reason instead of quietly exceeding it. No source file should pass 500 lines. Core then went from 7,500 to 7,900 for the review summary (below), which is derived from the plan and the inventory and so sits beside the renderer.

Entry points are `dockhand` (live inspection only), `dockhand demo` (synthetic), `dockhand doctor` (provider diagnosis as plain text, no TUI), `dockhand catalog` (prints every operation and its status), `dockhand mcp` (stdio, read and plan), `dockhand mcp --demo`, and `dockhand tui --write` (explicit local authorization).

The ordinary TUI and MCP stay unprivileged. For live writes use a short-lived, administrator-installed, root-owned helper mode over a local authenticated channel. Require OS authorization and independent review on a controlling terminal. No privileged daemon listening on TCP, no setuid TUI, and no user-writable executable elevated by filename. The executor never trusts client-provided paths or argv. It rebuilds the plan and compares digests. If a trustworthy authorization path is unavailable, leave apply disabled.

### Starting as root

People log in to Proxmox VE as root, so this path must be safe by design and not merely discouraged. When any mode starts with user ID 0, Dockhand splits into two processes before it parses input, draws a screen, or speaks MCP (DH-16).

**The front half** runs the TUI or MCP server. It clears supplementary groups, switches permanently to an unprivileged account, sets no-new-privileges, drops every capability, and marks itself non-dumpable. The account is `dockhand` if the administrator created one, and otherwise `nobody`. It then proves the drop by trying to regain user ID 0. If that attempt succeeds, or any step fails, Dockhand exits.

**The root half** keeps root and has no user interface. It always contains the *root reader*. It contains the *write executor* only when the user asked for `--write`. The two halves talk over an inherited socket pair, never a listening socket. If either half dies, the other stops offering live data or exits.

The root reader answers a closed list of questions: read the Proxmox storage registrations, read which guests use which storage and devices, read the boot partition list, probe one inventory device for signatures, examine one MD member, and scan for importable pools. A request names an inventory identity, never a path. Answers are parsed, typed, and stripped of credentials before they cross the socket. It never opens `/etc/pve/priv`.

Two details matter on a shared terminal. The front half keeps using the terminal it inherited, because it can no longer open that terminal by name. It must also be unable to push keystrokes back to the root shell that launched it, so it blocks the TIOCSTI and TIOCLINUX terminal requests with a system-call filter. Kernels from 6.2 can disable TIOCSTI globally, but 22.04's 5.15 kernel cannot. If the filter cannot be installed, writes stay disabled.

In write mode the root half re-renders the plan itself and reads the confirmation phrase itself, while the front half is suspended. It also refuses to write if its own executable is not owned by root or is writable by anyone else.

An ordinary user gets the same program without the root half. Whatever needs root is reported as "needs root", not as missing.

### Boot and system disk protection

Protection follows what the system uses, never what kind of device it is (DH-21). Transport, size, model, and kernel name are not evidence. An NVMe boot disk can match the cache disks in every visible way, and `nvme0n1` can become `nvme1n1` after a reboot.

A whole disk is protected if any part of it backs the root filesystem, `/boot`, an EFI partition, or active swap, through any chain of partition, LVM, MD, or ZFS. It is also protected if it carries a partition named in Proxmox's boot partition list, because those partitions are not normally mounted and a search of mounts would miss them (S-12). A pool that holds the running root filesystem is protected as a whole. If the chain from the root filesystem to a physical disk cannot be followed to its end, no disk on the host is eligible for a write.

### One executable

Every mode is the same file. Prefer a fully static build, so that one artifact runs on every target without matching C libraries (DH-23). That means reading udev's data files under `/run/udev/data` directly in place of linking libudev, and using the `blkid -p` adapter in place of linking libblkid. The format of those files is udev's own and not a stable interface, so T-75 compares the reader with `udevadm info` on every target. On a mismatch, fall back to running `udevadm info`.

A test program linking textual-rs, rmcp, and gptman built fully static and started in an empty directory tree (S-17). It did not exercise the terminal or the MCP server. Phase 0 must do that before the static build is adopted. The fallback is a dynamic build made on 22.04, whose C library is the oldest of all the targets.

### Code conventions for human and LLM readers

- **Names predict behavior.** Choose the name that a small model would complete correctly. Avoid names with a strong competing meaning. Use `leg` for an inner array, `slot` for a position, `member` for a device in a slot, and `leaf` for a ZFS disk, everywhere.
- **Public functions live on types.** Free functions are private helpers.
- **Explicit enums over strings and booleans.** A yes/no parameter that a reader must look up becomes a two-variant enum.
- **No hidden wiring.** No global registries, no dependency-injection container, no macros that generate operations, no fluent builders in public APIs. The `use` line shows where a thing comes from.
- **Checks are pure.** A check reads a snapshot and returns yes or no with evidence. It never navigates, writes, or prompts.
- **Comments state why and cite a tag.** Example: `// Outer health lies when a leg has failed: E-10, DH-9.`

### Crate and backend decisions

Resolve exact packages against the target toolchain. Check license, maintenance, native headers, CI, and Linux support. Record the lockfile. The versions below were current on crates.io on December 27, 2026. textual-rs, rmcp, and gptman have been linked into one program, but not exercised (S-17).

| Area | First choice and fallback |
|---|---|
| Terminal | [textual-rs](https://docs.rs/textual-rs/latest/textual_rs/) 0.11.1, minimum Rust 1.88. Its TestApp processes events synchronously and does not run the full async loop, so prove redraw during background updates in a real pseudo-terminal as well. [rustual](https://docs.rs/rustual/latest/rustual/) 0.8.0 is the alternate if the spike fails. Use one toolkit. |
| GPT and MBR | [gptman](https://docs.rs/gptman/latest/gptman/) 3.1.1 with Linux nix support. Verify the protective MBR explicitly. [mbrman](https://docs.rs/mbrman/latest/mbrman/) for legacy inspection. |
| Inventory | std::fs and nix or rustix, reading sysfs and udev's data files directly. Normalize sysfs sizes, expressed in 512-byte units, separately from the actual logical block size. A tested [blkid -p](https://man7.org/linux/man-pages/man8/blkid.8.html) adapter for signatures. The udev crate and [libblkid-rs](https://docs.rs/libblkid-rs/latest/libblkid_rs/) 0.4.2 are the fallback, at the cost of the static build. Treat ambiguous results, permission errors, and unknown exit statuses separately. |
| Filesystems | Explicit mkfs.ext4 provider, then mkfs.xfs if available. [fatfs](https://docs.rs/fatfs/latest/fatfs/) is an optional FAT formatter. Do not infer exFAT support. |
| Linux MD | [Kernel MD sysfs](https://docs.kernel.org/admin-guide/md.html) and /proc/mdstat for unprivileged reads. [mdadm](https://man7.org/linux/man-pages/man8/mdadm.8.html) with typed arguments for lifecycle, and its `--export` output for detail. |
| OpenZFS | Explicit zpool and zfs adapters. Neither LTS release has JSON output, so the line-format parser is the primary adapter and must be excellent. The JSON adapter covers 2.3 and later, which includes Proxmox VE 9.3. |
| MCP and errors | [rmcp](https://docs.rs/rmcp/latest/rmcp/) 3.17.0 with stdio transport, Tokio, serde, serde_json, schemars, thiserror. Keep diagnostics on stderr. |

### Parsing rules learned in the lab

- `zpool list -v -H` drops the tree: mirrors and their disks share one indentation level, and the rows for special, logs, cache, and spare are padded with spaces even in tab-separated mode. Its leaf size column also differs between 2.1.5 and 2.2.2 (E-20). Build topology from the indentation of `zpool status -P`, and take numbers from `zpool list -H -p` and `zpool get -H -p`.
- Pool size counts raw bytes, including parity, for RAIDZ. Usable space comes from `zfs list`. Never put the two in one column.
- ZFS GUIDs use the full unsigned 64-bit range. Parse them as u64, and send them as strings over MCP, because many JSON clients round large integers.
- `mdadm --detail --test` exits 0 for healthy, 1 for degraded, 2 for failed, and 4 when it cannot read the array. It is meaningless for the outer layer of a nested array (E-10).

Construct commands as argument vectors with fixed root-owned executable paths, a minimal environment, C locale, closed stdin, bounded capture, timeouts, and explicit exit interpretation. No shell interpolation, arbitrary switches, downloaded commands, or auto-yes. The single exception to closed stdin is an encryption passphrase, which goes from the controlling terminal to zfs through a pipe and never enters argv, the journal, narration, or MCP. Validate names against a conservative allowlist and disallow leading dashes and reserved device keywords. Accept only inventory identities for devices. Parse output as untrusted data. Never rely on a command's exit code alone. Some tools reopen names and cannot share an exclusive file descriptor, so recheck immediately before launch, serialize local writers, require a quiescent host, and document residual races with external actors.

### Execution contract

1. **Discover generation G.** Record stable WWN or namespace ID plus serial, topology, device number, kernel disk sequence where available, geometry, partition GUIDs, signatures, mount and holder edges, MD UUIDs, and ZFS GUIDs. Device names and serial alone are insufficient. Resolve aliases. Reject ambiguous identities, unsupported shared storage, incomplete topology, and stale probes.
2. **Protect.** Cover root, boot, EFI, active swap, configured protected identities, and their backing chains, by observed use and never by device type. On Proxmox VE include registered storage, guests, and passed-through devices. Check holders and slaves in both directions, ancestors, descendants, other mounts, and visible namespaces. Refuse writes from an isolated or incomplete host view. Distinguish an expected owner relationship from a conflicting consumer. An idle verified MD array may be formatted while its own components stay locked.
3. **Plan.** Build an immutable plan with ordered operations, observed fingerprints, target IDs, expected changes, blockers, irreversible effects, and verification predicates. For GPT include sector diffs. For external tools show semantic effects, metadata regions where known, and argv. Do not invent exact byte offsets. Planning never writes to target devices.
4. **Approve.** Live review shows full current and persistent identities, sizes, prior contents, impact, and exclusions. Require typing a generated operation-specific phrase such as CREATE cache 3 plus the displayed plan suffix. Destructive and salvage operations name what is lost in the phrase. Bind authorization to plan digest, host, user, inventory preconditions, and a short expiry. Consume once. Cancel, edit, refresh with relevant changes, or expiry invalidates it.
5. **Execute.** Under a host writer lock, resolve and re-probe targets and dependencies. Take appropriate exclusive access where compatible. Fail on drift. Journal before each irreversible step and sync durable state outside the target. Execute one operation at a time. In a reviewed multi-step plan, recognize only verified expected deltas from earlier steps. A changed device invalidates the remaining work.
6. **Verify.** Sync, wait for observed kernel and udev state with a deadline, rescan, and evaluate the postconditions. Cancellation stops between safe steps. A timeout, disconnect, or crash after launch means `uncertain` until reconciliation. Never replay writes automatically. On restart show evidence and recovery guidance. GPT backups do not restore overwritten data. Never claim an atomic rollback across devices.

### Operation lifecycle

`drafted → planned → approved → running → verifying → verified`. The other terminal phases are `failed`, `uncertain`, `partial`, and `expired`. Each name is a claim about the world, not about code that ran. `verified` is entered only from `verifying`, and only when every postcondition was read back. Every transition appends one record holding phase, cause, evidence, and time. The current phase is always the fold of those records, so the journal and the screen cannot disagree.

## 10. Plans, narration, and diagnostics

### The rendered plan

The review page's step view, the journal, `plan_preview` over MCP, and golden-file tests all use one renderer. Each step has four hint lines followed by the command. The review page opens on a summary derived from the same plan, not on this listing: the listing is the exact record, and the summary is what the user is asked to approve. Apply requires every page of the summary to have been shown and every acknowledgement accepted. It no longer requires paging through every step.

```
# [Dockhand] plan 7f3a  create RAID 50 "fifty"  6 disks  generation 42
# [Dockhand] usable 4 of 6 disks, survives 1 failure for certain, 2 if in different legs

# [Dockhand] step 3 of 3  md.create  destructive: fifty-l0, fifty-l1
# [Dockhand] does: stripe across the two verified RAID 5 legs
# [Dockhand] why: chunk 128K = 64K inner chunk x 2 data disks per leg
# [Dockhand] verify: raid0, 2 slots, holders md127 and md126, size within 1%
mdadm --create /dev/md/fifty --level=0 --raid-devices=2 --chunk=128 \
      --metadata=1.2 /dev/md127 /dev/md126
```

A hint is always one line and starts with `# [Dockhand]`, so it can be found with grep. "Why" names the inputs of the calculation, not a general virtue. Each step also records which draft field produced it, so selecting a step in review highlights its origin, like a source map. The rendered plan is documentation. It is never executed as a script.

### Narration

One emitter serves everything, with the line shape used by primafacie in DiamondJS:

```
STATE: 2026-12-28T09:14:02Z - md.create - ~~~ fifty-l0 verified as md127 by UUID 3bb187c5 after 2.1 s ~~~
```

The log types are STATE, STARTING, PROGRESS, COMPLETED, WARNING, FAILURE, CRITICAL, and DEBUG. Every check decision, refusal, transition, and external command gets one line. Narration goes to the journal and, in MCP mode, to stderr only. Mask passphrases and shorten serials.

### Diagnostics

Every refusal is a `Diagnostic` with a stable code, a severity, one sentence of cause, and a remedy. Codes are an enum, documented in a generated table. Messages speak in names the user chose, not in internal IDs, and suggest a correction when one is close.

```
✖ LEG_WIDTH_MISMATCH   Leg fifty-l1 has 2 members, fifty-l0 has 3.
                       Add one more disk to fifty-l1, or choose RAID 5 across 5 disks.
✖ TOOL_MISSING         mdadm is not installed. Checked command: apt install mdadm
✖ REDUNDANCY_LOST      Failing nvme1n1p1 would lose array "scratch". It is already
                       missing one member and tolerates one. Replace the first member instead.
✖ PVE_STORAGE_ACTIVE   Pool tank backs Proxmox storage "tank-guests", used by VM 102 (running).
                       Proxmox would import it again within seconds. Disable the storage first.
```

The initial codes are STALE_INVENTORY, PROTECTED, IN_USE, AMBIGUOUS_SIGNATURE, STALE_LEG_SIGNATURE, IDENTITY_CHANGED, TOOL_MISSING, MODULE_MISSING, MODULE_NOT_LOADED, VERSION_UNSUPPORTED, NOT_LAB_VERIFIED, NEEDS_ROOT, ENVIRONMENT_BLOCKED, LAYOUT_TOO_FEW, LEG_WIDTH_MISMATCH, MIXED_VDEVS, SUPPORT_VDEV_WEAKER, REDUNDANCY_LOST, NAME_TAKEN, POOL_NOT_PORTABLE, PARTIAL, UNCERTAIN, and VERIFY_FAILED. Version 0.3 adds BOOT_DISK, VOLUME_OPEN, FEATURE_OFF_FOR_PORTABILITY, PRIVILEGE_SPLIT_FAILED, PVE_CONFIG_UNREADABLE, PVE_STORAGE_ACTIVE, PVE_GUEST_USES, PVE_OWNED_VOLUME, DEVICE_PASSED_THROUGH, and the notice MD_UNSUPPORTED_BY_PROXMOX. Implementation added INVALID_NAME and INVALID_GEOMETRY for refused names, labels, mount paths, chunk sizes, repeated parents, and mismatched sectors, which had no code of their own.

### MCP surface

Expose only inspect and propose. Use JSON Schema with closed objects, bounded arrays, and enum variants. No apply tool, prompt-based approval, arbitrary path access, raw command execution, or network transport. MCP and TUI share core code. Independent processes do not implicitly share mutable drafts. An exported proposal, if implemented, must be replanned and locally approved. Keep full serials and sensitive host paths out of default MCP summaries. On Proxmox VE, report storage names and guest numbers, never guest names, descriptions, or credentials.

| Tool | Input | Result |
|---|---|---|
| inventory_list | optional kind, cursor, limit | generation, opaque IDs, summary, capabilities, next cursor |
| storage_inspect | generation, id | relationships, usage, eligibility, reasons |
| md_list, zfs_list | optional generation | arrays or pools with state, topology, and computed health |
| provider_status | none | each provider's state, versions, and remedy with grade |
| catalog_list | optional manager, hazard | operations with hazard, requirements, and status here |
| layout_compare | generation, disk IDs | every layout with usable bytes, both survival numbers, or the reason it is illegal |
| plan_preview | generation, tagged intent with IDs and typed settings | ready with rendered plan, needs with remedies, or blocked with diagnostics |
| operation_status | operation_id | read-only journal summary or unavailable |

Example payload for plan_preview in the prepared fixture:

```json
{"generation":42,"intent":{"kind":"md_create","name":"cache","level":"raid0","members":["part-a","part-b","part-c"],"chunk_bytes":524288,"metadata":"1.2"}}
```

Expect ready with ordered slots, full_stripe_bytes 1572864, zero tolerated failures, and no write authority. With blank disks return needs, with a GoTo remedy for Partition and the predicate verified_linux_raid_partitions. With mdadm missing return needs, with a RunCommand remedy.

## 11. Gates

These run in CI and locally as `cargo xtask <name>`. Each fails closed: a gate that cannot measure is red.

**catalog-check** keeps the closed world honest. Every entry has a hazard, a requirement, and, if it changes anything, at least one verify predicate. An entry at `simulated` or above also has a fixture and a rendered-plan golden file. An `observe` entry has no plan to render, so for it the gate requires the fixture only. Every entry in appendices A, B, E, and F exists in the code, and the reverse. Every verb in the captured help output of zpool, zfs, and mdadm maps to a catalog entry or to the recorded exclusion list. That last rule is what makes "all of the features" checkable. When a new ZFS release adds a verb, the gate names it.

**hazard-check** guards dangerous flags. It lists every place that can emit `-f`, `-F`, `--force`, `--run`, `--assume-clean`, `--zero-superblock`, `destroy`, `labelclear`, or `wipefs`, and compares the list with the committed `hazard-baseline.json`. An undeclared site fails. A declared change passes but appears as a diff in review. The tripwire is visibility.

**remedy-check** runs every provider state through every adapter fixture. Every outcome must have a remedy. No `Simulated` wording may appear without captured dry-run evidence. No stored command may contain sudo, and no remedy reachable on a Proxmox host or kernel may contain zfs-dkms.

**loc-check** reports production lines against the section 9 budgets.

**doc-check** confirms that every code example, key hint, and appendix row in this document matches the program. As implemented so far it checks appendix rows, diagnostic codes, fixture stage names, and enum variants, and it stays red until key hints and the text mock-ups are covered too.

Standard checks also apply: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.

**The cold-reader test.** Once per milestone, give a local 30B-class model one rendered plan and its catalog entry, with no other context, and ask ten fixed questions, such as which disks lose data, what proves success, and what to do if step 2 times out. The target is eight correct. A miss is treated as a naming or hint defect, not as a model defect.

## 12. Tests

Fixtures are deterministic stages: blank, prepared (generation 42), array_active, formatted, mounted, vault_online, raid50_active, raid50_leg_failed, mirrors_online, mdadm_missing, zfs_tools_missing, and zfs_module_missing. The Proxmox stages are pve_lvm_boot, pve_rpool_boot, pve_rpool_mirror_degraded, pve_storage_registered, pve_passthrough, pve_config_unreadable, and pve_mdadm_missing. The variants are pve_lookalike_boot, pve_cluster_fs_down, and pve_boot_4kn. Model 3 × 2,000,398,934,016-byte NVMe namespaces with 512-byte logical and 4096-byte physical sectors, one USB boot disk, and eight synthetic HDDs. The Proxmox stages replace the USB disk with a 1,000,204,886,016-byte NVMe boot disk, using the installer's partition layout (S-11), and add a variant whose boot disk has the same model and size as the cache disks. Never map fixture IDs to real devices. Real provider output captured in the lab ships in `fixtures/`, one folder per platform, and parsers are tested against those files first.

**Layout planner**
- T-1 Appendix D reproduces exactly for eight equal disks.
- T-2 Property test over 2 to 24 disks: usable plus redundancy plus waste equals raw, and guaranteed survival never exceeds best case.
- T-3 Exhaustive failure enumeration for up to 12 disks agrees with the claimed guaranteed and best-case numbers.
- T-4 Every illegal layout gives a reason and a nearest legal alternative.
- T-5 512e and 4Kn math, alignment, overflow, overlapping extents, duplicate parents, and unequal devices.

**MD**
- T-10 The outer array of a RAID 50 is found by UUID when its /dev/md link is late or absent.
- T-11 A failed leg makes the composite FAILED although the outer array says clean.
- T-12 An outer array already assembled by udev is accepted when UUID and members match, and rejected otherwise.
- T-13 A second failure that would lose the array is blocked before mdadm is launched, on both releases.
- T-14 A stale superblock exposed inside a new leg stops the plan before the outer create.
- T-15 No create argv contains `--run`. Every create argv contains `--metadata`, and every redundant level states its consistency choice.

**Missing providers.** Expected state and remedy for each:
- T-20 mdadm missing, index present
- T-21 mdadm missing, index empty
- T-22 mdadm missing, index 30 days old
- T-23 mdadm present in sbin but not in PATH
- T-24 ZFS tools missing, module available
- T-25 ZFS tools present, module on disk but not loaded
- T-26 ZFS tools present, module absent, split module package indexed
- T-27 Tools and module versions differ, both LTS HWE pairs
- T-28 Inside a container
- T-29 dnf and pacman installed on an apt host
- T-30 Two managers claim os-release, or none does
- T-31 The dry run would remove packages
- T-32 The dry run times out
- T-33 No `Remedy` can reach a process launcher
- T-34 The draft and focused field survive a missing-tool round trip
- T-35 The same remedy renders correctly for root, for a user with sudo, and for a user without it
- T-36 The package dry run never runs as root, even when Dockhand was started as root (E-23)

**ZFS**
- T-40 Topology parsed from captured status output on 2.1.5, 2.2.2, and 2.4.1 is identical for the same pool.
- T-41 The mixed layouts of E-11 are blocked by the planner.
- T-42 A pool created with the default portability answer imports on both LTS releases.
- T-43 GUIDs above 2^63 survive parsing, storage, and MCP.
- T-44 A passphrase never appears in argv, journal, narration, or MCP output.
- T-45 An open volume blocks export and destroy before launch, on every version. If an export is launched and does not return, the outcome is uncertain, and its late completion is recognized (E-25).
- T-46 The portability question states the loss of RAIDZ expansion for RAIDZ layouts, and only for those (E-26).

**Proxmox VE**
- T-50 Proxmox VE, plain Debian, and Debian running a Proxmox kernel are told apart.
- T-51 No remedy on a Proxmox host or Proxmox kernel mentions zfs-dkms.
- T-52 mdadm missing on Proxmox VE as root gives the bare install command and the support notice.
- T-53 A refresh that fails only for pve-enterprise still leads to a verified mdadm command.
- T-54 An unreadable storage configuration blocks every write, keeps inventory usable, and explains how to start as root.
- T-55 /etc/pve existing without the cluster filesystem mounted is "unknown", never "no storage registered".
- T-56 Export, destroy, unmount, and mountpoint changes name the affected storage and guests and are blocked. Disabling the storage and stopping the guests clears the block for export and unmount. Destroy stays blocked while any guest configuration refers to the pool.
- T-57 A disk passed to a VM by path, by PCI address, or by a named PCI mapping is a consumer even when the VM is stopped and the disk looks blank.
- T-58 After pool creation, the registration line names the child dataset. A container volume created under it the way Proxmox does is mounted. Under a mountpoint=none root it is not (E-24).
- T-59 If Proxmox imports the pool first, an import with the expected GUID counts as success.
- T-60 An NVMe boot disk identical in model and size to the cache disks is never eligible, before or after renumbering.
- T-61 LVM boot, rpool boot, a boot partition that is listed but not mounted, and a 4Kn disk with no BIOS boot partition are all protected.
- T-62 Guest volumes can be inspected but not destroyed, renamed, rolled back, or snapshotted.
- T-63 On Proxmox VE the cache recommendation is a three-disk ZFS stripe, and MD shows the support notice. On Ubuntu neither appears.
- T-64 Guest names, descriptions, credentials, and keys never cross the root reader's socket or reach MCP.
- T-65 Every parser accepts the files produced by the Proxmox capture script.
- T-66 No code path runs pvesm, pvesh, qm, pct, or proxmox-boot-tool.

**Starting as root**
- T-70 The front half has no capabilities or extra groups and cannot regain user ID 0.
- T-71 The root reader rejects unknown requests, any path, and identities outside the inventory, and never opens /etc/pve/priv.
- T-72 The front half cannot inject terminal input. Without the filter, writes are disabled.
- T-73 Killing either half leaves no root process behind and never leaves a half-applied step unrecorded.
- T-74 Write mode refuses to run from an executable that is not owned by root or is writable by others.

**Packaging**
- T-75 The static build runs the real TUI in a pseudo-terminal and completes an MCP handshake on every target. Its udev reader agrees with udevadm for every block device.

**Interface.** Run Pilot tests for all nine screens, focus restoration, backtracking, nested prerequisites, mode banners, stale drafts, paging, resizing, dirty quit, and cancellation. Capture terminal buffers at 120×36 and 80×24, with plain-text output for CI diffs.

**Refusal.** Fake providers must record zero writes on preview, Enter on Cancel, MCP calls, missing permissions, busy mounts, foreign MD or ZFS labels, identity drift, namespace uncertainty, and parser errors. Assert that failure after disk two skips disk three. Inject a kernel reread failure, udev delay, subprocess timeout, interrupted journal, and duplicate approval.

**GPT.** Write only to newly created sparse regular files in a private temporary directory. No symlinks or caller-selected targets. Reopen and compare expected changed sectors, protective MBR, and both GPT copies.

**MCP.** Test initialization, tools/list, valid previews, stale requests, invalid options, and rejected write requests. Assert that stdout contains only protocol messages. Compare canonical plan output across both frontends.

**Privileged integration** uses throwaway VMs with no host disk passthrough and disposable virtual disks with explicit lab serials. Run the full suite on all four Ubuntu targets. Proxmox VE runs the same suite separately, on a host with spare disks or in a nested VM. Include reboot, reassembly, and export/import. Verify boot and protected disk fingerprints before and after. No privileged tests in ordinary `cargo test`.

## 13. Observed behavior

Everything here was observed on December 27, 2026 in disposable virtual machines with twelve 320 MiB virtual disks, on the four Ubuntu targets plus 26.04. The exception is the 24.04 package manager results (E-1, E-2, E-23), which came from an Ubuntu 24.04.5 container. Nothing in this section was observed on Proxmox VE. The captured output ships in `fixtures/`. Section 15 states the limits of this lab.

**E-1. PATH does not identify the distribution.** Ubuntu 24.04's own repositories offer dnf, zypper, and pacman as installable packages. The database query `dpkg-query -S /usr/lib/os-release` answers `base-files` for an ordinary user.

**E-2. apt can verify an install without root.** On 24.04, `apt-get -s install mdadm` succeeds as an unprivileged user and prints the exact version, repository, and all 13 packages. An unknown package and an empty index both exit 100 with "Unable to locate package". `apt-cache show` has the same ambiguity. `apt-cache policy` exits 0 even for a package that does not exist, so its exit code is useless.

**E-3. Linear comes and goes.** The kernels in 22.04 GA (5.15), 24.04 HWE, and 26.04 (both 7.0) have the linear personality. Kernel 6.8, which is 24.04 GA and 22.04 HWE, does not. Creation there fails with "RUN_ARRAY failed: Invalid argument". Probe with `modprobe -n -q linear`.

**E-4. A successful create does not mean the name exists.** On 24.04, `mdadm --create` returned 0 after printing "timeout waiting for /dev/md/fifty-l0", and the link was absent. Creating the outer array by name then failed. The arrays themselves were healthy. In a rerun one link appeared 2 seconds after exit 0. Without root, the kernel node and UUID can be read from sysfs (`/sys/block/mdN/md/uuid`) and from the udev database.

**E-5. Teardown order is enforced.** Stopping a leg while the outer array is running fails with "Cannot get exclusive access" and exit 1. Outer first, then legs, works.

**E-6. udev assembles the outer array on its own.** As soon as both legs were assembled by UUID, the outer array appeared. An explicit assemble then reported the legs "busy - skipping" and exited 2, although the array was up and mountable. Assembling the outer array before its legs exist also exits 2.

**E-7. Filesystems see through the nesting.** On a RAID 50 with a 128 KiB outer chunk and two legs, mkfs.ext4 chose stride 32 and stripe width 64 blocks, which is 128 KiB and 256 KiB. The kernel's reported optimal I/O size was 262144 bytes.

**E-8. Odd outer chunks work.** Two four-disk RAID 5 legs with 64 KiB chunks accepted a 192 KiB outer chunk on both LTS releases. mkfs.xfs derived matching stripe units.

**E-9. Closed stdin is a real safety net, and stale legs are real.** With stdin closed and no `--run`, mdadm printed "appears to contain an ext2fs file system", asked whether to continue, got no answer, and aborted with exit 1. With `--run` it went ahead. The same refusal caught an old RAID 0 superblock that surfaced inside a new RAID 6 leg, left over from an earlier nested array on the same disks.

**E-10. The outer array hides leg failure.** With one RAID 5 leg degraded, and later with that leg failed outright, `mdadm --detail --test` on the outer RAID 0 still said "clean" and exited 0. Reads from it returned Input/output error. The leg itself correctly reported degraded with exit 1, then FAILED with exit 2. The outright failure was reproduced on 22.04, since 24.04 refuses to cause it (E-18).

**E-11. ZFS accepts some lopsided pools silently.** Mirror plus RAIDZ1, and three-disk RAIDZ1 plus four-disk RAIDZ1, were created without `-f` on every version tested. Mirror plus RAIDZ2 was refused for different redundancy. So were a single disk added to a mirrored pool and an unmirrored special vdev beside mirrors.

**E-12. RAIDZ expansion needs 2.3.** On all four LTS targets, attaching a disk to a RAIDZ1 failed with "can only attach to mirrors and top-level disks" and exit 255. That includes 24.04 HWE, whose module is 2.4.1 but whose tools are 2.2.2. On 26.04 it worked and `zpool wait -t raidz_expand` tracked it.

**E-13. An unprivileged `zpool create -n` checks the shape, not the disks.** On both HWE runs, root's dry run refused two disks that held old RAID signatures. The same command as an ordinary user printed "would create" and exited 0, because it could not read the disks. Use the unprivileged form to preview topology only. The preflight that counts runs in the executor.

**E-14. What an ordinary user can read.** Works without root on both LTS releases: MD state through sysfs and udev, `zpool status`, `zpool get`, `zfs list`, and lsblk. Fails without root: `mdadm --detail`, `mdadm --examine`, `blkid -p`, and the `zpool import` scan. Unprivileged inventory therefore knows signatures only as udev last recorded them. Label those "reported by udev", not "probed". sysfs and mdadm also punctuate the same array UUID differently, so normalize to bare hexadecimal before comparing.

**E-15. A default 24.04 pool cannot be opened on 22.04.** A pool created on 24.04 GA with default features was refused by 22.04 GA because of `vdev_zaps_v2`, and a read-only import was refused as well. A pool created with `compatibility=openzfs-2.1-linux` imported normally. That compatibility file ships on both releases.

**E-16. Tools without a module give misleading advice.** On 26.04 with zfsutils-linux installed and no module package, every zpool and zfs command exited 1 and suggested `modprobe zfs`. `modinfo zfs` said "Module zfs not found". Installing `linux-main-modules-zfs-` plus the kernel release fixed it. The zfsutils-linux package does not depend on that module package. The stock kernel metapackage does.

**E-17. Mismatched tools and module worked here.** Tools 2.1.5 with module 2.2.2 (22.04 HWE), and tools 2.2.2 with module 2.4.1 (24.04 HWE), ran the full ZFS suite of about 100 commands. Apart from differences caused by leftover signatures and module preloading, every exit code matched the GA run. New features stay limited by the older of the two.

**E-18. The releases disagree at the worst moment.** A RAID 5 leg already had one failed member. Asked to fail a second, mdadm 4.3 on 24.04 answered "array will be failed", exited 1, and changed nothing. mdadm 4.2 on 22.04 printed "set device faulty failed: Device or resource busy", exited 2, and the array was FAILED.

**E-19. New versions add prompts.** mdadm 4.5 asks whether to enable a write-intent bitmap when `--bitmap` is not given. With stdin closed it proceeds without one.

**E-20. Same command, different columns.** For a mirror member, `zpool list -v -H -p` prints a size on 2.2.2 and a dash on 2.1.5. JSON output is refused on both LTS releases, with exit 2, and works on 26.04.

**E-21. Shape changes that worked.** RAID 0 from three to four members, RAID 1 from two to three, RAID 5 from three to four, and RAID 5 to RAID 6 with a backup file. In ZFS: mirror attach and detach, replace, adding a mirror vdev, removing a mirror vdev, split, checkpoint, clone and promote, and local send and receive.

**E-22. RAID 60 and RAID 1+0 work on both LTS releases.** Built on GA kernels with stdin closed and without `--run`. An eight-disk RAID 60 then lost two disks from each leg, four in total. A 40 MiB test file read back with the same checksum after the page cache was dropped.

**E-23. An apt dry run as root is not read-only.** With stock settings on 24.04, `apt-get -s install mdadm` as root wrote `pkgcache.bin` and `srcpkgcache.bin`. On 26.04, with the cache disabled, it still rewrote `/var/log/apt/eipp.log.xz`. Run as `nobody`, it wrote nothing on disk and gave the same answer.

**E-24. A container volume needs a parent with a mountpoint.** On ZFS 2.4.1, a dataset created with the exact properties Proxmox uses inherited `mountpoint none` from the pool root, and `zfs mount` failed with "no mountpoint set". Under a child dataset with a real mountpoint, the same command produced a mounted volume. A virtual disk volume worked under either.

**E-25. Exporting a pool with an open volume behaves differently by version.** On 24.04 with ZFS 2.2.2, it failed at once with "pool is busy" and exit 1. On 26.04 with ZFS 2.4.1, it entered uninterruptible sleep. SIGTERM and SIGKILL had no effect during the 40-second test, while `zpool list` from another process kept working. When the volume was closed, the export finished within two seconds, although its process had already been killed.

**E-26. The portable feature set turns off RAIDZ expansion.** On ZFS 2.4.1, a RAIDZ1 pool created with `compatibility=openzfs-2.1-linux` refused to expand: "raidz_expansion feature must be enabled".

**E-27. Proxmox's own commands undo an export and an unmount.** Run by hand on 26.04, the import and `zfs mount -a` commands from Proxmox's status loop (S-6) brought back an exported pool and remounted every unmounted dataset. A dataset with `canmount=noauto` stayed unmounted. The loop itself was not running.

**E-28. With udev running, a stale leg is claimed before mdadm can ask.** On 24.04 (kernel 6.8, mdadm 4.3) with real NVMe partitions, a new RAID 6 leg exposed the superblock of an earlier RAID 0 that had been built over a leg on the same partitions. udev's incremental assembly put the new leg into an inactive array at once. The outer create then failed with "cannot open /dev/md126: Device or resource busy" and exit 1, not with the question in E-9. `wipefs` on the leg works only after that inactive array is stopped. Zeroing the superblocks of the partitions does not prevent this, because the stale superblock is inside the leg's data area. Captured in `fixtures/ubuntu-24.04-nvme-lab/md/06-raid60-stale-leg-unhandled/` and, with the remedy, in `md/06-raid60/stale-leg.txt`.

**E-29. Destroying a pool with an offline member leaves that member looking active.** On 24.04 with ZFS 2.2.2, a RAIDZ1 pool was destroyed while one member was offline. A later `zpool create` over the same partitions, without `-f`, was refused with "is part of potentially active pool 'tank'" and exit 1, naming only that member. After a destroy with every member online, the same reuse was accepted without `-f`. `zpool labelclear -f` on the named member cleared it. Run on a device that carries no label, `labelclear -f` fails with exit 255, so the remedy must target only the device the refusal names. Captured in `fixtures/ubuntu-24.04-nvme-lab/zfs/06-striped-raidz2/create-tank.txt`.

### Corrections to the pasted drafts

The two drafts that prompted this revision were right in direction. These points were changed after checking:

- zfsutils-linux is in Ubuntu's main component on 22.04, 24.04, and 26.04, not universe.
- A zero exit from `apt-cache show` is not certainty, and a non-zero exit does not mean the cache is empty (E-2).
- Exact version equality between ZFS tools and module is not required for the pairs tested (E-17).
- Debian's documented install names both zfs-dkms and zfsutils-linux. The draft listed only the second.
- The draft's code marked rpm-ostree guidance as verified after running `rpm-ostree status`, which says nothing about the package.
- The draft's probe had no timeout, although the text called for one.

## 14. Decisions

- **DH-1** Dockhand drives the host's tools. It does not bundle, link, or build them.
- **DH-2** Ubuntu and Proxmox VE are separate gates. Ubuntu requires both LTS releases, on GA and HWE kernels. Proxmox VE 9.3 has its own `lab_verified` status. Ubuntu is worked on first, and neither blocks the other. *Revised in 0.3.*
- **DH-3** The full feature sets are in the catalog from the start, with an honest status per entry. This replaces 0.1's list of permanently deferred operations.
- **DH-4** RAID 50 and 60 are presented as one array with visible legs. Nesting stops at two layers.
- **DH-5** Dockhand displays install commands and never runs them.
- **DH-6** The wording of install guidance is bound to what was actually checked.
- **DH-7** The system's package manager is the one that owns os-release, not the first binary found in PATH.
- **DH-8** `Remedy` is the only vocabulary for "do this first".
- **DH-9** Composite health is computed from leaves.
- **DH-10** Force flags exist only inside named salvage operations.
- **DH-11** New pools default to a feature set that both LTS releases can import, on Proxmox VE too. The question states what that costs (E-26).
- **DH-12** The catalog is a Rust enum with typed entries, checked by the compiler, rather than a data file parsed at run time.
- **DH-13** Boot persistence is reported with exact lines to apply. Dockhand does not edit fstab, mdadm.conf, or the initramfs. The same holds for Proxmox storage registration.
- **DH-14** Proxmox VE is its own product, not a kind of Debian. Its kernel supplies the ZFS module, so zfs-dkms is never suggested on it.
- **DH-15** Stored commands are bare. Sudo is a display decision, made from who started Dockhand and whether sudo exists.
- **DH-16** Started as root, the interface gives up root permanently, and a separate root half keeps it.
- **DH-17** Only the root reader reads Proxmox configuration. It reads files and never asks Proxmox's own tools, because their status calls activate storage (S-7). If it cannot read them, all writes are blocked.
- **DH-18** Proxmox storage, guests, and passed-through devices are consumers. Taking storage away from them is blocked until it is safe.
- **DH-19** Dockhand displays the `pvesm add` line and does not run it.
- **DH-20** On Proxmox VE the pool root keeps mountpoint=none, and a child dataset with a real mountpoint is what gets registered.
- **DH-21** System disks are protected by observed use, never by device type, size, model, or name.
- **DH-22** On Proxmox VE the recommended cache is a three-disk ZFS stripe. MD stays available, with a plain notice that Proxmox does not support it.
- **DH-23** One executable serves every mode, built static if Phase 0 proves it.
- **DH-24** A command that cannot be interrupted is guarded before launch. A timeout is never evidence that nothing happened.

**Rejected, so they stay dead.** Probing PATH in a fixed order to identify the distribution. Treating `apt-cache show` as proof that an install will work. Chaining `update && install` as one verified command. `pacman -Sy` with a package name, which [Arch documents as an unsupported partial upgrade](https://wiki.archlinux.org/title/Partial_upgrade). Running the package manager from inside Dockhand. A generic "force" checkbox. Reading health from the outer array. A plugin system for operations. A configuration file for safety behavior. Treating Proxmox VE as Debian. Reading `pvesm status` for inventory. Recognizing the boot disk by its being a USB device. Running the interface as root because the user is root.

**Deferred.** LVM2 is next, then btrfs. Also later: send and receive over SSH, clustered MD, scheduled scrubs, notification delivery, and creating Intel or DDF firmware RAID, which is recognized and protected but not managed.

## 15. Known gaps and open decisions

**Known gaps**
- The 22.04 lab used that release's kernel, mdadm, and ZFS packages on a 24.04 base system, because its base image did not unpack in the sandbox. Its apt, udev, and mkfs behavior is therefore not yet confirmed. Run T-20 to T-34 on a stock 22.04 image first.
- The lab ran under software emulation with 320 MiB disks. Timings are not performance data, and the udev link delay may be shorter on real hardware. The rule in E-4 stands regardless.
- The full MD suite ran on the GA kernels and 26.04. On the two LTS HWE kernels, MD testing covered only a RAID 1 and a nested RAID 50. The full ZFS suite ran on all targets.
- Package manager adapters other than apt are written from documentation.
- Level and shape changes beyond those in E-21 are not lab-tested and start as `planned`.
- The Rust crates have been linked into one program, but the TUI and MCP server have not been run together (S-17).
- **Nothing about Proxmox VE has been observed on a running Proxmox host.** Every S-n fact needs confirmation there. E-24 to E-27 were observed on Ubuntu with ZFS 2.4.1, and Proxmox ships its own ZFS build.
- The Proxmox capture script has run only on Ubuntu 26.04 with an invented Proxmox configuration. Its first run on a real host is itself a test, so read its output before sharing it.
- Proxmox's documented position on MD comes from its wiki, not from its source.
- That installing zfs-dkms on Proxmox VE causes conflicts was reported but not confirmed. The packaging that was read declares no such conflict. The rule stands anyway, because the kernel already supplies the module.
- Whether sudo is absent from a fresh Proxmox VE install was reported but not confirmed. The design detects it either way.
- The privilege split, the terminal filter, and the static build are designs. Phase 0 and T-70 to T-75 must prove them.
- Clusters are out of scope for writes. On a node that belongs to a cluster, storage definitions are shared, so Dockhand treats registrations that apply to this node as local consumers and does not reason about other nodes.

**Open decisions, each with a default that work can proceed on**
1. Should whole disks be allowed as MD members, without a partition? Default: no. Partitions protect against tools that treat an unpartitioned disk as empty.
2. Should the planner allow RAID 5 or RAIDZ1 on very large disks without comment? Default: allow it, with one line about the exposure window during a rebuild.
3. Should the eight-disk vault default be one RAIDZ2 or a stripe of four mirrors? Default: no default. The layout picker opens and the user chooses.
4. Are the section 9 line budgets right? Default: use them and revisit after milestone A.
5. Should an unprivileged start on Proxmox VE be able to plan writes? Default: no. Without the storage configuration the plan could miss a consumer. It may browse, compare layouts, and see guidance.
6. Should Dockhand offer to register a cache pool as Proxmox storage? Default: ask what the pool is for. "Guest disks" shows the registration line, and "this host only" does not.

## 16. Proxmox VE

### What Dockhand adds, and what it leaves alone

Proxmox VE creates ZFS pools well and then mostly stops. Its interface lists pools, shows details, and offers create and destroy (S-9). Dockhand covers what comes after creation, and what comes before it:

- **Replacing a failed disk**, with the right slot, the right new disk, and proof that the rebuild finished.
- **Everything after pool creation:** scrub, trim, attach, add, expand, export, and recovery, plus log, cache, special, and spare devices.
- **Choosing a layout.** Every layout for the checked disks, side by side, including the ones Proxmox does not offer, such as a plain stripe or striped RAIDZ.
- **Portable pools** that an older Ubuntu host can still open.

It leaves alone what Proxmox already does well: guest snapshots, guest disks, backup, replication, and clustering. Dockhand shows guest volumes and names their owner. It does not manage them.

### Recognizing the host

Expect `/etc/os-release` to describe Debian. Proxmox VE is recognized by its installed `pve-manager` package, and its version is that package's version. The Proxmox kernel is recognized separately, by the package that owns the running kernel image. The apt adapter is still the right one, because the package database identifies apt as the owner of the system.

If the signs disagree, for example `pve-manager` is installed but `/etc/pve` is not mounted, the product is still Proxmox VE and its configuration is unreadable. Doubt always resolves toward the stricter rules.

### Remedies on Proxmox VE

| Found | Remedy |
|---|---|
| mdadm missing | `apt install mdadm`, from Debian's repository, with the support notice below |
| ZFS tools missing | `apt install zfsutils-linux` |
| ZFS module on disk but not loaded | `modprobe zfs` |
| ZFS module absent, running a non-Proxmox kernel | Reboot into the installed Proxmox kernel |
| ZFS module absent, running a Proxmox kernel | Unexpected. Show the evidence and link to the Proxmox documentation |

The Proxmox kernel package contains the ZFS module (S-2), so there is nothing to build.

A fresh host has the enterprise package repository enabled, and that repository needs a subscription (S-4). `apt update` can therefore report an error on a healthy system. Say so in one line: "The Proxmox enterprise repository needs a subscription key. mdadm comes from Debian and is not affected." Dockhand does not suggest changing repositories.

### Reading Proxmox's configuration

Storage registrations live in `/etc/pve/storage.cfg`. Guest definitions for this node live beside it. Only root and the group www-data can read them (S-5).

The root reader parses these files directly. It does not call `pvesm`, `pvesh`, `qm`, or `pct`. That is a safety rule and not a preference: asking Proxmox for storage status activates every enabled storage, which can import a pool (S-7). An inspection must not do that.

Before trusting what it reads, the root reader confirms that `/etc/pve` is the mounted cluster filesystem. When that service is down, the directory can look empty, and "empty" must not be read as "nothing registered" (T-55). A mounted filesystem without a storage file is different: Proxmox then assumes only its built-in `local` directory storage (S-16).

When the configuration cannot be read, for any reason, Dockhand shows inventory and guidance but blocks every write with PVE_CONFIG_UNREADABLE. For an ordinary user the remedy is to start Dockhand as root. The interface gives up root immediately (section 9), so this is the recommended way to run it on Proxmox VE.

### Consumers

These join the inventory graph and block writes like any other consumer:

- **Registered storage.** A `zfspool` entry uses its dataset and everything below it. A `dir` entry uses the dataset or filesystem that holds its path. `lvm` and `lvmthin` entries use their volume group. Other types are shown as unknown local consumers when they resolve to a local device.
- **Guest volumes.** VM disks are ZFS volumes and container disks are datasets, named after their guest number.
- **Disks passed to a VM by path.** The disk belongs to that VM, even though the host may see no filesystem on it.
- **Controllers passed to a VM by PCI address,** directly or through a named mapping. While the VM is stopped, the host still sees the NVMe drive, and it can look blank. It disappears when the VM starts (S-14). Resolve every PCI address to the disks behind it, and treat them as in use whether or not the VM is running.
- **Host paths mounted into containers,** and devices given to containers.

A stopped guest is still a consumer. Its disks hold its data.

### Taking storage away

Every ten seconds or so, Proxmox checks each enabled storage. If a registered pool is missing, it imports it. If nothing under the registered dataset is mounted, it runs `zfs mount -a`, which mounts every eligible dataset on the host, not only its own (S-6, E-27). A plain export or unmount would be undone within seconds.

Before export, destroy, unmount, rename, or a change of mountpoint, Dockhand lists the storage and guests affected and requires all of the following:

1. No enabled storage on this node is backed by the target. The remedy shown is `pvesm set <storage> --disable 1`. Proxmox skips disabled storage (S-6).
2. No running guest uses the target.
3. No volume on the target is open. On ZFS 2.4.1, an export would otherwise hang beyond the reach of SIGKILL (E-25).
4. For destroy only: no guest configuration refers to the target at all, whether the guest is running or not.

```
┌─ ZFS Manager / in use by Proxmox ──────────────────────────────────────┐
│                                                                        │
│  Pool tank cannot be exported yet                                      │
│                                                                        │
│  Storage    tank-guests is enabled and backed by tank/guests           │
│             Proxmox would import the pool again within seconds         │
│  Guests     VM 102      running, 1 disk open                           │
│             CT 101      stopped                                        │
│                                                                        │
│  1  Shut down VM 102 in Proxmox                                        │
│  2  Run this in another terminal:                                      │
│                                                                        │
│  pvesm set tank-guests --disable 1                                     │
│                                                                        │
│  CT 101 will not start until the pool is back and enabled again.       │
│                                                                        │
│  [ C  Copy command ]    R  Check again    D  Details    Esc  Back      │
└────────────────────────────────────────────────────────────────────────┘
```

After a completed destroy, show the matching `pvesm remove` line. After an import, show the line that enables the storage again.

Replacing, attaching, adding, scrubbing, trimming, and clearing do not take storage away. They run under the ordinary rules and mention the guests on the pool.

An import can race with Proxmox's own. A pool that is already imported with the expected GUID is success (T-59).

### Creating a pool for guests

The pool root keeps mountpoint=none, as everywhere else. Proxmox creates each container disk as a child dataset and does not set a mountpoint (S-8), so a container disk directly under that root cannot be mounted (E-24). VM disks are unaffected, which is why the mistake can stay hidden until the first container.

Dockhand therefore creates a child dataset with a real mountpoint, such as `tank/guests` at `/tank/guests`. After the pool is verified, it shows the registration line:

```
pvesm add zfspool tank-guests --pool tank/guests --content images,rootdir
```

Proxmox reads the mountpoint from the dataset when the storage is added (S-10), so the line does not repeat it. Dockhand shows this line with grade `Documented` until it has been confirmed on a real host. It never runs it.

Pools created in the Proxmox interface get no compatibility setting (S-9), so E-15 applies to them: 22.04 may not be able to open them. Say so in the pool's detail view.

### The fast cache on Proxmox VE

For three spare NVMe drives, recommend a three-disk ZFS stripe. It gives the same capacity and the same exposure as RAID 0: one failed disk loses everything. Proxmox understands it, and it needs no extra package. Require the same acknowledgement as for RAID 0.

MD remains available, with this notice on the create and review pages: "Proxmox VE does not support Linux software RAID. It will not monitor this array, and its documentation warns that some programs, including virtual machines, can make a redundant array inconsistent. Keep VM disks off redundant MD arrays." The source is Proxmox's wiki (S-15).

### The boot disk

The installer creates a BIOS boot partition, an EFI partition, and a third partition holding either LVM or the ZFS pool rpool (S-11). Disks with 4096-byte logical sectors have no BIOS boot partition, so the count of partitions proves nothing. The general rule in section 9 protects these disks, and rpool is protected as a whole by default.

Routine rpool care is still useful, so `observe` operations and scrub stay available on it. Everything else on a protected pool is blocked.

Replacing a disk in a redundant rpool is a separate operation, `pve.replace_boot_disk`, because an ordinary `zpool replace` would rebuild the data and leave the new disk unable to boot. According to Proxmox's documentation (S-13), the full procedure copies the partition table from a healthy disk, gives the copy new GUIDs, replaces the ZFS partition, and formats and initializes the new EFI partition in the same boot mode as the others. Until that operation is designed and lab-tested, Dockhand recognizes the situation, refuses the plain replace, and links to that documentation. An LVM boot disk has no equivalent, because the installer's LVM layout has no redundancy.

## 17. Read in source, not yet observed

These facts were read on December 27, 2026, first in a separate session and then checked again for this revision, except where noted. File paths are relative to repositories under github.com/proxmox at these commits: pve-manager ca3bcb0, pve-storage 3ac027f, pve-docs a253d3b, pve-installer 9868a86, pve-kernel 6e97555, pve-cluster c193036, qemu-server f3896e4, and pve-container 045dd6d. When one is confirmed on a real host, it gains an E-n entry and keeps its S-n number.

**S-1. Versions.** The kernel packaging is at 7.0.14-37, and the storage package requires zfsutils-linux 2.4.1-pve2 or later (`pve-kernel` history, `pve-storage/debian/control`). Debian's package tracker lists mdadm 4.4 for Debian 13. The Debian 13 base, glibc 2.41, and the absence of a preinstalled mdadm are as reported and not rechecked.

**S-2. The ZFS module is part of the kernel package.** The build installs `zfs.ko` and `spl.ko` into it (`pve-kernel/debian/rules`).

**S-3. sudo.** Reported as not installed by default. None of the package control files that were read depends on it, which is consistent but not proof.

**S-4. The enterprise repository is enabled by default** and needs a subscription key (`pve-docs/pve-package-repos.adoc`).

**S-5. Configuration permissions.** Files under `/etc/pve` belong to root and group www-data, with mode 0640. The `priv` directories are root-only (`pve-docs/pmxcfs.adoc`, `pve-cluster/src/pmxcfs/pmxcfs.c`).

**S-6. The status loop.** It runs on a 10-second interval and activates every enabled storage. Activating a zfspool imports the pool if it is missing, and runs `zfs mount -a` when nothing under the dataset is mounted. Disabled storage is skipped (`pve-manager/PVE/Service/pvestatd.pm`, `pve-storage/src/PVE/Storage.pm`, `pve-storage/src/PVE/Storage/ZFSPoolPlugin.pm`).

**S-7. Asking for status activates storage.** `pvesm status` uses the same function as the status loop (`pve-storage/src/PVE/API2/Storage/Status.pm`).

**S-8. Container volumes are created without a mountpoint.** Only the ACL type, extended attribute mode, and quota are set (`zfs_create_subvol` in `ZFSPoolPlugin.pm`).

**S-9. Pool creation.** The interface offers single disk, mirror, RAID10, RAIDZ1 to 3, and dRAID1 to 3. It sets ashift, 12 by default, and compression, on by default, and no compatibility property. Its other actions are reload, detail, and destroy (`pve-storage/src/PVE/API2/Disks/ZFS.pm`, `pve-manager/www/manager6/node/ZFS.js`).

**S-10. Registration reads the mountpoint from the dataset** when none is given (`on_add_hook` in `ZFSPoolPlugin.pm`).

**S-11. Installer partitions.** Partition 1 is a 1 MiB BIOS boot partition, omitted on disks with 4096-byte logical sectors. Partition 2 is an EFI partition of 1024 MiB on disks over 100 GiB, and 512 MiB otherwise. Partition 3 is LVM or ZFS (`pve-installer/Proxmox/Sys/Block.pm`).

**S-12. Boot partitions are not kept mounted** on systems that use Proxmox's boot tool. Their UUIDs are listed in `/etc/kernel/proxmox-boot-uuids` (`pve-docs/system-booting.adoc`).

**S-13. Replacing a bootable disk** needs the partition, GUID, ZFS, and boot steps described in section 16 (`pve-docs/local-zfs.adoc`).

**S-14. Passthrough.** A PCI device is bound to the VFIO driver when its VM starts. The address can be direct or come from a named mapping (`qemu-server/src/PVE/QemuServer/PCI.pm`). Container mount entries that begin with `/dev/` are devices, and other absolute paths are bind mounts (`pve-container/src/PVE/LXC/Config.pm`).

**S-15. MD is unsupported.** Proxmox's [Software RAID wiki page](https://pve.proxmox.com/wiki/Software_RAID) lists mdraid under unsupported technologies and warns about direct writes. This is a wiki page and not source.

**S-16. The built-in storage.** If no valid `local` entry exists, Proxmox supplies one at `/var/lib/vz` (`pve-storage/src/PVE/Storage/Plugin.pm`).

**S-17. Linking.** Reported from a separate session and not repeated here: textual-rs 0.11.1, rmcp 3.17.0, and gptman 3.1.1 compiled into one program on Ubuntu 24.04 with Rust 1.100. With the udev and libblkid-rs crates, it needed libudev, libblkid, and glibc 2.34 or later. Without them, it built fully static at 1.2 MB and ran in an empty directory tree.

## Appendix A. MD catalog

Hazard applies to the array unless the note says otherwise. Status starts as `planned` in code. Entries marked **lab** were exercised in the lab and have captured output.

| Operation | Hazard | Notes |
|---|---|---|
| md.list, md.detail, md.examine | observe | **lab.** Detail and examine need root |
| md.examine_bitmap, md.examine_badblocks, md.query, md.platform | observe | Firmware RAID is reported only |
| md.readiness | observe | Reboot report: initramfs, mdadm.conf, mounts |
| md.monitor_once | observe | One-shot check. The distribution's monitor service stays in charge |
| md.create | destructive | **lab.** To every member. Linear, 0, 1, 4, 5, 6, 10 |
| md.create_nested | destructive | **lab.** RAID 1+0, 0+1, 50, 60, and custom pairs. Expands to md.create steps. 1+0, 50, and 60 are lab-tested |
| md.assemble | reversible | **lab.** By UUID with named members |
| md.assemble_readonly | reversible | For inspection before trusting an array |
| md.assemble_degraded | salvage | Uses `--run`. Shows what is missing |
| md.assemble_forced | salvage | Uses `--force`. Shows event counts per member |
| md.stop | reversible | **lab.** Outer before legs |
| md.set_readonly, md.set_readwrite | reversible | |
| md.add_spare | destructive | **lab.** To the added disk only |
| md.re_add | reversible | **lab.** Uses the bitmap for a short resync |
| md.fail | reversible | **lab.** Guarded by the redundancy check, E-18 |
| md.remove | reversible | **lab.** Failed or spare members only |
| md.replace | destructive | **lab.** To the new disk only. Preferred over fail and add |
| md.set_write_mostly, md.set_failfast | reversible | Mirrors |
| md.scrub_check, md.scrub_stop | reversible | **lab.** Check only |
| md.scrub_repair | one_way | Rewrites mismatches. On RAID 1 it cannot know which copy was right |
| md.set_sync_speed | reversible | |
| md.set_bitmap | reversible | **lab.** Internal or none |
| md.set_consistency | reversible | **lab** at create. Resync or partial parity log |
| md.add_journal | destructive | **lab** at create. To the journal disk |
| md.grow_members | one_way | **lab** for 0, 1, 5 |
| md.grow_size | one_way | After replacing members with larger ones |
| md.shrink_members, md.set_array_size | destructive | Requires the filesystem to be shrunk first, and proof of it |
| md.change_level | one_way | **lab** for 5 to 6. Explicit transition table |
| md.change_chunk, md.change_layout | one_way | Backup file must live off the array |
| md.resume_reshape | one_way | After an interruption |
| md.rename | reversible | Updates name or home host at assembly |
| md.zero_superblock | destructive | **lab.** One stopped member at a time |

Requirements by option: a partial parity log is for RAID 5 only and excludes a bitmap. A write journal is for RAID 4, 5, and 6 and also excludes a bitmap. Metadata 1.2 is the default and 1.0 is offered where firmware must read the member directly. Versions 0.90 and 1.1 are recognized but never created.

**Excluded, with reasons.** `--build`, because it creates arrays without metadata. `--create --assume-clean`, because it is a hand-recovery technique whose safe use depends on facts Dockhand cannot verify. `--bitmap` to an external file. `--auto-detect` and `--incremental`, which belong to the kernel and udev. The multipath and faulty personalities. Firmware container creation.

## Appendix B. OpenZFS catalog

### Pools

| Operation | Hazard | Notes |
|---|---|---|
| zpool.list, zpool.status, zpool.get, zpool.version | observe | **lab.** No root needed |
| zpool.iostat, zpool.history, zpool.events | observe | |
| zpool.import_scan | observe | **lab.** Needs root |
| zpool.upgrade_report | observe | **lab.** Lists features, changes nothing |
| zpool.create | destructive | **lab.** To every disk. All vdev types and support classes |
| zpool.add | one_way | **lab.** Previewed with `-n`. Destructive to the added disks |
| zpool.attach | reversible | **lab.** Turns a disk into a mirror or widens one. Destructive to the added disk |
| zpool.raidz_expand | one_way | **lab** on 26.04. Uses attach. Needs 2.3 in tools and module |
| zpool.detach | reversible | **lab.** Guarded by the redundancy check |
| zpool.replace | destructive | **lab.** To the new disk only |
| zpool.offline, zpool.online | reversible | **lab.** Offline is guarded |
| zpool.clear, zpool.reopen | reversible | Show the errors before clearing them |
| zpool.remove | one_way | **lab** for a mirror vdev. Previewed with `-n`. Not for pools with top-level RAIDZ |
| zpool.split | one_way | **lab.** Makes a second pool from one side of every mirror |
| zpool.checkpoint, zpool.checkpoint_discard | reversible, one_way | **lab** |
| zpool.scrub, zpool.scrub_pause, zpool.scrub_stop | reversible | **lab** for start and pause |
| zpool.resilver | reversible | Restarts a deferred resilver |
| zpool.trim, zpool.initialize | reversible | **lab.** Start, suspend, cancel. Initialize writes only free space |
| zpool.set | reversible | Allowlisted properties only |
| zpool.upgrade | one_way | Repeats the portability question |
| zpool.reguid | one_way | |
| zpool.sync, zpool.wait, zpool.prefetch | reversible | **lab** for wait, which tracks progress. Prefetch needs 2.3 |
| zpool.ddtprune | one_way | Needs 2.3 |
| zpool.export | reversible | **lab.** Refused while a volume is open, E-25 |
| zpool.import | reversible | **lab.** By GUID, without mounting |
| zpool.import_readonly | reversible | |
| zpool.import_foreign | salvage | Uses `-f`. Shows the last host and time |
| zpool.import_missing_log | salvage | Uses `-m`. Recent synchronous writes are lost |
| zpool.import_recover | salvage | Uses `-F`, always after its dry run |
| zpool.import_rewind | destructive | To a checkpoint. Everything after it is lost |
| zpool.import_destroyed | salvage | **lab** for discovery |
| zpool.destroy | destructive | **lab.** Lists datasets, snapshots, and mounts first |
| zpool.labelclear | destructive | **lab.** One device, never a member of an importable pool without destroy |

### Datasets

| Operation | Hazard | Notes |
|---|---|---|
| zfs.list, zfs.get, zfs.version, zfs.wait | observe | **lab** for list, get, version |
| zfs.userspace, zfs.groupspace, zfs.projectspace, zfs.holds, zfs.diff | observe | |
| zfs.create, zfs.create_volume | reversible | **lab** for filesystems, including encrypted |
| zfs.set, zfs.inherit | reversible | Allowlisted. Shows local and inherited source |
| zfs.rename | reversible | |
| zfs.mount, zfs.unmount, zfs.share, zfs.unshare | reversible | |
| zfs.snapshot, zfs.bookmark, zfs.hold, zfs.release | reversible | **lab** |
| zfs.clone, zfs.promote | reversible | **lab** |
| zfs.rollback | destructive | **lab.** Lists newer snapshots and data that would be lost |
| zfs.send, zfs.receive | reversible | **lab,** local pool to local pool. Includes resume and abort |
| zfs.redact | reversible | |
| zfs.load_key, zfs.unload_key, zfs.change_key | reversible | Passphrases by pipe only |
| zfs.allow, zfs.unallow | reversible | |
| zfs.project | reversible | |
| zfs.upgrade | one_way | |
| zfs.rewrite | one_way | Needs 2.4. Snapshots keep the old blocks |
| zfs.destroy | destructive | **lab.** Previewed with `-n -v`. Recursion lists every victim |

**Excluded, with reasons.** `zfs program`, because it runs arbitrary scripts inside the pool. `zfs zone` and `zfs unzone`, which belong to container managers. `zpool create -f` and `zpool add -f` as generic switches.

## Appendix C. Install guidance by distribution

Commands are shown bare. Section 6 decides when to add sudo. Only the Ubuntu rows were checked on real systems. The rest come from documentation, so they start at grade `Documented`. Capture real output, including exit codes for a present package, an absent package, and an empty index, before raising the grade.

| System | mdadm | ZFS | Candidate unprivileged probe |
|---|---|---|---|
| Ubuntu 22.04, 24.04 | `apt install mdadm` | `apt install zfsutils-linux` | `apt-get -s install`, captured on 24.04 |
| Proxmox VE 9.3 | `apt install mdadm`, with the support notice | already in the Proxmox kernel, see section 16. Never zfs-dkms | `apt-get -s install`, not captured |
| Debian, with a Debian kernel | `apt install mdadm` | contrib, then headers, zfs-dkms, and zfsutils-linux | `apt-get -s install` |
| Fedora | `dnf install mdadm` | OpenZFS release package, then kernel-devel and zfs | `dnf -C` query |
| RHEL, Rocky, Alma | `dnf install mdadm` | OpenZFS release package, kABI-tracking kmod preferred | `dnf -C` query |
| Arch family | `pacman -Syu mdadm` | not in official repositories | `pacman -Si` |
| openSUSE | `zypper install mdadm` | documentation link | `zypper --no-refresh` search |
| Alpine | `apk add mdadm` | documentation link | `apk policy` |
| Void | `xbps-install -S mdadm` | documentation link | `xbps-query -R` |
| Gentoo | `emerge --ask sys-fs/mdadm` | `emerge --ask sys-fs/zfs` | none, show as documented |
| NixOS | `boot.swraid.enable = true;` | `boot.supportedFilesystems = [ "zfs" ];` plus `networking.hostId` | none, configuration lines |
| Fedora ostree | `rpm-ostree install mdadm`, then reboot | documentation link | none, show as documented |

Notes for whoever writes these adapters:

- dnf keeps a separate metadata cache per user. The cache-only switch is documented to let an ordinary user read the system cache in dnf 4. Confirm the behavior on dnf 5, which defaults to a per-user cache directory.
- zypper defines exit code 104 for "capability not found". Confirm which subcommands return it.
- `apk info` can describe both installed and available packages, so a zero exit does not say which. Parse `apk policy` instead.
- Official ZFS pages: [Debian](https://openzfs.github.io/openzfs-docs/Getting%20Started/Debian/index.html), [Fedora](https://openzfs.github.io/openzfs-docs/Getting%20Started/Fedora/index.html), [RHEL family](https://openzfs.github.io/openzfs-docs/Getting%20Started/RHEL-based%20distro/index.html), [NixOS](https://openzfs.github.io/openzfs-docs/Getting%20Started/NixOS/index.html), and [all others](https://openzfs.github.io/openzfs-docs/Getting%20Started/index.html).

## Appendix D. Layout reference, eight equal disks

Usable space is in disks, before metadata and ZFS overhead. The survival numbers were computed by enumerating every combination of failed disks.

| Layout | Usable | Survives for certain | Best case |
|---|---|---|---|
| RAID 0, or ZFS stripe | 8 | 0 | 0 |
| RAID 10 near 2, RAID 1+0, or four mirrors | 4 | 1 | 4 |
| RAID 10 far 2 or offset 2 | 4 | 1 | 4 |
| RAID 5, or RAIDZ1 | 7 | 1 | 1 |
| RAID 6, or RAIDZ2 | 6 | 2 | 2 |
| RAIDZ3 | 5 | 3 | 3 |
| RAID 50 as 2 × 4, or two RAIDZ1 | 6 | 1 | 2 |
| RAID 60 as 2 × 4, or two RAIDZ2 | 4 | 2 | 4 |
| dRAID2, 4 data, 1 distributed spare | about 4.7 | 2 | 2 before the spare is rebuilt |
| Eight-way mirror | 1 | 7 | 7 |

Planner minimums are 2 disks for RAID 0 and mirrors, 3 for RAID 4, RAID 5, and RAIDZ1, 4 for RAID 6 and RAIDZ2, 5 for RAIDZ3, 6 for RAID 50, and 8 for RAID 60. ZFS itself accepts one disk fewer for each RAIDZ level. The planner does not offer that, because a mirror with the same redundancy is the better choice.

## Appendix E. Partition and filesystem catalog

| Operation | Hazard | Notes |
|---|---|---|
| gpt.inspect, fs.inspect, fs.probe | observe | A direct signature probe needs root, E-14 |
| gpt.initialize | destructive | Blank disks only |
| gpt.add_partition | one_way | Into verified free space. Existing partitions are never moved or removed |
| gpt.clone_layout | destructive | Onto blank disks, with new GUIDs and a separate outcome per disk |
| fs.format_ext4, fs.format_xfs | destructive | Empty partitions or an assembled idle array. **lab** on nested arrays |
| fs.mount, fs.unmount | reversible | Session only. Never lazy or forced |
| fs.clear_signature | destructive | One device, one signature type, one offset |

## Appendix F. Proxmox VE catalog

| Operation | Hazard | Notes |
|---|---|---|
| pve.list_storage | observe | Registered storage and what backs it. Needs the root reader |
| pve.list_consumers | observe | Guests, passed-through devices, replication jobs |
| pve.boot_report | observe | Boot disks, boot partitions, and any listed partition that no longer exists |
| pve.show_registration | observe | Prints the `pvesm add` line. Never runs it |
| pve.replace_boot_disk | destructive | To the new disk only. For a redundant rpool. Stays `planned` until designed and lab-tested, see section 16 |
