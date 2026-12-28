r(){ echo "\$ $*"; timeout 90 "$@" </dev/null 2>&1; local e=$?; echo "[exit $e]"; if [ $e = 0 ] && { [ "$2" = --create ] || [ "$2" = --assemble ]; }; then local i=0; while [ ! -b "$3" ] && [ $i -lt 80 ]; do sleep 1; i=$((i+1)); done; [ $i -gt 0 ] && echo "(link $3 absent at exit 0; present after ${i}s: $([ -b $3 ] && echo yes || echo NO))"; fi; echo; }
s(){ echo "\$ $1"; timeout 90 bash -c "$1" </dev/null 2>&1; echo "[exit $?]"; echo; }
w(){ for i in $(seq 60); do grep -qE 'resync|recovery|reshape|check' /proc/mdstat || return; sleep 1; done; }
z(){ mdadm --zero-superblock "$@" >/dev/null 2>&1; for d in "$@"; do wipefs -aq $d; done; }
h(){ echo; echo "=================== $*"; }
h "UNPRIVILEGED READS"; r uname -r
U="setpriv --reuid=65534 --regid=65534 --clear-groups"
mdadm --create /dev/md/u --run --level=1 --raid-devices=2 --metadata=1.2 --bitmap=internal /dev/vd{b,c} </dev/null; udevadm settle; for i in $(seq 40); do [ -b /dev/md/u ] && break; sleep 1; done
N=$(basename $(ls -d /sys/block/md1* | head -1))
r $U mdadm --detail /dev/$N; r $U mdadm --detail --export /dev/$N; r $U udevadm info -q property -n /dev/$N
s "$U sh -c 'cd /sys/block/$N/md; for f in level raid_disks degraded array_state sync_action metadata_version chunk_size layout uuid consistency_policy component_size; do echo \$f=\$(cat \$f 2>&1); done; for d in dev-*; do echo \$d \$(cat \$d/state) slot=\$(cat \$d/slot); done'"
r $U lsblk -J -b -o NAME,TYPE,SIZE,FSTYPE,SERIAL,WWN /dev/$N /dev/vdb; r $U blkid -p /dev/vdb
s "ls -l /dev/$N /dev/vdb /dev/zfs"
mdadm --stop /dev/md/u; mdadm --zero-superblock /dev/vd{b,c}; wipefs -aq /dev/vdb /dev/vdc
h "NON-POWER-OF-TWO OUTER CHUNK"; r mdadm --create /dev/md/a --level=5 --raid-devices=4 --chunk=64 --metadata=1.2 --bitmap=internal /dev/vd{b,c,d,e}; r mdadm --create /dev/md/b --level=5 --raid-devices=4 --chunk=64 --metadata=1.2 --bitmap=internal /dev/vd{f,g,h,i}; r mdadm --create /dev/md/o --level=0 --raid-devices=2 --chunk=192 --metadata=1.2 /dev/md/a /dev/md/b; r mkfs.ext4 -q /dev/md/o; r mkfs.xfs -f -q /dev/md/o; s 'xfs_info /dev/md/o | grep -E "sunit|bsize"'; mdadm --stop /dev/md/o; mdadm --stop /dev/md/a; mdadm --stop /dev/md/b; mdadm --zero-superblock /dev/vd{b,c,d,e,f,g,h,i}; for x in b c d e f g h i; do wipefs -aq /dev/vd$x; done
modprobe zfs; O="-o ashift=12 -O mountpoint=none"; r zpool create $O t mirror /dev/vd{d,e} mirror /dev/vd{f,g}; r $U zpool status -P -p t; r $U zfs list -H -p; r $U zpool get -H -p -o property,value guid,health t; r $U zpool import -d /dev; r zfs version; zpool destroy t
