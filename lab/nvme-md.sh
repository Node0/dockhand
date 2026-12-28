#!/usr/bin/env bash
# MD lab on real NVMe drives. DESTROYS the three drives named in LAB_DISKS.
#
# Unlike the guest-side scripts in this folder, this one runs on a real host,
# so it names its targets explicitly and refuses everything else:
#   - each target must be a whole NVMe namespace (transport nvme, type disk)
#   - no target may back a mounted filesystem, hold a partition in use, or
#     be the disk under / or /boot
#   - nothing is ever written outside the targets and $LAB_MNT
# It never formats, sanitizes, or reflashes a drive. Every write is a GPT,
# an MD superblock, a filesystem, or file data, all undone by `wipe`.
#
# Usage: LAB_DISKS="nvme0n1 nvme1n1 nvme2n1" LAB_OUT=/path lab/nvme-md.sh <phase>
# Phases, in order: baseline full raid0 small raid5 raid50 raid60 mirrors wipe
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

observe() { # observe <tag>: everything Dockhand reads, plus what mdadm says
  local t=$1 m
  cap "$t/mdstat.txt" cat /proc/mdstat
  cap "$t/lsblk.txt" lsblk -o NAME,SIZE,TYPE,FSTYPE,PARTTYPE,MOUNTPOINTS
  cap "$t/dockhand-inventory.txt" "$DOCKHAND" inventory
  for m in /sys/block/md*; do
    [ -d "$m/md" ] || continue
    local n=${m##*/}
    cap "$t/$n.detail.txt" sudo mdadm --detail "/dev/$n"
    cap "$t/$n.detail-export.txt" sudo mdadm --detail --export "/dev/$n"
    { echo "# sysfs $n"
      for a in level raid_disks chunk_size array_state degraded sync_action metadata_version uuid component_size; do
        [ -r "$m/md/$a" ] && echo "$a=$(cat "$m/md/$a" 2>/dev/null)"
      done
      for dv in "$m"/md/dev-*; do
        [ -d "$dv" ] && echo "${dv##*/}: slot=$(cat "$dv/slot") state=$(cat "$dv/state")"
      done
      echo "size_sectors=$(cat "$m/size")"
      echo; } >>"$LAB_OUT/$t/$n.sysfs.txt"
    cap "$t/$n.udev.txt" udevadm info "/dev/$n"
  done
}

examine() { # examine <tag> <dev...>
  local t=$1; shift
  for p in "$@"; do cap "$t/examine.txt" sudo mdadm --examine --export "$p"; done
}

wait_sync() {
  local n=$1 i
  for i in $(seq 1 600); do
    [ "$(cat "/sys/block/$n/md/sync_action" 2>/dev/null || echo idle)" = idle ] && return 0
    sleep 1
  done
  echo "sync on $n did not finish in 600 s" >&2; return 1
}

# The kernel node of an array, found by UUID, never by name (E-4).
node_by_uuid() {
  local want=$1 m
  for m in /sys/block/md*; do
    [ -d "$m/md" ] || continue
    if sudo mdadm --detail --export "/dev/${m##*/}" 2>/dev/null | grep -qi "MD_UUID=$want"; then
      echo "${m##*/}"; return 0
    fi
  done
  return 1
}

# create <tag> <name> <mdadm args...>: run the rendered command with no --run and
# no terminal, record whether /dev/md/<name> existed the moment mdadm returned.
create() {
  local t=$1 name=$2; shift 2
  local f="$LAB_OUT/$t/create-$name.txt"
  mkdir -p "$LAB_OUT/$t"
  { echo "\$ mdadm --create /dev/md/$name $*"
    set +e
    sudo mdadm --create "/dev/md/$name" "$@" </dev/null 2>&1; local rc=$?
    set -e
    echo "[exit $rc]"
    if [ -e "/dev/md/$name" ]; then echo "[/dev/md/$name present at exit]"; else echo "[/dev/md/$name ABSENT at exit]"; fi
  } >>"$f"
  settle
  if [ -e "/dev/md/$name" ]; then echo "[/dev/md/$name -> $(readlink -f "/dev/md/$name") after settle]" >>"$f"
  else echo "[/dev/md/$name still absent after settle]" >>"$f"; fi
}

# A new leg can expose a superblock left inside it by an earlier nested array
# (E-9). With udev running, incremental assembly then claims the leg into an
# inactive array, and the outer create fails with "Device or resource busy".
# The remedy: stop the phantom array, then clear the signature on the leg.
clear_stale_leg() {
  local t=$1 n=$2 f="$LAB_OUT/$1/stale-leg.txt" kind h
  mkdir -p "$LAB_OUT/$t"; settle
  kind=$(udevadm info -q property "/dev/$n" | sed -n 's/^ID_FS_TYPE=//p')
  if [ -z "$kind" ]; then echo "$n: no signature on the new leg" >>"$f"; return 0; fi
  echo "$n: new leg exposes a stale $kind signature" >>"$f"
  cap "$t/stale-leg.txt" sh -c "udevadm info -q property /dev/$n | grep -E '^ID_FS_(TYPE|LABEL|UUID)='"
  cap "$t/stale-leg.txt" cat /proc/mdstat
  cap "$t/stale-leg.txt" "$DOCKHAND" inventory
  for h in "/sys/block/$n/holders"/*; do
    [ -e "$h" ] || continue
    cap "$t/stale-leg.txt" sudo mdadm --stop "/dev/${h##*/}"
  done
  cap "$t/stale-leg.txt" sudo wipefs -a "/dev/$n"
  settle
}

