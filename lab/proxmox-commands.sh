r(){ echo "\$ $*"; timeout 90 "$@" </dev/null 2>&1; local e=$?; echo "[exit $e]"; if [ $e = 0 ] && { [ "$2" = --create ] || [ "$2" = --assemble ]; }; then local i=0; while [ ! -b "$3" ] && [ $i -lt 80 ]; do sleep 1; i=$((i+1)); done; [ $i -gt 0 ] && echo "(link $3 absent at exit 0; present after ${i}s: $([ -b $3 ] && echo yes || echo NO))"; fi; echo; }
s(){ echo "\$ $1"; timeout 90 bash -c "$1" </dev/null 2>&1; echo "[exit $?]"; echo; }
w(){ for i in $(seq 60); do grep -qE 'resync|recovery|reshape|check' /proc/mdstat || return; sleep 1; done; }
z(){ mdadm --zero-superblock "$@" >/dev/null 2>&1; for d in "$@"; do wipefs -aq $d; done; }
h(){ echo; echo "=================== $*"; }
for d in /zmod/*.deb; do dpkg-deb -x $d /; done; depmod; modprobe zfs
O="-o ashift=12"; W(){ wipefs -aq "$@"; }
h "PROXMOX COMMANDS RE-ENACTED"; r uname -r; r zfs version
r zpool create $O -o compatibility=openzfs-2.1-linux -O mountpoint=none -O compression=lz4 tank mirror /dev/disk/by-id/virtio-LAB-01 /dev/disk/by-id/virtio-LAB-02
echo "--- container volume directly under a mountpoint=none root (S: zfs_create_subvol)"
r zfs create -o acltype=posixacl -o xattr=sa -o refquota=65536k tank/subvol-100-disk-0
r zfs get -H -o property,value,source mountpoint,mounted tank/subvol-100-disk-0
r zfs mount tank/subvol-100-disk-0
echo "--- same volume under a child dataset with a real mountpoint"
r zfs create -o mountpoint=/tank/guests tank/guests
r zfs create -o acltype=posixacl -o xattr=sa -o refquota=65536k tank/guests/subvol-101-disk-0
r zfs get -H -o property,value,source mountpoint,mounted tank/guests/subvol-101-disk-0
echo "--- VM disk is a zvol and works under either"
r zfs create -s -V 64M tank/vm-102-disk-0; udevadm settle; r ls -l /dev/zvol/tank/vm-102-disk-0
echo "--- export while a zvol is open"
exportopen(){ sleep 400 9</dev/zvol/tank/vm-102-disk-0 & H=$!; sleep 1; echo "\$ zpool export tank   (zvol held open by pid $H)"; zpool export tank >/tmp/ex 2>&1 </dev/null & P=$!
for i in $(seq 40); do kill -0 $P 2>/dev/null || break; sleep 1; done
if kill -0 $P 2>/dev/null; then echo "still running after 40 s, state: $(sed -n 's/^State:.//p' /proc/$P/status)"; cat /proc/$P/stack 2>/dev/null | head -8; kill -TERM $P; sleep 3; kill -0 $P 2>/dev/null && echo "SIGTERM did not end it"; kill -KILL $P; sleep 3; kill -0 $P 2>/dev/null && echo "SIGKILL did not end it"
timeout 5 zpool list -H -o name,health; echo "zpool list from another process: exit $?"; echo "closing the zvol"; kill $H; for i in $(seq 30); do kill -0 $P 2>/dev/null || break; sleep 1; done; wait $P; echo "export ended with status $? within ${i}s of the close"; else wait $P; echo "[exit $?]"; kill $H; fi; cat /tmp/ex; sleep 1; echo "pools now: $(zpool list -H -o name | tr '\n' ' ')"; }
exportopen; zpool list tank >/dev/null 2>&1 || zpool import -d /dev/disk/by-id tank
echo "--- export, then the status loop's own commands"
r zpool export tank; r zpool list -H -o name; r zpool import -d /dev/disk/by-id/ -o cachefile=none tank; r zfs mount -a; r zfs list -H -o name,mounted,mountpoint -r tank
echo "--- unmount, then zfs mount -a; and with canmount=noauto"
r zfs unmount tank/guests/subvol-101-disk-0; r zfs unmount tank/guests; r zfs mount -a; r zfs get -H -o value mounted tank/guests
r zfs set canmount=noauto tank/guests/subvol-101-disk-0; r zfs unmount tank/guests/subvol-101-disk-0; r zfs mount -a; r zfs get -H -o value mounted tank/guests/subvol-101-disk-0
zfs set canmount=on tank/guests/subvol-101-disk-0; zfs mount -a
h "EXPANSION UNDER THE PORTABLE FEATURE SET"
r zpool create $O -o compatibility=openzfs-2.1-linux -O mountpoint=none exp raidz1 /dev/vdd /dev/vde /dev/vdf; r zpool get -H -o property,value feature@raidz_expansion,compatibility exp
r zpool attach exp raidz1-0 /dev/vdg; r zpool destroy exp; W /dev/vd{d,e,f,g}
h "THREE-DISK STRIPE"; r zpool create $O -o compatibility=openzfs-2.1-linux -O mountpoint=none -O compression=lz4 hot /dev/vdd /dev/vde /dev/vdf; r zpool status -P hot; r zfs create -o mountpoint=/srv/cache hot/cache; r zpool list -H -p -o name,size,free hot
h "CAPTURE SCRIPT"
mdadm --create /dev/md/scratch --level=1 --raid-devices=2 --metadata=1.2 --bitmap=internal /dev/vd{h,i} </dev/null; w
printf '#!/bin/sh\necho pve-manager/9.3.1/lab-fake\n' > /usr/bin/pveversion; chmod +x /usr/bin/pveversion
mkdir -p /etc/pve/qemu-server /etc/pve/lxc /etc/pve/mapping /etc/pve/priv /etc/kernel
printf 'dir: local\n\tpath /var/lib/vz\n\tcontent iso,backup\n\nzfspool: tank-guests\n\tpool tank/guests\n\tcontent images,rootdir\n\tmountpoint /tank/guests\n\ncifs: nas\n\tserver 10.9.8.7\n\tshare SECRETSHARE\n\tusername SECRETUSER\n' > /etc/pve/storage.cfg
printf '#SECRETNOTE\nname: SECRETNAME\ncipassword: SECRETPW\nsshkeys: SECRETKEY\nnet0: virtio=AA:BB:CC:11:22:33,bridge=vmbr0\nscsi0: tank-guests:vm-102-disk-0,size=64M,serial=SECRETSER\nscsi1: /dev/disk/by-id/virtio-LAB-12,size=320M\nhostpci0: 0000:01:00,pcie=1\n[SECRETSNAP]\nscsi0: tank-guests:vm-102-disk-0\n' > /etc/pve/qemu-server/102.conf
printf 'arch: amd64\nhostname: SECRETCT\nrootfs: tank-guests:subvol-101-disk-0,size=64M\nmp0: /tank/guests/data,mp=/data\n' > /etc/pve/lxc/101.conf
printf 'nvme-pass\n\tdescription SECRETDESC\n\tmap id=144d:a80a,node=SECRETNODE,path=0000:01:00.0\n' > /etc/pve/mapping/pci.cfg
echo 'token SECRETTOKEN' > /etc/pve/priv/token.cfg; echo 'ABCD-1234' > /etc/kernel/proxmox-boot-uuids; chmod 640 /etc/pve/storage.cfg
echo "deb http://SECRETUSR:SECRETPASS@example.invalid/debian x main" > /etc/apt/sources.list.d/s.list
sleep 2; sync; touch /tmp/marker; sleep 2
for x in d e f j k l m; do dd if=/dev/vd$x bs=1M iflag=direct 2>/dev/null | sha256sum | sed "s/-/vd$x/"; done | grep -vE 'vd[def]' > /tmp/sums1
r bash /capture-proxmox.sh /run/cap
s 'find / -xdev -newer /tmp/marker \( -type f -o -type d \) | head -30'
s 'find /tmp /etc -newer /tmp/marker -not -name "sums*" | head'
for x in j k l m; do dd if=/dev/vd$x bs=1M iflag=direct 2>/dev/null | sha256sum | sed "s/-/vd$x/"; done > /tmp/sums2; s 'cmp /tmp/sums1 /tmp/sums2 && echo "idle disks byte-identical"'
s 'grep -rnoE "SECRET[A-Z]*|LAB-[0-9]+|gpu-lab|10\.9\.8\.7|AA:BB" /run/cap | head -20; echo "leaks listed above, if any"'
s 'ls -l /run/cap; cat /run/cap/SELF-CHECK.txt'
echo "=====BEGIN-CAPTURE"; tar -C /run -czf - cap | base64 -w 200; echo "=====END-CAPTURE"
r bash /capture-proxmox.sh /run/cap
s 'setpriv --reuid=65534 --regid=65534 --clear-groups bash /capture-proxmox.sh'
