r(){ echo "\$ $*"; timeout 90 "$@" </dev/null 2>&1; local e=$?; echo "[exit $e]"; if [ $e = 0 ] && { [ "$2" = --create ] || [ "$2" = --assemble ]; }; then local i=0; while [ ! -b "$3" ] && [ $i -lt 80 ]; do sleep 1; i=$((i+1)); done; [ $i -gt 0 ] && echo "(link $3 absent at exit 0; present after ${i}s: $([ -b $3 ] && echo yes || echo NO))"; fi; echo; }
s(){ echo "\$ $1"; timeout 90 bash -c "$1" </dev/null 2>&1; echo "[exit $?]"; echo; }
w(){ for i in $(seq 60); do grep -qE 'resync|recovery|reshape|check' /proc/mdstat || return; sleep 1; done; }
z(){ mdadm --zero-superblock "$@" >/dev/null 2>&1; for d in "$@"; do wipefs -aq $d; done; }
h(){ echo; echo "=================== $*"; }
for d in /zmod/*.deb; do dpkg-deb -x $d /; done; depmod; modprobe zfs
O="-o ashift=12"
zpool create $O -o compatibility=openzfs-2.1-linux -O mountpoint=none tank mirror /dev/disk/by-id/virtio-LAB-01 /dev/disk/by-id/virtio-LAB-02
zfs create -o mountpoint=/tank/guests tank/guests; zfs create tank/guests/subvol-101-disk-0; zfs create -s -V 64M tank/guests/vm-102-disk-0; zpool create $O hot /dev/vdd /dev/vde /dev/vdf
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
echo "\$ bash /capture-proxmox.sh /run/cap"; time bash /capture-proxmox.sh /run/cap; echo "[exit $?]"
s 'find / -xdev -newer /tmp/marker \( -type f -o -type d \) | head -30'
s 'find /tmp /etc -newer /tmp/marker -not -name "sums*" | head'
for x in j k l m; do dd if=/dev/vd$x bs=1M iflag=direct 2>/dev/null | sha256sum | sed "s/-/vd$x/"; done > /tmp/sums2; s 'cmp /tmp/sums1 /tmp/sums2 && echo "idle disks byte-identical"'
s 'grep -rnoE "SECRET[A-Z]*|LAB-[0-9]+|gpu-lab|10\.9\.8\.7|AA:BB" /run/cap | head -20; echo "leaks listed above, if any"'
s 'ls -l /run/cap; cat /run/cap/SELF-CHECK.txt'
echo "=====BEGIN-CAPTURE"; tar -C /run -czf - cap | base64 -w 200; echo "=====END-CAPTURE"
s "grep -hE '^[0-9]+ .*(rootfs|rootdir)|rootdir|privileges' /run/cap/*.log | head -5"
r bash /capture-proxmox.sh /run/cap
s 'setpriv --reuid=65534 --regid=65534 --clear-groups bash /capture-proxmox.sh'

h "HOSTNAME pve"; hostname pve; sed 's/^cap block.log.*//' /capture-proxmox.sh > /c2.sh; echo "\$ capture with hostname pve"; bash /c2.sh /run/cap2; echo "[exit $?]"; s "grep -c HOST- /run/cap2/*.log; grep -hE 'pve-manager|ID_SERIAL=' /run/cap2/identity.log /run/cap2/udev-properties.log | head -4"
h "LEAK CHECK MUST FAIL CLOSED"; sed 's/^mask() .*/mask() { cat; }/' /capture-proxmox.sh > /c3.sh; bash /c3.sh /run/cap3 | tail -2; echo "[exit ${PIPESTATUS[0]}]"; s "ls -d /run/cap3"
