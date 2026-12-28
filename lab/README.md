# Lab scripts

## Capturing a real Proxmox VE host

`capture-proxmox.sh` is the one script here that is meant for a real machine. It is read-only.

1. Copy it to the Proxmox VE host.
2. As root, run `bash capture-proxmox.sh`. It takes a minute or so on real hardware and prints where it wrote its output, by default under `/run`, which is memory.
3. Read through the output folder. It keeps storage names, dataset names, guest numbers, sizes, and models. It masks serials, WWNs, MAC and IPv4 addresses, and distinctive host names, and it leaves out credentials, keys, guest names, and notes.
4. Copy the folder off the host into `fixtures/proxmox-ve-9.3/`.

The most useful moments to capture are a fresh install, then after installing mdadm, then after a pool is registered and one VM and one container exist.

It scans attached disks for signatures and importable pools, so sleeping hard drives will spin up. It was tested on Ubuntu 26.04 with an invented Proxmox configuration: idle disks stayed byte-identical, no file outside its output changed, no planted secret leaked, and it deleted its own output when masking was deliberately broken. It has not yet run on a real Proxmox host.

## Everything else destroys disks

The other files are guest-side scripts that produced `fixtures/`. They destroy every disk from /dev/vdb onward. Run them only inside a throwaway VM with no host disks attached.

`init.sh` runs as the guest's init. It starts udev, sources `md.sh` and then `zfs.sh`, writes results to the second serial port, and powers off. The other scripts were swapped in as either file. `test-capture-proxmox.sh` tests the capture script against the stand-in configuration.

QEMU was started with a direct kernel boot, `init=/init.sh`, a root disk, and twelve sparse 320 MiB virtio disks. The 22.04 GA kernel has virtio_blk as a module, so its root disk was attached as IDE with a 1 MiB pad disk taking /dev/vda.

Treat this as a starting point for the privileged integration suite, not a finished harness.
