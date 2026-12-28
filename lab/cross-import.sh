r(){ echo "\$ $*"; timeout 90 "$@" </dev/null 2>&1; local e=$?; echo "[exit $e]"; if [ $e = 0 ] && { [ "$2" = --create ] || [ "$2" = --assemble ]; }; then local i=0; while [ ! -b "$3" ] && [ $i -lt 80 ]; do sleep 1; i=$((i+1)); done; [ $i -gt 0 ] && echo "(link $3 absent at exit 0; present after ${i}s: $([ -b $3 ] && echo yes || echo NO))"; fi; echo; }
s(){ echo "\$ $1"; timeout 90 bash -c "$1" </dev/null 2>&1; echo "[exit $?]"; echo; }
w(){ for i in $(seq 60); do grep -qE 'resync|recovery|reshape|check' /proc/mdstat || return; sleep 1; done; }
z(){ mdadm --zero-superblock "$@" >/dev/null 2>&1; for d in "$@"; do wipefs -aq $d; done; }
h(){ echo; echo "=================== $*"; }
h "CROSS-RELEASE: import on older"; r uname -r; modprobe zfs; r zfs version; r zpool import -d /dev
r zpool import -N -d /dev pdefault; r zpool import -N -o readonly=on -d /dev pdefault; r zpool import -N -d /dev pcompat; r zpool status
