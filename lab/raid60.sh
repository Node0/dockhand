r(){ echo "\$ $*"; timeout 90 "$@" </dev/null 2>&1; local e=$?; echo "[exit $e]"; if [ $e = 0 ] && { [ "$2" = --create ] || [ "$2" = --assemble ]; }; then local i=0; while [ ! -b "$3" ] && [ $i -lt 80 ]; do sleep 1; i=$((i+1)); done; [ $i -gt 0 ] && echo "(link $3 absent at exit 0; present after ${i}s: $([ -b $3 ] && echo yes || echo NO))"; fi; echo; }
s(){ echo "\$ $1"; timeout 90 bash -c "$1" </dev/null 2>&1; echo "[exit $?]"; echo; }
w(){ for i in $(seq 60); do grep -qE 'resync|recovery|reshape|check' /proc/mdstat || return; sleep 1; done; }
z(){ mdadm --zero-superblock "$@" >/dev/null 2>&1; for d in "$@"; do wipefs -aq $d; done; }
h(){ echo; echo "=================== $*"; }
h "RAID 60 and RAID 1+0 on clean disks"; r uname -r; r mdadm --version
r mdadm --create /dev/md/sixty-l0 --level=6 --raid-devices=4 --chunk=64 --metadata=1.2 --bitmap=internal /dev/vd{b,c,d,e}
r mdadm --create /dev/md/sixty-l1 --level=6 --raid-devices=4 --chunk=64 --metadata=1.2 --bitmap=internal /dev/vd{f,g,h,i}
r mdadm --create /dev/md/sixty --level=0 --raid-devices=2 --chunk=128 --metadata=1.2 /dev/md/sixty-l0 /dev/md/sixty-l1
w; r cat /proc/mdstat; r mdadm --detail --export /dev/md/sixty; r mkfs.ext4 -q /dev/md/sixty; r mount /dev/md/sixty /mnt; dd if=/dev/urandom of=/mnt/f bs=1M count=40 2>/dev/null; s 'sha256sum /mnt/f | cut -c1-16'
h "two failures in EACH leg (best case, 4 disks)"; r mdadm /dev/md/sixty-l0 --fail /dev/vdb; r mdadm /dev/md/sixty-l0 --fail /dev/vdc; r mdadm /dev/md/sixty-l1 --fail /dev/vdf; r mdadm /dev/md/sixty-l1 --fail /dev/vdg
s 'echo 3 > /proc/sys/vm/drop_caches; sha256sum /mnt/f | cut -c1-16'; r cat /proc/mdstat; umount /mnt
r mdadm --stop /dev/md/sixty; r mdadm --stop /dev/md/sixty-l0; r mdadm --stop /dev/md/sixty-l1
h "RAID 1+0 nested"
r mdadm --create /dev/md/ten-l0 --level=1 --raid-devices=2 --metadata=1.2 --bitmap=internal /dev/vd{j,k}
wipefs -aq /dev/vdl /dev/vdm; mdadm --zero-superblock /dev/vdh /dev/vdi; 
r mdadm --create /dev/md/ten-l1 --level=1 --raid-devices=2 --metadata=1.2 --bitmap=internal /dev/vd{l,m}
r mdadm --create /dev/md/ten --level=0 --raid-devices=2 --chunk=512 --metadata=1.2 /dev/md/ten-l0 /dev/md/ten-l1; w; r cat /proc/mdstat
