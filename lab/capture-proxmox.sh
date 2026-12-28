#!/bin/bash
# Dockhand read-only capture for a Proxmox VE host.
#
#   Run as root:   bash capture-proxmox.sh [output-directory]
#
# WHAT IT CHANGES: nothing except its own output directory, which defaults to
# /run (memory, gone at reboot). It installs nothing, refreshes no package
# index, loads no kernel module, mounts nothing, and imports no pool.
#
# WHAT IT LEAVES OUT ON PURPOSE
#   pvesm status, pvesh, qm, pct   Proxmox activates storage while answering
#                                  status calls, which can import a pool (S-7).
#   proxmox-boot-tool              It works on the boot partitions. The list of
#                                  boot partition UUIDs is read instead.
#   zpool history, zpool comment   Free text that people type.
#   /etc/pve/priv, keys, tokens    Never opened.
#
# WHAT IT MASKS: disk serials and WWNs (the same disk always gets the same
# replacement), MAC addresses, IPv4 addresses, and any distinctive host name. Config files
# are filtered by an allowlist of keys: anything not on the list is redacted.
# At the end it searches its own output for every serial. If one survived, or
# anything looks like a key, it deletes the capture and exits 1.
#
# Kept because parsers need them: partition, filesystem, MD, and pool UUIDs,
# device sizes and models, dataset and storage names, and guest ID numbers.
# Read the result before you share it.

set -u
export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin
umask 077
exec </dev/null

die() { echo "capture: $*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || die "run this as root (Proxmox configuration is readable only by root)"
[ -x /usr/bin/pveversion ] || die "this does not look like Proxmox VE (no /usr/bin/pveversion)"
for tool in perl lsblk udevadm timeout setpriv; do
    command -v "$tool" >/dev/null || die "missing required tool: $tool"
done

if [ $# -ge 1 ]; then
    OUT=$1; mkdir "$OUT" || die "output directory must not exist yet: $OUT"
else
    OUT=$(mktemp -d /run/dockhand-capture.XXXXXX) || die "cannot create output directory"
fi
WORK=$(mktemp -d /run/dockhand-work.XXXXXX) || die "cannot create work directory"
trap 'rm -rf "$WORK"' EXIT

# ---------------------------------------------------------------- masking ---
# One line per secret: replacement<TAB>value. Variants cover the ways udev
# rewrites the same serial (underscores for spaces, no 0x or eui. prefix).
n=0
for sys in /sys/block/*; do
    [ -e "$sys/device" ] || continue
    n=$((n + 1)); id=$(printf %02d "$n"); dev=${sys##*/}
    {
        cat "$sys/device/serial" 2>/dev/null
        lsblk -dno SERIAL "/dev/$dev" 2>/dev/null
        udevadm info -q property -n "/dev/$dev" 2>/dev/null |
            sed -n 's/^\(ID_SERIAL_SHORT\|ID_SCSI_SERIAL\|SCSI_IDENT_SERIAL\)=//p'
    } | sed "s/^/SERIAL-$id\t/" >>"$WORK/raw"
    {
        cat "$sys/wwid" "$sys/device/wwid" "$sys/nguid" "$sys/eui" "$sys/uuid" 2>/dev/null
        lsblk -dno WWN "/dev/$dev" 2>/dev/null
        udevadm info -q property -n "/dev/$dev" 2>/dev/null |
            sed -n 's/^\(ID_WWN\|ID_WWN_WITH_EXTENSION\|ID_WWN_VENDOR_EXTENSION\)=//p'
    } | sed "s/^/WWN-$id\t/" >>"$WORK/raw"
done
# A generic host name identifies nobody, and masking "pve" would garble the
# names of packages, volume groups, and paths.
case $(hostname) in
    pve|proxmox|localhost|debian|root|node|server) ;;
    *) hostname | sed 's/^/HOST\t/' >>"$WORK/raw"
       hostname -f 2>/dev/null | sed 's/^/HOST\t/' >>"$WORK/raw" ;;
esac

perl -ne '
    chomp; my ($to, $v) = split /\t/, $_, 2; next unless defined $v;
    $v =~ s/^\s+|\s+$//g; my @v = ($v);
    (my $u = $v) =~ s/\s+/_/g; push @v, $u;
    (my $p = $v) =~ s/^(0x|eui\.|naa\.|t10\.|nvme\.)//i; push @v, $p;
    (my $h = $p) =~ s/[-_ ]//g; push @v, $h;
    for (@v) {
        next if /^0*$/ || $seen{$_}++;
        if (length($_) < 4) { print STDERR "$to\n"; next }
        print "$to\t$_\n";
    }' "$WORK/raw" >"$WORK/secrets" 2>"$WORK/short"

