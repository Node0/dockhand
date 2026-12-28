#!/bin/bash
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C HOME=/root
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev 2>/dev/null; mkdir -p /dev/pts /run /tmp; mount -t tmpfs t /run; mount -t tmpfs t /tmp
modprobe -q virtio_blk; mkdir -p /run/udev; U=$(ls /usr/lib/systemd/systemd-udevd /lib/systemd/systemd-udevd 2>/dev/null | head -1); $U --daemon; udevadm trigger; udevadm settle
hostname gpu-lab; hostid >/dev/null
. /md.sh > /dev/ttyS1 2>&1
. /zfs.sh > /dev/ttyS1 2>&1
echo ALLDONE > /dev/ttyS1; sync; echo o > /proc/sysrq-trigger; sleep 20
