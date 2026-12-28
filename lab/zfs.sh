h "ZFS MODULE STATE"; s 'ls -d /sys/module/zfs; modinfo -F version zfs'; r zfs version; r zpool list; r zpool status
if [ -d /zmod ]; then for d in /zmod/*.deb; do dpkg-deb -x $d /; done; depmod; echo "(module package now installed)"; fi
r modprobe zfs; r cat /sys/module/zfs/version; r zfs version
U="setpriv --reuid=65534 --regid=65534 --clear-groups"
O="-o ashift=12 -O mountpoint=none"
d(){ zpool destroy t 2>/dev/null; for x in b c d e f g h i j k l; do zpool labelclear -f /dev/vd${x}1 >/dev/null 2>&1; wipefs -aq /dev/vd$x; done; }
h "DRY RUN"; r zpool create -n $O t raidz2 /dev/vd{b,c,d,e,f,g,h,i}; r $U zpool create -n $O t raidz2 /dev/vd{b,c,d,e,f,g,h,i}; r $U zpool list
h "LAYOUTS"
r zpool create $O t /dev/vdb /dev/vdc; r zpool list -v -H -p t; d
r zpool create $O t mirror /dev/vd{b,c,d}; r zpool list -v -H -p t; d
r zpool create $O t mirror /dev/vd{b,c} mirror /dev/vd{d,e} mirror /dev/vd{f,g} mirror /dev/vd{h,i}; r zpool status -P t; r zpool list -v -H -p -P t; d
for z in raidz1 raidz2 raidz3; do r zpool create $O t $z /dev/vd{b,c,d,e,f,g,h,i}; r zpool list -H -p -o name,size,alloc,free,health t; r zfs list -H -p -o name,used,avail t; d; done
echo "--- striped raidz1 (RAID50 analog) / raidz2 (RAID60 analog)"
r zpool create $O t raidz1 /dev/vd{b,c,d} raidz1 /dev/vd{e,f,g}; r zpool status t; d
r zpool create $O t raidz2 /dev/vd{b,c,d,e} raidz2 /dev/vd{f,g,h,i}; r zpool status t; d
echo "--- draid"; r zpool create $O t draid2:4d:8c:1s /dev/vd{b,c,d,e,f,g,h,i}; r zpool status t; d
echo "--- mismatched replication refused without -f"; r zpool create $O t mirror /dev/vd{b,c} raidz1 /dev/vd{d,e,f}; d; r zpool create $O t raidz1 /dev/vd{b,c,d} raidz1 /dev/vd{e,f,g,h}; d; r zpool create $O t mirror /dev/vd{b,c} raidz2 /dev/vd{d,e,f,g}; d
echo "--- in-use/foreign signature refused without -f"; mkfs.ext4 -qF /dev/vdb; r zpool create $O t mirror /dev/vd{b,c}; d
echo "--- support classes"; r zpool create $O t mirror /dev/vd{b,c} mirror /dev/vd{d,e} log mirror /dev/vd{f,g} special mirror /dev/vd{h,i} cache /dev/vdj spare /dev/vdk; r zpool status -P t; r zpool list -v -H -p t
echo "--- special without redundancy"; d; r zpool create $O t mirror /dev/vd{b,c} special /dev/vdd; d
h "LIFECYCLE"; r zpool create $O t mirror /dev/vd{b,c}
r zfs create -o mountpoint=/mnt/t -o compression=lz4 t/data; dd if=/dev/urandom of=/mnt/t/f bs=1M count=30 2>/dev/null
r zpool add -n t mirror /dev/vd{d,e}; r zpool add t mirror /dev/vd{d,e}; r zpool add t /dev/vdf
r zpool attach t vdb /dev/vdf; r zpool wait -t resilver t; r zpool detach t vdf
r zpool offline t vdb; r zpool status -x t; r zpool online t vdb; r zpool replace t vdc /dev/vdg; r zpool wait -t resilver t; r zpool wait -t replace t; r zpool status t
r zpool scrub t; r zpool scrub -p t; r zpool scrub t; r zpool wait -t scrub t; r zpool trim t; r zpool initialize t; r zpool wait -t initialize t
r zpool checkpoint t; r zpool get -H -p checkpoint t; r zpool checkpoint -d t; 
r zpool remove -n t mirror-1; r zpool remove t mirror-1; r zpool wait -t remove t; r zpool status t
r zfs snapshot -r t@a; r zfs hold keep t/data@a; r zfs destroy t/data@a; r zfs release keep t/data@a; r zfs bookmark t/data@a t/data#a; r zfs clone t/data@a t/clone; r zfs promote t/clone; r zfs list -H -p -t all -o name,used,avail,refer,mountpoint
s 'zfs send -n -v -P t/clone@a'; s 'zfs send t/clone@a | zfs receive -u t/recv'; r zfs destroy -n -v -p -r t/recv; r zfs destroy -r t/recv
r zfs rollback t/clone@a; r zfs get -H -p -o property,value,source compression,recordsize,mountpoint,used t/data
s 'echo passw0rd-x | zfs create -o encryption=on -o keyformat=passphrase -o keylocation=prompt t/enc'
r zpool upgrade; s 'zpool upgrade -v | tail -5'; r zpool get -H -p -o property,value ashift,guid,health,capacity,fragmentation t
G=$(zpool get -H -p -o value guid t); r zpool export t; r zpool import -d /dev; r zpool import -N -d /dev $G; r zpool status t; r zpool split t t2 ; r zpool destroy t; r zpool import -D -d /dev; d
h "RAIDZ EXPANSION"; r zpool create $O t raidz1 /dev/vd{b,c,d}; r zpool attach t raidz1-0 /dev/vde; r zpool wait -t raidz_expand t; r zpool status t; d
h "JSON"; r zpool create $O t mirror /dev/vd{b,c} mirror /dev/vd{d,e}; r zpool status -j --json-int t; r zpool list -j --json-int -v t; r zfs list -j --json-int; d
