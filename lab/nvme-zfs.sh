#!/usr/bin/env bash
# ZFS lab on real NVMe drives. DESTROYS the three drives named in LAB_DISKS.
# Same guard as nvme-md.sh: whole NVMe namespaces only, nothing mounted, never
# the disk under / or /boot/efi. It creates only pools named hotcache and tank,
# refuses to start if either name already exists as someone else's pool, and
# mounts only under $LAB_MNT. It never exports a pool with an open volume (E-25).
#
# Usage: LAB_DISKS="nvme0n1 nvme1n1 nvme2n1" LAB_OUT=/path lab/nvme-zfs.sh <phase>
# Phases, in order: baseline unprivileged stripe small mirrors raidz1 raidz2 wipe
set -euo pipefail

: "${LAB_DISKS:?name the three NVMe disks, for example \"nvme0n1 nvme1n1 nvme2n1\"}"
: "${LAB_OUT:?name an output folder}"
LAB_MNT=${LAB_MNT:-/mnt/dockhand-lab}
DOCKHAND=${DOCKHAND:-target/x86_64-unknown-linux-musl/release/dockhand}
read -r -a DISKS <<<"$LAB_DISKS"
mkdir -p "$LAB_OUT"

die() { echo "REFUSED: $*" >&2; exit 2; }

guard() {
  [ "${#DISKS[@]}" -eq 3 ] || die "exactly three disks are required"
  local root_src boot_src
  root_src=$(findmnt -no SOURCE /)
  boot_src=$(findmnt -no SOURCE /boot/efi || true)
  for d in "${DISKS[@]}"; do
    [[ "$d" =~ ^nvme[0-9]+n[0-9]+$ ]] || die "$d is not a whole NVMe namespace"
    [ -b "/dev/$d" ] || die "/dev/$d is not a block device"
    [ "$(lsblk -dno TYPE "/dev/$d")" = disk ] || die "$d is not a disk"
    [ "$(lsblk -dno TRAN "/dev/$d")" = nvme ] || die "$d is not on the nvme transport"
    for src in "$root_src" "$boot_src"; do
      [ -n "$src" ] || continue
      [ "$(lsblk -no PKNAME "$src" | head -1)" != "$d" ] || die "$d backs $src"
    done
    if lsblk -nro MOUNTPOINTS "/dev/$d" | grep -q .; then die "$d has a mounted filesystem"; fi
  done
}

# by-id path that Dockhand would display: the model_serial form, not the _1 alias.
byid() {
  local d=$1 p
  for p in /dev/disk/by-id/nvme-*; do
    case "$p" in *-part*|*_1|*/nvme-nvme.*|*/nvme-eui.*) continue ;; esac
    [ "$(readlink -f "$p")" = "/dev/$d" ] && { echo "$p"; return; }
  done
  die "no by-id name for $d"
}

# cap <file> <command...>: record the command, its output, and its exit status.
cap() {
  local f="$LAB_OUT/$1"; shift
  mkdir -p "$(dirname "$f")"
  { echo "\$ $*"; "$@" </dev/null 2>&1 && echo "[exit 0]" || echo "[exit $?]"; echo; } >>"$f"
}

settle() { sudo udevadm settle --timeout=20 || true; }


observe() { # what Dockhand reads without root, and what it prints
  local t=$1
  cap "$t/zpool-status.txt" zpool status -P
  cap "$t/zpool-list.txt" zpool list -H -p -o name,size,allocated,free,health,guid
  cap "$t/zpool-list.txt" zpool list -v -H -p
  cap "$t/zpool-get.txt" zpool get -H -p ashift,compatibility
  cap "$t/zfs-list.txt" zfs list -H -p -o name,type,used,available,mountpoint,mounted
  cap "$t/lsblk.txt" lsblk -o NAME,SIZE,TYPE,FSTYPE,PARTTYPE,MOUNTPOINTS
  cap "$t/dockhand-inventory.txt" "$DOCKHAND" inventory
}

OPTS=(-o ashift=12 -o compatibility=openzfs-2.1-linux -O mountpoint=none -O compression=lz4)