# Long values containing a digit are replaced wherever they appear, because
# udev glues prefixes onto them. Short or word-like values are replaced only as
# whole tokens with matching case, so a serial such as ROOT cannot damage "root".
cat >"$WORK/secrets.pl" <<'PERL'
use strict; use warnings; our (%to, @long, @word);
sub load_secrets {
    open my $fh, '<', $_[0] or die "cannot read secrets";
    while (<$fh>) { chomp; my ($t, $v) = split /\t/, $_, 2;
        if (length $v >= 8 && $v =~ /\d/) { push @long, $v; $to{lc $v} //= $t } else { push @word, $v; $to{$v} //= $t } }
}
sub any_of { my $r = join '|', map { quotemeta } sort { length $b <=> length $a || $a cmp $b } @_; length $r ? $r : '(?!)' }
1;
PERL
cat >"$WORK/mask.pl" <<'PERL'
use strict; use warnings; our (%to, @long, @word);
require "$ARGV[0]/secrets.pl"; load_secrets("$ARGV[0]/secrets"); @ARGV = ();
my ($l, $w) = (any_of(@long), any_of(@word));
while (<STDIN>) {
    s/($l)/$to{lc $1}/gi;
    s/(?<![A-Za-z0-9])($w)(?![A-Za-z0-9])/$to{$1}/g;
    s/\b(?:[0-9a-f]{2}:){5}[0-9a-f]{2}\b/MAC/gi;
    s/(?<![\d.])(?!127\.0\.0\.1)(?:\d{1,3}\.){3}\d{1,3}(?![\d.])/IPV4/g;
    s{(://)[^/\s@]+@}{$1REDACTED@}g;
    print;
}
PERL
cat >"$WORK/check.pl" <<'PERL'
use strict; use warnings; our (%to, @long, @word);
my $dir = shift; require "$dir/secrets.pl"; load_secrets("$dir/secrets");
my ($l, $w) = (any_of(@long), any_of(@word)); my $bad = 0;
while (<>) {
    $bad = 1 if /$l/i || /(?<![A-Za-z0-9])(?:$w)(?![A-Za-z0-9])/;
    $bad = 1 if /PRIVATE KEY|ssh-(?:rsa|ed25519) |^\s*(?:password|cipassword|sshkeys)/i;
}
exit $bad;
PERL
mask() { perl "$WORK/mask.pl" "$WORK"; }

# cap FILE COMMAND...  records the command, its output, and its exit status.
cap() {
    local file=$OUT/$1; shift
    { echo "\$ $*"; timeout 20 "$@" 2>&1; echo "[exit $?]"; echo; } | mask >>"$file"
}
have() { command -v "$1" >/dev/null 2>&1; }
NOBODY="setpriv --reuid=65534 --regid=65534 --clear-groups --no-new-privs"

state() {
    cut -d' ' -f3- /proc/self/mountinfo | sort
    cut -d' ' -f1 /proc/modules | sort
    cat /proc/mdstat 2>/dev/null
    [ -d /sys/module/zfs ] && zpool list -H -o name,guid,health
}
state >"$WORK/before" 2>&1

# --------------------------------------------------------------- identity ---
F=identity.log
cap $F uname -r
cap $F cat /etc/os-release
cap $F dpkg-query -S /usr/lib/os-release
cap $F pveversion
cap $F dpkg-query -W -f '${db:Status-Abbrev} ${Package} ${Version}\n' \
    pve-manager proxmox-ve 'proxmox-kernel-*' proxmox-kernel-helper proxmox-default-kernel \
    zfsutils-linux zfs-dkms zfs-zed mdadm sudo libc6 udev util-linux gdisk
cap $F sh -c 'command -v sudo || echo "no sudo in PATH"'
cap $F cat /proc/sys/dev/tty/legacy_tiocsti
cap $F sh -c 'tr " " "\n" </proc/cmdline | grep -E "^(root|boot)="'
cap $F sh -c 'test -d /sys/firmware/efi && echo efi || echo bios'
cap $F cat /etc/kernel/proxmox-boot-uuids

# -------------------------------------------------------------------- apt ---
# Run as nobody: as root, even a dry run rewrites apt's cache and planner log.
# The index files are world-readable, so nothing is lost.
F=apt.log
NOBODY_APT="$NOBODY env HOME=/nonexistent"
NOCACHE="-o Dir::Cache::pkgcache= -o Dir::Cache::srcpkgcache="
cap $F sh -c 'grep -hE "^(deb|Types|URIs|Suites|Components|Enabled)" /etc/apt/sources.list /etc/apt/sources.list.d/* 2>/dev/null'
cap $F sh -c 'ls -l --time-style=long-iso /var/lib/apt/lists'
cap $F $NOBODY_APT apt-get $NOCACHE -s install mdadm
cap $F $NOBODY_APT apt-get $NOCACHE -s install zfsutils-linux
cap $F $NOBODY_APT apt-get $NOCACHE -s install zfs-dkms
cap $F $NOBODY_APT apt-get $NOCACHE -s install no-such-package-x
cap $F $NOBODY_APT apt-cache $NOCACHE policy mdadm zfsutils-linux zfs-dkms sudo

# ---------------------------------------------------------------- modules ---
F=modules.log
cap $F sh -c 'ls -d /sys/module/zfs /sys/module/md_mod'
for m in zfs md_mod raid0 raid1 raid10 raid456 linear; do
    cap $F modinfo -F filename "$m"; cap $F modprobe -n -v "$m"
done
cap $F modinfo -F version zfs
cap $F cat /proc/mdstat

# ---------------------------------------------------------- block devices ---
F=block.log
cap $F lsblk -J -b -o NAME,KNAME,PKNAME,TYPE,SIZE,LOG-SEC,PHY-SEC,ROTA,RO,TRAN,MODEL,SERIAL,WWN,FSTYPE,FSVER,LABEL,UUID,PARTTYPE,PARTUUID,PARTLABEL,PARTN,MOUNTPOINTS
cap $F findmnt -J -o TARGET,SOURCE,FSTYPE,MAJ:MIN
cap $F cat /proc/swaps
cap $F sh -c 'ls -l /dev/disk/by-id | sed "s/^.* \([^ ]* -> \)/\1/"'
cap $F sh -c 'find /dev/zvol -type l 2>/dev/null | sort | xargs -r ls -l | sed "s/^.* \([^ ]* -> \)/\1/"'
F=sysfs.log
cap $F sh -c 'for b in /sys/block/*; do printf "%s " "${b##*/}"; readlink -f "$b"; done'
cap $F sh -c 'cd /sys/class/block && for b in *; do for a in partition start size ro diskseq alignment_offset queue/logical_block_size queue/physical_block_size queue/optimal_io_size; do [ -r "$b/$a" ] && echo "$b $a $(cat "$b/$a")"; done; echo "$b holders $(ls "$b/holders" 2>/dev/null | tr "\n" " ")"; echo "$b slaves $(ls "$b/slaves" 2>/dev/null | tr "\n" " ")"; done'
# The same facts twice: udev's own files, and udevadm reading them.
for b in /sys/class/block/*; do
    d=${b##*/}; [ "$(cat "$b/size")" != 0 ] || continue
    case $d in loop*|ram*|sr*|fd*) continue ;; esac
    cap udev-data.log cat "/run/udev/data/b$(cat "$b/dev")"
    cap udev-properties.log udevadm info -q property -n "/dev/$d"
    case $d in zd*) continue ;; esac
    cap signatures.log blkid -p -o export "/dev/$d"
    if [ ! -e "$b/partition" ] && [ -e "$b/device" ]; then
        if have sfdisk; then cap partitions.log sfdisk --dump "/dev/$d"
        elif have sgdisk; then cap partitions.log sgdisk --print "/dev/$d"; fi
    fi
done

# -------------------------------------------------------------- LVM (read) ---
if have pvs; then
    RO="--readonly --units b --reportformat json"
    cap lvm.log pvs $RO -o pv_name,vg_name,pv_size,pv_free,pv_uuid
    cap lvm.log vgs $RO -o vg_name,vg_size,vg_free,vg_uuid
    cap lvm.log lvs $RO -a -o lv_name,vg_name,lv_size,lv_layout,pool_lv,devices,lv_active
fi

# -------------------------------------------------------------------- ZFS ---
# Skipped when the module is not loaded, because the tools would load it.
F=zfs.log
if [ -d /sys/module/zfs ] && have zpool; then
    PP=name,size,allocated,free,capacity,health,guid,ashift,altroot,cachefile,bootfs,compatibility,autotrim,autoexpand,readonly
    ZP=name,type,used,available,referenced,mountpoint,canmount,mounted,compression,recordsize,volsize,volblocksize,refquota,origin,encryption,keystatus
    cap $F zfs version
    cap $F zpool list -H -p
    cap $F zpool list -v -H -p -P
    cap $F zpool status -P
    cap $F zpool status -P -p
    cap $F zpool status -j --json-int -P
    cap $F zpool list -j --json-int -v
    cap $F zpool get -H -p "${PP#name,}"
    cap $F sh -c 'zpool get -H -o name,property,value all | grep -F "feature@"'
    cap $F zfs list -H -p -t filesystem,volume -o "$ZP"
    cap $F zfs list -j --json-int -t filesystem,volume -o "$ZP"
    cap $F zpool import
    cap $F ls /usr/share/zfs/compatibility.d
    cap $F $NOBODY zpool status -P
    cap $F $NOBODY zfs list -H -p -o name,mountpoint,mounted
else
    echo "zfs module not loaded or tools missing: skipped" >"$OUT/$F"
fi

# ---------------------------------------------------------------- Proxmox ---
F=proxmox.log
cap $F stat -f -c 'filesystem type of /etc/pve: %T' /etc/pve
cap $F stat -c '%a %U %G %n' /etc/pve /etc/pve/storage.cfg
# Can an ordinary user read it? Only the outcome is recorded.
cap $F $NOBODY sh -c 'cat /etc/pve/storage.cfg >/dev/null'
{ have pvesm && cap $F timeout 15 pvesm help add; } || true
{ have pvesm && cap $F timeout 15 pvesm help set; } || true

filter_storage() {
    perl -ne '
        if (/^(\w+):\s*(\S+)\s*$/) { print; next }
        if (/^\s*$/) { print "\n"; next }
        if (/^\s+(pool|path|vgname|thinpool|content|disable|sparse|blocksize|shared|mountpoint|is_mountpoint|base|mkdir|create-base-path|create-subdirs|saferemove|preallocation)(\s.*)?$/) { print; next }
        if (/^\s+([\w-]+)/) { print "\t$1 REDACTED\n" }' "$1"
}
filter_guest() {
    perl -ne '
        if (/^\[(.*)\]\s*$/) { $s++; print "[SNAPSHOT-$s]\n"; next }
        if (/^((?:scsi|sata|ide|virtio|efidisk|tpmstate|unused|rootfs|mp|hostpci|dev)\d*|template|lock|scsihw):\s/) {
            s/,serial=[^,\s]*/,serial=REDACTED/g; print; next }' "$1"
}
filter_mapping() {
    perl -ne '
        if (/^(\S+)\s*$/) { print "$1\n"; next }
        if (/^\s+map\s/) { s/node=[^,\s]*/node=NODE/; s/,description=[^,]*//; print }' "$1"
}
section() { { echo "### $1"; "$2" "$3"; echo; } | mask >>"$OUT/proxmox-config.log"; }
[ -r /etc/pve/storage.cfg ] && section storage.cfg filter_storage /etc/pve/storage.cfg
[ -r /etc/pve/mapping/pci.cfg ] && section mapping/pci.cfg filter_mapping /etc/pve/mapping/pci.cfg
for c in /etc/pve/qemu-server/*.conf; do [ -r "$c" ] && section "qemu-server/${c##*/}" filter_guest "$c"; done
for c in /etc/pve/lxc/*.conf; do [ -r "$c" ] && section "lxc/${c##*/}" filter_guest "$c"; done
[ -r /etc/pve/replication.cfg ] && { echo "### replication jobs"; grep -E '^[a-z]+: [0-9]+-[0-9]+' /etc/pve/replication.cfg; } | mask >>"$OUT/proxmox-config.log"
cap $F sh -c 'ls /run/qemu-server 2>/dev/null | grep -E "^[0-9]+\.pid$"'
cap $F sh -c 'ls /sys/fs/cgroup/lxc 2>/dev/null | grep -E "^[0-9]+$"'

