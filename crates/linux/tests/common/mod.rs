//! Test support: a synthetic sysfs builder, and a loader that turns the
//! capture logs written by `lab/capture-proxmox.sh` into an in-memory root.
#![allow(dead_code)]
use dockhand_linux::MemoryRoot;
use std::collections::BTreeMap;

pub const SATA: &str = "/sys/devices/pci0000:00/0000:00:1f.2/ata1/host0/target0:0:0/0:0:0:0";
pub const USB: &str = "/sys/devices/pci0000:00/0000:00:08.1/0000:03:00.3/usb3/3-2/3-2:1.0/host2/target2:0:0/2:0:0:0";
pub const NVME0: &str = "/sys/devices/pci0000:c0/0000:c0:01.3/0000:c3:00.0/nvme/nvme0";
pub const NVME1: &str = "/sys/devices/pci0000:c0/0000:c0:01.4/0000:c4:00.0/nvme/nvme1";

pub struct Tree {
    pub root: MemoryRoot,
}

impl Tree {
    pub fn new() -> Self {
        let mut root = MemoryRoot::new();
        root.file("/proc/self/mountinfo", "").file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        Self { root }
    }

    fn node(&mut self, dir: &str, kname: &str, dev: &str, size_512: u64) {
        self.root
            .file(&format!("{dir}/dev"), &format!("{dev}\n"))
            .file(&format!("{dir}/size"), &format!("{size_512}\n"))
            .file(&format!("{dir}/alignment_offset"), "0\n")
            .link(&format!("/sys/class/block/{kname}"), dir);
    }

    /// A whole disk under `device_dir`, laid out as SCSI and virtio do
    /// (`<device>/block/<kname>`) or as NVMe does (`<controller>/<kname>`).
    pub fn disk(
        &mut self,
        kname: &str,
        dev: &str,
        device_dir: &str,
        size_512: u64,
        logical: u32,
        physical: u32,
    ) -> String {
        let dir = if kname.starts_with("nvme") {
            format!("{device_dir}/{kname}")
        } else {
            format!("{device_dir}/block/{kname}")
        };
        self.node(&dir, kname, dev, size_512);
        self.root
            .file(&format!("{dir}/queue/logical_block_size"), &format!("{logical}\n"))
            .file(&format!("{dir}/queue/physical_block_size"), &format!("{physical}\n"))
            .file(&format!("{dir}/queue/rotational"), "0\n")
            .file(&format!("{dir}/removable"), "0\n")
            .link(&format!("{dir}/device"), device_dir)
            .link(&format!("/sys/block/{kname}"), &dir);
        dir
    }

    /// A virtual node such as md127 or dm-0.
    pub fn virtual_node(&mut self, kname: &str, dev: &str, size_512: u64) -> String {
        let dir = format!("/sys/devices/virtual/block/{kname}");
        self.node(&dir, kname, dev, size_512);
        self.root
            .file(&format!("{dir}/queue/logical_block_size"), "512\n")
            .file(&format!("{dir}/queue/physical_block_size"), "512\n")
            .link(&format!("/sys/block/{kname}"), &dir);
        dir
    }

    pub fn partition(&mut self, disk_dir: &str, kname: &str, dev: &str, number: u32, start_512: u64, size_512: u64) {
        let dir = format!("{disk_dir}/{kname}");
        self.node(&dir, kname, dev, size_512);
        self.root
            .file(&format!("{dir}/partition"), &format!("{number}\n"))
            .file(&format!("{dir}/start"), &format!("{start_512}\n"));
    }

    /// Records `holder` as built on `slave`, in both directions.
    pub fn holds(&mut self, holder: &str, slave: &str) {
        self.root
            .file(&format!("/sys/class/block/{slave}/holders/{holder}"), "")
            .file(&format!("/sys/class/block/{holder}/slaves/{slave}"), "");
    }

    /// udev's record: `links` are relative to /dev, `properties` are `KEY=value`.
    pub fn udev(&mut self, dev: &str, links: &[&str], properties: &[&str]) {
        let mut text: String = links.iter().map(|l| format!("S:{l}\n")).collect();
        text.extend(properties.iter().map(|p| format!("E:{p}\n")));
        self.root.file(&format!("/run/udev/data/b{dev}"), &text);
    }
}