# zcreate <tag> <pool> <vdev spec...>: the rendered command, no -f, no terminal.
# If ZFS refuses because of an old label, record that, clear the labels, retry once.
zcreate() {
  local t=$1 pool=$2 f; shift 2
  f="$LAB_OUT/$t/create-$pool.txt"; mkdir -p "$LAB_OUT/$t"
  cap "$t/create-$pool.txt" sudo zpool create "${OPTS[@]}" "$pool" "$@"
  if ! zpool list "$pool" >/dev/null 2>&1; then
    echo "[create refused; clearing old labels on the named devices and retrying]" >>"$f"
    local d
    for d in "$@"; do
      case "$d" in /dev/*) cap "$t/create-$pool.txt" sudo zpool labelclear -f "$d" ;; esac
    done
    cap "$t/create-$pool.txt" sudo zpool create "${OPTS[@]}" "$pool" "$@"
  fi
  zpool list "$pool" >/dev/null 2>&1 || die "pool $pool was not created"
  settle
}

dataset() { # dataset <tag> <pool> <name>: a mounted dataset under $LAB_MNT, written and read back
  local t=$1 pool=$2 name=$3 sum1 sum2
  cap "$t/dataset.txt" sudo zfs create -o "mountpoint=$LAB_MNT/$name" "$pool/$name"
  sudo sh -c "head -c 268435456 /dev/urandom > '$LAB_MNT/$name/probe.bin'"
  sum1=$(sudo sha256sum "$LAB_MNT/$name/probe.bin" | cut -d' ' -f1)
  cap "$t/dataset.txt" sudo zpool scrub -w "$pool"
  sum2=$(sudo sha256sum "$LAB_MNT/$name/probe.bin" | cut -d' ' -f1)
  echo "256 MiB written, scrubbed, read back: $([ "$sum1" = "$sum2" ] && echo identical || echo DIFFERENT)" >>"$LAB_OUT/$t/dataset.txt"
}

destroy_pools() {
  local p
  for p in hotcache tank; do
    if zpool list "$p" >/dev/null 2>&1; then sudo zpool destroy "$p"; fi
  done
  settle
}

wipe_disks() {
  destroy_pools
  local d p
  for d in "${DISKS[@]}"; do
    for p in /dev/"$d"p*; do
      [ -b "$p" ] || continue
      sudo zpool labelclear -f "$p" >/dev/null 2>&1 || true
      sudo wipefs -a "$p" >/dev/null
    done
    sudo zpool labelclear -f "/dev/$d" >/dev/null 2>&1 || true
    sudo sgdisk --zap-all "/dev/$d" >/dev/null
    sudo wipefs -a "/dev/$d" >/dev/null
  done
  sudo partprobe "${DISKS[@]/#//dev/}" || true
  settle
}

partition() { # four 4 GiB partitions per disk
  local d i first last
  for d in "${DISKS[@]}"; do
    sudo sgdisk --clear "/dev/$d" >/dev/null
    first=2048
    for i in 1 2 3 4; do
      last=$(( first + 8388608 - 1 ))
      sudo sgdisk -n "$i:$first:$last" -t "$i:BF01" "/dev/$d" >/dev/null
      first=$(( last + 1 ))
    done
    sudo partprobe "/dev/$d"
  done
  settle
}

part() { echo "$(byid "$1")-part$2"; }

guard
phase=${1:?phase}
A=${DISKS[0]} B=${DISKS[1]} C=${DISKS[2]}
sudo mkdir -p "$LAB_MNT"

case "$phase" in
baseline)
  [ -z "$(zpool list -H -o name 2>/dev/null)" ] || die "this host already has a pool; the lab expects none"
  observe 00-baseline
  ;;
unprivileged)
  # E-13: a dry run as an ordinary user does not look at the disks.
  cap 01-unprivileged/dry-run.txt zpool create -n "${OPTS[@]}" hotcache "$(byid "$A")" "$(byid "$B")" "$(byid "$C")"
  cap 01-unprivileged/dry-run.txt zpool create "${OPTS[@]}" hotcache "$(byid "$A")" "$(byid "$B")" "$(byid "$C")"
  cap 01-unprivileged/dry-run.txt zpool import
  ;;
stripe)
  t=02-cache-stripe
  zcreate $t hotcache "$(byid "$A")" "$(byid "$B")" "$(byid "$C")"
  observe $t/a-created
  dataset $t hotcache guests
  observe $t/b-dataset
  cap $t/export-import.txt sudo zpool export hotcache
  settle
  observe $t/c-exported
  cap $t/export-import.txt sudo zpool import
  cap $t/export-import.txt zpool import
  cap $t/export-import.txt sudo zpool import hotcache
  observe $t/d-imported
  destroy_pools
  observe $t/e-destroyed
  cap $t/after-destroy.txt sudo zpool import -D
  ;;
small)
  wipe_disks
  partition
  observe 03-small-partitions
  ;;
mirrors)
  t=04-stripe-of-mirrors
  zcreate $t tank mirror "$(part "$A" 1)" "$(part "$B" 1)" mirror "$(part "$C" 1)" "$(part "$A" 2)"
  dataset $t tank data
  observe $t/a-clean
  cap $t/fault.txt sudo zpool offline tank "$(part "$B" 1)"
  observe $t/b-one-offline
  cap $t/fault.txt sudo zpool offline tank "$(part "$A" 1)"
  observe $t/c-second-offline-refused
  cap $t/fault.txt sudo zpool online tank "$(part "$B" 1)"
  cap $t/fault.txt sudo zpool wait -t resilver tank
  observe $t/d-back-online
  destroy_pools
  ;;
raidz1)
  # Deliberately reuses partitions that still carry the destroyed pool's labels.
  t=05-raidz1
  zcreate $t tank raidz "$(part "$A" 1)" "$(part "$B" 1)" "$(part "$C" 1)"
  dataset $t tank data
  observe $t/a-clean
  cap $t/fault.txt sudo zpool offline tank "$(part "$C" 1)"
  observe $t/b-one-offline
  cap $t/fault.txt sudo zpool offline tank "$(part "$B" 1)"
  observe $t/c-second-offline-refused
  destroy_pools
  ;;
raidz2)
  # Two partitions of one disk share a vdev: commands and readers only.
  t=06-striped-raidz2
  zcreate $t tank raidz2 "$(part "$A" 1)" "$(part "$B" 1)" "$(part "$C" 1)" "$(part "$A" 2)" \
                  raidz2 "$(part "$B" 2)" "$(part "$C" 2)" "$(part "$A" 3)" "$(part "$B" 3)"
  dataset $t tank data
  observe $t/a-clean
  cap $t/fault.txt sudo zpool offline tank "$(part "$C" 2)"
  cap $t/fault.txt sudo zpool offline tank "$(part "$A" 3)"
  observe $t/b-two-offline-in-one-vdev
  destroy_pools
  ;;
wipe)
  wipe_disks
  sudo rmdir "$LAB_MNT" 2>/dev/null || true
  observe 99-wiped
  ;;
*) die "unknown phase $phase" ;;
esac
echo "phase $phase done"
