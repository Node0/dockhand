//! The root half's view of the real system. Reads files; never asks
//! Proxmox's own tools, because their status calls activate storage (S-7).
use crate::reader::{RootHost, RootProbe};
use dockhand_core::ids::{DeviceRef, Generation};
use dockhand_core::pve::GuestKind;
use dockhand_linux::{BlockInventory, HostRoot, UdevSource};
use dockhand_proxmox::{ClusterFs, FileRead, NodeName, ProductEvidence};
use std::collections::BTreeSet;
use std::io::{ErrorKind, Read};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CONFIG_DIR: &str = "/etc/pve";

pub struct RootSystem {
    generation: Generation,
    block: Option<BlockInventory>,
    node: String,
}

impl RootSystem {
    pub fn scan(generation: u64) -> Self {
        let block = BlockInventory::read(&HostRoot::system(), UdevSource::DataFiles).ok();
        let node = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_owned();
        Self { generation: Generation(generation), block, node }
    }

    /// Only these names under the configuration directory are ever opened:
    /// the storage file, the PCI mappings, and numbered guest files of this
    /// node. Everything else, credentials included, is out of reach by construction.
    fn allowed(relative: &str) -> bool {
        if matches!(relative, "storage.cfg" | "mapping/pci.cfg") {
            return true;
        }
        ["qemu-server/", "lxc/"].iter().any(|dir| {
            relative.strip_prefix(dir).and_then(|rest| rest.strip_suffix(".conf")).is_some_and(|number| {
                !number.is_empty() && number.len() <= 9 && number.chars().all(|c| c.is_ascii_digit())
            })
        })
    }

    fn config_path(&self, relative: &str) -> String {
        if relative.contains('/') && !relative.starts_with("mapping/") {
            format!("{CONFIG_DIR}/nodes/{}/{relative}", self.node)
        } else {
            format!("{CONFIG_DIR}/{relative}")
        }
    }

    fn read(path: &str) -> FileRead {
        match std::fs::read_to_string(path) {
            Ok(text) => FileRead::Text(text),
            Err(e) if e.kind() == ErrorKind::NotFound => FileRead::Absent,
            Err(_) => FileRead::PermissionDenied,
        }
    }
}

impl RootHost for RootSystem {
    fn generation(&self) -> Generation {
        self.generation
    }

    fn device_path(&self, device: &DeviceRef) -> Option<String> {
        // The path comes from the root half's own scan, never from the request.
        let block = self.block.as_ref()?;
        block
            .device_numbers
            .keys()
            .find(|kname| block.device_ref(kname).as_ref() == Some(device))
            .map(|kname| format!("/dev/{kname}"))
    }

    fn read_config(&self, relative: &str) -> FileRead {
        if !Self::allowed(relative) {
            return FileRead::PermissionDenied;
        }
        Self::read(&self.config_path(relative))
    }

    fn guest_numbers(&self, kind: GuestKind) -> Vec<u32> {
        let dir = match kind {
            GuestKind::Vm => "qemu-server",
            GuestKind::Container => "lxc",
        };
        let Ok(entries) = std::fs::read_dir(format!("{CONFIG_DIR}/nodes/{}/{dir}", self.node)) else {
            return Vec::new();
        };
        let mut numbers: Vec<u32> =
            entries.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".conf")?.parse().ok()).collect();
        numbers.sort_unstable();
        numbers
    }

    fn read_boot_uuids(&self) -> FileRead {
        Self::read("/etc/kernel/proxmox-boot-uuids")
    }

    fn product(&self) -> ProductEvidence {
        // Proxmox VE is recognized by its installed pve-manager package.
        if std::path::Path::new("/var/lib/dpkg/info/pve-manager.list").exists() {
            ProductEvidence::ProxmoxVe
        } else {
            ProductEvidence::NotProxmoxVe
        }
    }

    fn cluster_fs(&self) -> ClusterFs {
        // An unmounted directory can look empty, and "empty" must not be read
        // as "nothing registered": T-55.
        std::fs::read_to_string("/proc/self/mountinfo")
            .map_or(ClusterFs::NotMounted, |text| ClusterFs::from_mountinfo(&text))
    }

    fn node(&self) -> NodeName {
        NodeName::Known(self.node.clone())
    }

    fn running_guests(&self) -> BTreeSet<u32> {
        let numbered = |dir: &str, suffix: &str| -> Vec<u32> {
            std::fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter_map(|e| e.file_name().to_str()?.strip_suffix(suffix)?.parse().ok())
                        .collect()
                })
                .unwrap_or_default()
        };
        numbered("/run/qemu-server", ".pid").into_iter().chain(numbered("/sys/fs/cgroup/lxc", "")).collect()
    }

    fn run(&self, probe: &RootProbe) -> (Option<i32>, String) {
        let argv = probe.argv();
        let Some(program) = ["/usr/sbin", "/sbin", "/usr/bin", "/bin"]
            .iter()
            .map(|d| format!("{d}/{}", argv[0]))
            .find(|p| std::path::Path::new(p).exists())
        else {
            return (None, String::new());
        };
        let spawned = Command::new(program)
            .args(&argv[1..])
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let Ok(mut child) = spawned else { return (None, String::new()) };
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut output = String::new();
                    if let Some(out) = child.stdout.take() {
                        let _ = out.take(1 << 20).read_to_string(&mut output);
                    }
                    if let Some(err) = child.stderr.take() {
                        let _ = err.take(1 << 16).read_to_string(&mut output);
                    }
                    return (status.code(), output);
                }
                Ok(None) if started.elapsed() > Duration::from_secs(10) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return (None, String::new());
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => return (None, String::new()),
            }
        }
    }
}