# -------------------------------------------------- help text for the gates ---
if [ -d /sys/module/zfs ]; then cap help-zpool.txt zpool; cap help-zfs.txt zfs; fi
if have mdadm; then
    cap help-mdadm.txt mdadm --version
    for m in --create --assemble --manage --misc --grow --incremental --monitor --build; do cap help-mdadm.txt mdadm $m --help; done
fi

# ------------------------------------------------------------ self-checks ---
state >"$WORK/after" 2>&1
if cmp -s "$WORK/before" "$WORK/after"; then
    echo "Mounts, modules, arrays, and pools were identical before and after." >"$OUT/SELF-CHECK.txt"
else
    { echo "These changed while the capture ran. Another program may be the cause:"
      diff "$WORK/before" "$WORK/after"; } | mask >"$OUT/SELF-CHECK.txt"
fi
if [ -s "$WORK/short" ]; then
    echo "Serials shorter than 4 characters could not be masked safely: $(sort -u "$WORK/short" | tr '\n' ' ')" >>"$OUT/SELF-CHECK.txt"
fi
if ! perl "$WORK/check.pl" "$WORK" "$OUT"/*; then
    rm -rf "$OUT"
    die "a serial or credential survived masking, so the capture was deleted. Please report this."
fi
cat "$OUT/SELF-CHECK.txt"
echo "Capture written to $OUT"
echo "Look through it, then copy it off this host, for example:"
echo "  tar -C ${OUT%/*} -czf - ${OUT##*/} > /run/dockhand-capture.tar.gz"
