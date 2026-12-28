r(){ echo "\$ $*"; timeout 90 "$@" </dev/null 2>&1; local e=$?; echo "[exit $e]"; if [ $e = 0 ] && { [ "$2" = --create ] || [ "$2" = --assemble ]; }; then local i=0; while [ ! -b "$3" ] && [ $i -lt 80 ]; do sleep 1; i=$((i+1)); done; [ $i -gt 0 ] && echo "(link $3 absent at exit 0; present after ${i}s: $([ -b $3 ] && echo yes || echo NO))"; fi; echo; }
s(){ echo "\$ $1"; timeout 90 bash -c "$1" </dev/null 2>&1; echo "[exit $?]"; echo; }
w(){ for i in $(seq 60); do grep -qE 'resync|recovery|reshape|check' /proc/mdstat || return; sleep 1; done; }
z(){ mdadm --zero-superblock "$@" >/dev/null 2>&1; for d in "$@"; do wipefs -aq $d; done; }
h(){ echo; echo "=================== $*"; }
h VERSIONS; r uname -r; r mdadm --version; r cat /proc/mdstat
s 'for m in linear raid0 raid1 raid10 raid456 multipath faulty; do modprobe -n -q $m && echo "$m available" || echo "$m MISSING"; done'
h "RAID1 closed stdin, no --run, no --bitmap"
r mdadm --create /dev/md/t1 --level=1 --raid-devices=2 --metadata=1.2 /dev/vdb /dev/vdc
r cat /proc/mdstat; mdadm --stop --scan 2>/dev/null; z /dev/vd{b,c}
h "RAID1 closed stdin, explicit bitmap"
r mdadm --create /dev/md/t1 --level=1 --raid-devices=2 --metadata=1.2 --bitmap=internal /dev/vdb /dev/vdc
mdadm --stop --scan 2>/dev/null; z /dev/vd{b,c}
h "RAID1 with --run --bitmap=internal"
r mdadm --create /dev/md/t1 --run --level=1 --raid-devices=2 --metadata=1.2 --bitmap=internal --homehost=any --name=t1 /dev/vdb /dev/vdc
w; r mdadm --detail /dev/md/t1; r mdadm --detail --export /dev/md/t1; r mdadm --examine --export /dev/vdb
h "RAID1 lifecycle: fail/remove/add/replace/write-mostly/grow to 3"
r mdadm /dev/md/t1 --fail /dev/vdc; r mdadm --detail --test /dev/md/t1; r mdadm /dev/md/t1 --remove /dev/vdc; r mdadm /dev/md/t1 --re-add /dev/vdc; w
r mdadm /dev/md/t1 --add-spare /dev/vdd; r mdadm /dev/md/t1 --replace /dev/vdb --with /dev/vdd; w; r cat /proc/mdstat
r mdadm --grow /dev/md/t1 --raid-devices=3 --add /dev/vde; w; r cat /proc/mdstat
r mdadm /dev/md/t1 --add --write-mostly /dev/vdf
s 'n=$(basename $(readlink -f /dev/md/t1)); echo check > /sys/block/$n/md/sync_action; cat /sys/block/$n/md/sync_action /sys/block/$n/md/mismatch_cnt'; w
r mdadm --stop /dev/md/t1; z /dev/vd{b,c,d,e,f}
h "Existing signature: ext4 on member, no --run"
mkfs.ext4 -q /dev/vdb; r mdadm --create /dev/md/t0 --level=0 --raid-devices=2 --chunk=512 /dev/vdb /dev/vdc; r mdadm --create /dev/md/t0 --run --level=0 --raid-devices=2 --chunk=512 /dev/vdb /dev/vdc; mdadm --stop --scan; z /dev/vd{b,c}
h "RAID0 x3"; r mdadm --create /dev/md/t0 --level=0 --raid-devices=3 --chunk=512 --metadata=1.2 /dev/vdb /dev/vdc /dev/vdd; r mdadm --detail --export /dev/md/t0
r mdadm --grow /dev/md/t0 --raid-devices=4 --add /dev/vde; w; r cat /proc/mdstat; mdadm --stop --scan; z /dev/vd{b,c,d,e}
h LINEAR; r mdadm --create /dev/md/tl --level=linear --raid-devices=2 /dev/vdb /dev/vdc; mdadm --stop --scan; z /dev/vd{b,c}
for L in n2 f2 o2 n3; do h "RAID10 $L on 5"; r mdadm --create /dev/md/t10 --run --level=10 --layout=$L --raid-devices=5 --bitmap=internal /dev/vd{b,c,d,e,f}; s "mdadm --detail /dev/md/t10 | grep -E 'Level|Layout|Array Size|Chunk'"; w; mdadm --stop --scan; z /dev/vd{b,c,d,e,f}; done
h "RAID4 / RAID5 ppl / RAID5 journal"; r mdadm --create /dev/md/t4 --run --level=4 --raid-devices=3 --bitmap=internal /dev/vd{b,c,d}; w; mdadm --stop --scan; z /dev/vd{b,c,d}
r mdadm --create /dev/md/t5 --run --level=5 --raid-devices=3 --consistency-policy=ppl /dev/vd{b,c,d}; s "mdadm --detail /dev/md/t5 | grep -i -E 'consist|layout'"; w; mdadm --stop --scan; z /dev/vd{b,c,d}
r mdadm --create /dev/md/t5 --run --level=5 --raid-devices=3 --write-journal /dev/vde /dev/vd{b,c,d}; s "mdadm --detail /dev/md/t5 | tail -14"; w; mdadm --stop --scan; z /dev/vd{b,c,d,e}
h "RAID5 grow 3->4, then to RAID6 5, size/name"
r mdadm --create /dev/md/g --run --level=5 --raid-devices=3 --chunk=64 --bitmap=internal /dev/vd{b,c,d}; w
r mdadm /dev/md/g --add /dev/vde; r mdadm --grow /dev/md/g --raid-devices=4; w; r cat /proc/mdstat
r mdadm /dev/md/g --add /dev/vdf; r mdadm --grow /dev/md/g --level=6 --raid-devices=5 --backup-file=/tmp/bk; w; r cat /proc/mdstat
r mdadm --grow /dev/md/g --bitmap=none; r mdadm --grow /dev/md/g --bitmap=internal
mdadm --stop --scan; z /dev/vd{b,c,d,e,f}
h "RAID 50 = 2 x RAID5(3) under RAID0"
r mdadm --create /dev/md/fifty-l0 --run --level=5 --raid-devices=3 --chunk=64 --bitmap=internal --metadata=1.2 /dev/vd{b,c,d}
r mdadm --create /dev/md/fifty-l1 --run --level=5 --raid-devices=3 --chunk=64 --bitmap=internal --metadata=1.2 /dev/vd{e,f,g}
r mdadm --create /dev/md/fifty --level=0 --raid-devices=2 --chunk=128 --metadata=1.2 /dev/md/fifty-l0 /dev/md/fifty-l1
w; r cat /proc/mdstat; r mdadm --detail /dev/md/fifty; r mdadm --detail --export /dev/md/fifty; r lsblk -s -o NAME,TYPE,SIZE /dev/md/fifty; s 'ls -l /dev/md/'
s 'for x in l0 l1; do n=$(basename $(readlink -f /dev/md/fifty-$x)); echo $x $n; ls /sys/block/$n/holders; done; n=$(basename $(readlink -f /dev/md/fifty)); ls /sys/block/$n/slaves; cat /sys/block/$n/queue/optimal_io_size'
r mkfs.ext4 -L t50 /dev/md/fifty; s 'dumpe2fs -h /dev/md/fifty 2>/dev/null | grep -i raid'
h "stop inner first must fail; correct order; reassemble by uuid"
r mdadm --stop /dev/md/fifty-l0
UO=$(mdadm --detail --export /dev/md/fifty | sed -n 's/MD_UUID=//p'); U0=$(mdadm --detail --export /dev/md/fifty-l0 | sed -n 's/MD_UUID=//p'); U1=$(mdadm --detail --export /dev/md/fifty-l1 | sed -n 's/MD_UUID=//p')
r mdadm --stop /dev/md/fifty; r mdadm --stop /dev/md/fifty-l0; r mdadm --stop /dev/md/fifty-l1; r cat /proc/mdstat
r mdadm --assemble /dev/md/fifty --uuid=$UO /dev/md/fifty-l0 /dev/md/fifty-l1
r mdadm --assemble /dev/md/fifty-l0 --uuid=$U0 /dev/vd{b,c,d}; r mdadm --assemble /dev/md/fifty-l1 --uuid=$U1 /dev/vd{e,f,g}; sleep 2; r cat /proc/mdstat
r mdadm --assemble /dev/md/fifty --uuid=$UO /dev/md/fifty-l0 /dev/md/fifty-l1; r mount /dev/md/fifty /mnt; umount /mnt
h "RAID50 leg loses one, then two members"
r mdadm /dev/md/fifty-l0 --fail /dev/vdb; r mdadm --detail --test /dev/md/fifty; r mdadm --detail --test /dev/md/fifty-l0; r mdadm /dev/md/fifty-l0 --fail /dev/vdc; r mdadm --detail --test /dev/md/fifty-l0; r mdadm --detail --test /dev/md/fifty; s 'cat /proc/mdstat; dd if=/dev/md/fifty of=/dev/null bs=1M count=50 iflag=direct'
mdadm --stop /dev/md/fifty; mdadm --stop /dev/md/fifty-l0; mdadm --stop /dev/md/fifty-l1; z /dev/vd{b,c,d,e,f,g}
h "RAID 60 = 2 x RAID6(4) under RAID0"
r mdadm --create /dev/md/sixty-l0 --run --level=6 --raid-devices=4 --chunk=64 --bitmap=internal /dev/vd{b,c,d,e}
r mdadm --create /dev/md/sixty-l1 --run --level=6 --raid-devices=4 --chunk=64 --bitmap=internal /dev/vd{f,g,h,i}
r mdadm --create /dev/md/sixty --level=0 --raid-devices=2 --chunk=128 /dev/md/sixty-l0 /dev/md/sixty-l1
r cat /proc/mdstat; w; mdadm --stop --scan;mdadm --stop --scan; z /dev/vd{b,c,d,e,f,g,h,i}
h "mdadm as non-root"; U="setpriv --reuid=65534 --regid=65534 --clear-groups"
r $U mdadm --detail /dev/md0; r $U mdadm --examine /dev/vdb; r $U cat /proc/mdstat