# Stop every array, outermost first, clearing what each one contains on the
# way so the next use of these partitions does not find it again.
stop_all() {
  local m n progress
  if mountpoint -q "$LAB_MNT"; then sudo umount "$LAB_MNT"; fi
  while [ -n "$(ls -d /sys/block/md*/md 2>/dev/null)" ]; do
    progress=0
    for m in /sys/block/md*; do
      [ -d "$m/md" ] || continue
      [ -z "$(ls "$m/holders" 2>/dev/null)" ] || continue
      n=${m##*/}
      [ "$(cat "$m/size")" = 0 ] || sudo wipefs -a "/dev/$n" >/dev/null 2>&1 || true
      sudo mdadm --stop "/dev/$n" >/dev/null 2>&1 && progress=1
      settle
    done
    [ "$progress" = 1 ] || die "an array is still running"
  done
}

wipe_disks() {
  stop_all
  local d p
  for d in "${DISKS[@]}"; do
    for p in /dev/"$d"p*; do
      [ -b "$p" ] || continue
      sudo mdadm --zero-superblock "$p" >/dev/null 2>&1 || true
      sudo wipefs -a "$p" >/dev/null
    done
    sudo sgdisk --zap-all "/dev/$d" >/dev/null
    sudo wipefs -a "/dev/$d" >/dev/null
  done
  sudo partprobe "${DISKS[@]/#//dev/}" || true
  settle
}

# partition <count> <size_sectors|full>: Linux RAID partitions from LBA 2048.
partition() {
  local count=$1 size=$2 d total first last i
  for d in "${DISKS[@]}"; do
    total=$(cat "/sys/block/$d/size")
    sudo sgdisk --clear "/dev/$d" >/dev/null
    first=2048
    for i in $(seq 1 "$count"); do
      if [ "$size" = full ]; then
        # DH geometry: end on a 1 MiB boundary and leave 1 MiB free before the backup GPT
        last=$(( total / 2048 * 2048 - 2048 - 1 ))
      else
        last=$(( first + size - 1 ))
      fi
      sudo sgdisk -n "$i:$first:$last" -t "$i:A19D880F-05FC-4D3B-A006-743F0F84911E" -c "$i:Linux RAID" "/dev/$d" >/dev/null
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

case "$phase" in
baseline)
  observe 00-baseline
  ;;
full)
  [ -z "$(lsblk -nro NAME "/dev/$A" "/dev/$B" "/dev/$C" | grep p || true)" ] || die "disks are not blank"
  partition 1 full
  cap 01-partitioned/sgdisk.txt sudo sgdisk -p "/dev/$A"
  cap 01-partitioned/sgdisk.txt sudo sgdisk -v "/dev/$A"
  observe 01-partitioned
  ;;