/// The sections of a capture log: `$ command`, its output, then `[exit N]`.
pub fn sections(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(command) = line.strip_prefix("$ ") {
            out.push((command.to_owned(), String::new()));
        } else if let Some((_, body)) = out.last_mut()
            && !line.starts_with("[exit ")
        {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

pub fn fixture(relative: &str) -> String {
    let path = format!("{}/../../fixtures/{relative}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Pulls `"key": "value"` out of one line of pretty-printed JSON.
fn json_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.trim().strip_prefix(&format!("\"{key}\": \""))?.split('"').next()
}

/// Builds a root from a capture directory. The capture has no `dev` files and
/// no mountinfo, so device numbers come from the udevadm sections and mounts
/// from the findmnt section. Nothing else is invented.
pub fn capture_root(dir: &str) -> MemoryRoot {
    let mut root = MemoryRoot::new();
    let sysfs = sections(&fixture(&format!("{dir}/sysfs.log")));
    let mut dirs: BTreeMap<String, String> = BTreeMap::new();
    for line in sysfs[0].1.lines() {
        let Some((kname, path)) = line.split_once(' ') else { continue };
        dirs.insert(kname.to_owned(), path.to_owned());
        root.link(&format!("/sys/block/{kname}"), path).link(&format!("/sys/class/block/{kname}"), path);
        if let Some((device, _)) = path.split_once("/block/").filter(|_| !path.contains("/virtual/")) {
            root.link(&format!("{path}/device"), device);
        }
    }
    for line in sysfs[1].1.lines() {
        let mut words = line.splitn(3, ' ');
        let (Some(kname), Some(attribute)) = (words.next(), words.next()) else { continue };
        let value = words.next().unwrap_or("");
        if !dirs.contains_key(kname) {
            // A partition: it lives below the disk whose name it extends.
            let parent = dirs.keys().filter(|d| kname.starts_with(d.as_str())).max_by_key(|d| d.len()).cloned();
            let path = format!("{}/{kname}", dirs[&parent.expect("a partition has a parent disk")]);
            root.link(&format!("/sys/class/block/{kname}"), &path);
            dirs.insert(kname.to_owned(), path);
        }
        let dir = &dirs[kname];
        match attribute {
            "holders" | "slaves" => {
                for other in value.split_whitespace() {
                    root.file(&format!("{dir}/{attribute}/{other}"), "");
                }
            }
            _ => drop(root.file(&format!("{dir}/{attribute}"), &format!("{value}\n"))),
        }
    }
    for (command, body) in sections(&fixture(&format!("{dir}/udev-properties.log"))) {
        let kname = command.rsplit('/').next().unwrap_or("");
        let number = |key: &str| body.lines().find_map(|l| l.strip_prefix(key)).unwrap_or("?").to_owned();
        if let Some(dir) = dirs.get(kname) {
            root.file(&format!("{dir}/dev"), &format!("{}:{}\n", number("MAJOR="), number("MINOR=")));
        }
    }
    for (command, body) in sections(&fixture(&format!("{dir}/udev-data.log"))) {
        root.file(command.strip_prefix("cat ").expect("a cat section"), &body);
    }
    for (command, body) in sections(&fixture(&format!("{dir}/block.log"))) {
        if command == "cat /proc/swaps" {
            root.file("/proc/swaps", &body);
        } else if command.starts_with("findmnt") {
            let mut mountinfo = String::new();
            let mut target = "";
            let mut source = "";
            let mut fstype = "";
            for line in body.lines() {
                target = json_field(line, "target").unwrap_or(target);
                source = json_field(line, "source").unwrap_or(source);
                fstype = json_field(line, "fstype").unwrap_or(fstype);
                if let Some(dev) = json_field(line, "maj:min") {
                    mountinfo.push_str(&format!("1 1 {dev} / {target} rw - {fstype} {source} rw\n"));
                }
            }
            root.file("/proc/self/mountinfo", &mountinfo);
        }
    }
    for (command, body) in sections(&fixture(&format!("{dir}/identity.log"))) {
        match command.as_str() {
            "uname -r" => drop(root.file("/proc/sys/kernel/osrelease", &body)),
            "cat /etc/os-release" => drop(root.file("/etc/os-release", &body)),
            _ => {}
        }
    }
    root
}
