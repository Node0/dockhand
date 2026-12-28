r(){ echo "\$ $*"; timeout 90 "$@" </dev/null 2>&1; local e=$?; echo "[exit $e]"; if [ $e = 0 ] && { [ "$2" = --create ] || [ "$2" = --assemble ]; }; then local i=0; while [ ! -b "$3" ] && [ $i -lt 80 ]; do sleep 1; i=$((i+1)); done; [ $i -gt 0 ] && echo "(link $3 absent at exit 0; present after ${i}s: $([ -b $3 ] && echo yes || echo NO))"; fi; echo; }
s(){ echo "\$ $1"; timeout 90 bash -c "$1" </dev/null 2>&1; echo "[exit $?]"; echo; }
w(){ for i in $(seq 60); do grep -qE 'resync|recovery|reshape|check' /proc/mdstat || return; sleep 1; done; }
z(){ mdadm --zero-superblock "$@" >/dev/null 2>&1; for d in "$@"; do wipefs -aq $d; done; }
h(){ echo; echo "=================== $*"; }
modprobe zfs; h "EXPORT WITH AN OPEN ZVOL"; r uname -r; r zfs version
r zpool create -o ashift=12 -O mountpoint=none tank mirror /dev/disk/by-id/virtio-LAB-01 /dev/disk/by-id/virtio-LAB-02; r zfs create -s -V 64M tank/vm-102-disk-0; udevadm settle; for i in $(seq 30); do [ -b /dev/zd0 ] && break; sleep 1; done; r ls -lL /dev/zd0
exportopen(){ sleep 400 9</dev/zd0 & H=$!; sleep 1; echo "\$ zpool export tank   (zvol held open by pid $H)"; zpool export tank >/tmp/ex 2>&1 </dev/null & P=$!
for i in $(seq 40); do kill -0 $P 2>/dev/null || break; sleep 1; done
if kill -0 $P 2>/dev/null; then echo "still running after 40 s, state: $(sed -n 's/^State:.//p' /proc/$P/status)"; cat /proc/$P/stack 2>/dev/null | head -8; kill -TERM $P; sleep 3; kill -0 $P 2>/dev/null && echo "SIGTERM did not end it"; kill -KILL $P; sleep 3; kill -0 $P 2>/dev/null && echo "SIGKILL did not end it"
timeout 5 zpool list -H -o name,health; echo "zpool list from another process: exit $?"; echo "closing the zvol"; kill $H; for i in $(seq 30); do kill -0 $P 2>/dev/null || break; sleep 1; done; wait $P; echo "export ended with status $? within ${i}s of the close"; else wait $P; echo "[exit $?]"; kill $H; fi; cat /tmp/ex; sleep 1; echo "pools now: $(zpool list -H -o name | tr '\n' ' ')"; }
exportopen