raid0)
  t=02-cache-raid0
  create $t cache --level=0 --raid-devices=3 --chunk=512 --metadata=1.2 "$(part "$A" 1)" "$(part "$B" 1)" "$(part "$C" 1)"
  uuid=$(sudo mdadm --examine --export "$(part "$A" 1)" | sed -n 's/^MD_UUID=//p')
  node=$(node_by_uuid "$uuid")
  echo "array $uuid is $node" >>"$LAB_OUT/$t/create-cache.txt"
  examine $t "$(part "$A" 1)" "$(part "$B" 1)" "$(part "$C" 1)"
  observe $t
  cap $t/mkfs.txt sudo mkfs.ext4 -L hotcache "/dev/$node"
  cap $t/mkfs.txt sudo dumpe2fs -h "/dev/$node"
  cap $t/mkfs.txt sudo blkid -p "/dev/$node"
  sudo mkdir -p "$LAB_MNT"
  cap $t/mount.txt sudo mount -o nodev,nosuid,noexec "/dev/$node" "$LAB_MNT"
  cap $t/mount.txt findmnt "$LAB_MNT"
  sudo sh -c "head -c 268435456 /dev/urandom > '$LAB_MNT/probe.bin'"
  sum1=$(sudo sha256sum "$LAB_MNT/probe.bin" | cut -d' ' -f1)
  observe $t/mounted
  sudo umount "$LAB_MNT"
  sudo mount -o nodev,nosuid,noexec,ro "/dev/$node" "$LAB_MNT"
  sum2=$(sudo sha256sum "$LAB_MNT/probe.bin" | cut -d' ' -f1)
  echo "256 MiB written, remounted, read back: $([ "$sum1" = "$sum2" ] && echo identical || echo DIFFERENT)" >>"$LAB_OUT/$t/mount.txt"
  sudo umount "$LAB_MNT"
  # stop and reassemble: does the name come back, is the node the same?
  cap $t/reassemble.txt sudo mdadm --stop "/dev/$node"
  settle
  cap $t/reassemble.txt sudo mdadm --assemble --scan
  settle
  cap $t/reassemble.txt ls -l /dev/md/
  cap $t/reassemble.txt cat /proc/mdstat
  ;;
small)
  wipe_disks
  partition 4 8388608   # four 4 GiB partitions per disk
  observe 03-small-partitions
  ;;
raid5)
  t=04-raid5
  create $t five --level=5 --raid-devices=3 --chunk=64 --metadata=1.2 --bitmap=internal "$(part "$A" 1)" "$(part "$B" 1)" "$(part "$C" 1)"
  uuid=$(sudo mdadm --examine --export "$(part "$A" 1)" | sed -n 's/^MD_UUID=//p'); node=$(node_by_uuid "$uuid")
  observe $t/a-resyncing
  wait_sync "$node"; observe $t/b-clean
  cap $t/fail.txt sudo mdadm "/dev/$node" --fail "$(part "$B" 1)"
  settle; observe $t/c-one-failed
  cap $t/fail.txt sudo mdadm "/dev/$node" --remove "$(part "$B" 1)"
  settle; observe $t/d-one-removed
  cap $t/fail.txt sudo mdadm "/dev/$node" --re-add "$(part "$B" 1)"
  settle; observe $t/e-readded
  wait_sync "$node"; observe $t/f-recovered
  stop_all
  for i in 1; do for d in "$A" "$B" "$C"; do sudo mdadm --zero-superblock "$(part "$d" $i)"; done; done
  ;;
