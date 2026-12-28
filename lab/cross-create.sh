r(){ echo "\$ $*"; timeout 90 "$@" </dev/null 2>&1; local e=$?; echo "[exit $e]"; if [ $e = 0 ] && { [ "$2" = --create ] || [ "$2" = --assemble ]; }; then local i=0; while [ ! -b "$3" ] && [ $i -lt 80 ]; do sleep 1; i=$((i+1)); done; [ $i -gt 0 ] && echo "(link $3 absent at exit 0; present after ${i}s: $([ -b $3 ] && echo yes || echo NO))"; fi; echo; }
s(){ echo "\$ $1"; timeout 90 bash -c "$1" </dev/null 2>&1; echo "[exit $?]"; echo; }
w(){ for i in $(seq 60); do grep -qE 'resync|recovery|reshape|check' /proc/mdstat || return; sleep 1; done; }
z(){ mdadm --zero-superblock "$@" >/dev/null 2>&1; for d in "$@"; do wipefs -aq $d; done; }
h(){ echo; echo "=================== $*"; }
h "CROSS-RELEASE: create on newer"; r uname -r; modprobe zfs; r zfs version
r zpool create -o ashift=12 -O mountpoint=none pdefault /dev/vdb
r zpool create -o ashift=12 -o compatibility=openzfs-2.1-linux -O mountpoint=none pcompat /dev/vdc
s "zpool get -H -o name,property,value all pdefault pcompat | grep feature@ | grep -E 'active|disabled'"
r zpool status pcompat; r zpool export pdefault; r zpool export pcompat
