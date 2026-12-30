# Captured provider output

Real output from disposable VMs, December 27 and 28, 2026. The 24.04 files in `apt/` came from an Ubuntu 24.04.5 container instead. Each command appears as `$ command`, then its combined stdout and stderr, then `[exit N]`. Lines containing "calling ioctl to re-read" (cleanup noise from wipefs) were removed. Nothing else was edited.

Device identities are virtual disks with serials LAB-01 to LAB-12. UUIDs and GUIDs are throwaway.

Read these with care:

- **ubuntu-24.04-ga/storage.log**: the RAID 50 section failed because `/dev/md` links were late (spec E-4). Keep it as the fixture for that failure. `raid50-rerun.log` waits for the link and succeeds.
- **ubuntu-22.04-ga/storage.log**: the RAID 60 outer create was refused because of a stale superblock inside a leg (E-9). The clean RAID 60 and RAID 1+0 runs are in `raid60.log` for both LTS releases. The 26.04 log has the same refusal.
- **ubuntu-*-hwe**: root's `zpool create -n` was refused because of old RAID signatures from the preceding test, while the unprivileged form passed (E-13).
- **ubuntu-24.04-ga/storage.log**: the second mixed-width pool was refused only because the previous pool was still using the disks. The clean result is in `raid50-rerun.log` (E-11).
- **ubuntu-22.04-***: that release's kernel, mdadm, and ZFS packages on a 24.04 base system. See spec section 15.
- **help/**: input for `catalog-check`. **apt/**: captured as an ordinary user on 24.04, except the `-as-root` files.
- **apt/ubuntu-24.04-dry-run-as-root.log**: the same dry run as nobody and then as root (E-23). The two `-o` options restore Ubuntu's stock cache settings, which the container had turned off.
- **apt/ubuntu-26.04-dry-run-as-root.log**: files newer than a marker made just before an early version of the capture script ran apt as root. This is an excerpt. The rest of that run timed out.
- **zfs-2.4-proxmox-commands/**: ZFS commands copied from Proxmox source and run by hand on Ubuntu 26.04, plus the 24.04 comparison for exporting a pool with an open volume (E-24 to E-27).

## The Proxmox stand-in is not Proxmox

`ubuntu-24.04-nvme-lab/` was captured on a real Ubuntu 24.04 host with three 2 TB NVMe drives (kernel 6.8.0-163, mdadm 4.3, ZFS 2.2.2). Host name, user name, and serials are masked. `md/` is the output of `lab/nvme-md.sh` and `zfs/` of `lab/nvme-zfs.sh`. Each step folder holds what the tools said and `dockhand inventory` run as an ordinary user at that moment.

- `md/06-raid60-stale-leg-unhandled/` is the failure described in E-28; `md/06-raid60/stale-leg.txt` shows the remedy.
- `md/00` to `md/02` hold `dockhand-inventory.txt` files that predate the fuller inventory text. `md/02-cache-raid0/mounted/dockhand-inventory-after-fix.txt` is the same array with the current output. The same is true of `zfs/00` to `zfs/02`.
- `zfs/06-striped-raidz2/create-tank.txt` is the refusal described in E-29.
- `zfs/doctor-before-install.txt` and `doctor-after-install.txt` are `dockhand doctor` on that host before and after `zfsutils-linux` was installed.
- The ZFS datasets are mounted under `/mnt/dockhand-lab`, not at the paths the golden plans show, so the lab left nothing at the top of the host's filesystem.

`proxmox-ve-standin/` is the output of `lab/capture-proxmox.sh` run on **Ubuntu 26.04** with an invented `/etc/pve` and a fake `pveversion`. The invented configuration contained planted secrets, to test masking. Use it to develop parsers for the capture format. It is not evidence about Proxmox VE, and it never counts toward `lab_verified`.

Real output goes in `proxmox-ve-9.3/`. See `lab/README.md` for how to produce it.

The lab scripts pass `--run` to `mdadm --create` for convenience. Dockhand must not.