raid50)
  t=05-raid50
  create $t fifty-l0 --level=5 --raid-devices=3 --chunk=64 --metadata=1.2 --bitmap=internal "$(part "$A" 1)" "$(part "$B" 1)" "$(part "$C" 1)"
  create $t fifty-l1 --level=5 --raid-devices=3 --chunk=64 --metadata=1.2 --bitmap=internal "$(part "$A" 2)" "$(part "$B" 2)" "$(part "$C" 2)"
  u0=$(sudo mdadm --examine --export "$(part "$A" 1)" | sed -n 's/^MD_UUID=//p'); n0=$(node_by_uuid "$u0")
  u1=$(sudo mdadm --examine --export "$(part "$A" 2)" | sed -n 's/^MD_UUID=//p'); n1=$(node_by_uuid "$u1")
  wait_sync "$n0"; wait_sync "$n1"
  clear_stale_leg $t "$n0"; clear_stale_leg $t "$n1"
  create $t fifty --level=0 --raid-devices=2 --chunk=128 --metadata=1.2 "/dev/$n0" "/dev/$n1"
  uo=$(sudo mdadm --examine --export "/dev/$n0" | sed -n 's/^MD_UUID=//p'); no=$(node_by_uuid "$uo")
  echo "legs $n0 $n1, outer $no" >>"$LAB_OUT/$t/create-fifty.txt"
  observe $t/a-clean
  cap $t/fail.txt sudo mdadm "/dev/$n0" --fail "$(part "$A" 1)"
  settle; observe $t/b-leg-degraded
  cap $t/fail.txt sudo mdadm "/dev/$n0" --fail "$(part "$B" 1)"
  settle; observe $t/c-leg-dead
  stop_all
  for i in 1 2; do for d in "$A" "$B" "$C"; do sudo mdadm --zero-superblock "$(part "$d" $i)" 2>/dev/null || true; done; done
  ;;
raid60)
  # Three disks cannot give eight independent members. Two partitions of one
  # disk share a leg here, so this proves the commands and the readers only.
  t=06-raid60
  create $t sixty-l0 --level=6 --raid-devices=4 --chunk=64 --metadata=1.2 --bitmap=internal "$(part "$A" 1)" "$(part "$B" 1)" "$(part "$C" 1)" "$(part "$A" 2)"
  create $t sixty-l1 --level=6 --raid-devices=4 --chunk=64 --metadata=1.2 --bitmap=internal "$(part "$B" 2)" "$(part "$C" 2)" "$(part "$A" 3)" "$(part "$B" 3)"
  u0=$(sudo mdadm --examine --export "$(part "$A" 1)" | sed -n 's/^MD_UUID=//p'); n0=$(node_by_uuid "$u0")
  u1=$(sudo mdadm --examine --export "$(part "$B" 2)" | sed -n 's/^MD_UUID=//p'); n1=$(node_by_uuid "$u1")
  wait_sync "$n0"; wait_sync "$n1"
  clear_stale_leg $t "$n0"; clear_stale_leg $t "$n1"
  create $t sixty --level=0 --raid-devices=2 --chunk=128 --metadata=1.2 "/dev/$n0" "/dev/$n1"
  observe $t/a-clean
  cap $t/fail.txt sudo mdadm "/dev/$n1" --fail "$(part "$C" 2)"
  cap $t/fail.txt sudo mdadm "/dev/$n1" --fail "$(part "$A" 3)"
  settle; observe $t/b-leg-two-failed
  stop_all
  for i in 1 2 3; do for d in "$A" "$B" "$C"; do sudo mdadm --zero-superblock "$(part "$d" $i)" 2>/dev/null || true; done; done
  ;;
mirrors)
  shift
  t=07-stripe-of-mirrors
  # The caller passes the exact mdadm argument lists, one create per line, on stdin:
  #   <name> <args...>   with @A1 style tokens for partitions and @name for earlier arrays
  declare -A nodes
  while read -r name rest; do
    [ -n "$name" ] || continue
    args=()
    for w in $rest; do
      case "$w" in
        @A[0-9]) args+=("$(part "$A" "${w:2}")") ;;
        @B[0-9]) args+=("$(part "$B" "${w:2}")") ;;
        @C[0-9]) args+=("$(part "$C" "${w:2}")") ;;
        @*) args+=("/dev/${nodes[${w:1}]}") ;;
        *) args+=("$w") ;;
      esac
    done
    create $t "$name" "${args[@]}"
    last=${args[-1]}
    u=$(sudo mdadm --examine --export "$last" | sed -n 's/^MD_UUID=//p'); nodes[$name]=$(node_by_uuid "$u")
    wait_sync "${nodes[$name]}"
  done
  observe $t/a-clean
  stop_all
  ;;
wipe)
  wipe_disks
  [ -d "$LAB_MNT" ] && sudo rmdir "$LAB_MNT" || true
  observe 99-wiped
  ;;
*) die "unknown phase $phase" ;;
esac
echo "phase $phase done"
