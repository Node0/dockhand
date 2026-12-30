//! The root reader. It answers a closed list of questions, and nothing else.
//! A request names an inventory identity, never a path. Answers are parsed,
//! typed, and stripped of credentials before they cross the socket: DH-16, DH-17.
use crate::parse::{BlkidProbe, ExamineExport, ImportScan};
use dockhand_core::ids::{DeviceRef, Generation};
use dockhand_core::pve::GuestKind;
use dockhand_core::pve::PveView;
use dockhand_core::rootreq::{RootAnswer, RootRequest};
use dockhand_proxmox::{ClusterFs, FileRead, GuestFile, NodeName, ProductEvidence, PveEvidence};
use std::collections::BTreeSet;

/// The commands the root half may launch. A closed list of observations. None
/// of them is a Proxmox tool: asking Proxmox for status can import a pool (S-7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootProbe {
    BlkidProbe { path: String },
    MdadmExamine { path: String },
    ZpoolImportScan,
}

impl RootProbe {
    pub fn argv(&self) -> Vec<String> {
        let strings = |parts: &[&str]| parts.iter().map(|p| (*p).to_owned()).collect();
        match self {
            RootProbe::BlkidProbe { path } => strings(&["blkid", "-p", "-o", "export", path]),
            RootProbe::MdadmExamine { path } => strings(&["mdadm", "--examine", "--export", path]),
            RootProbe::ZpoolImportScan => strings(&["zpool", "import"]),
        }
    }
}

/// What the root reader needs from the system it runs on. The real
/// implementation is `RootSystem`; tests supply their own.
pub trait RootHost {
    /// The inventory generation the root half itself scanned.
    fn generation(&self) -> Generation;
    /// The device path of an inventory identity, from the root half's own
    /// scan. `None` for an identity that is not in the inventory.
    fn device_path(&self, device: &DeviceRef) -> Option<String>;
    /// Reads one file of the Proxmox configuration by its name relative to
    /// the configuration directory. Only names on the reader's own allowlist
    /// are ever asked for.
    fn read_config(&self, relative: &str) -> FileRead;
    /// The numbers of the guest configuration files present for this node.
    fn guest_numbers(&self, kind: GuestKind) -> Vec<u32>;
    fn read_boot_uuids(&self) -> FileRead;
    fn product(&self) -> ProductEvidence;
    fn cluster_fs(&self) -> ClusterFs;
    fn node(&self) -> NodeName;
    fn running_guests(&self) -> BTreeSet<u32>;
    /// Runs one observation. `None` exit means it timed out or could not start.
    fn run(&self, probe: &RootProbe) -> (Option<i32>, String);
}

pub struct RootReader;

impl RootReader {
    /// The relative name of a guest's configuration. Built from a number, so
    /// it cannot name anything else.
    pub fn guest_file(kind: GuestKind, vmid: u32) -> String {
        match kind {
            GuestKind::Vm => format!("qemu-server/{vmid}.conf"),
            GuestKind::Container => format!("lxc/{vmid}.conf"),
        }
    }

    fn pve(host: &dyn RootHost) -> PveView {
        let mut guests = Vec::new();
        for kind in [GuestKind::Vm, GuestKind::Container] {
            for vmid in host.guest_numbers(kind) {
                guests.push(GuestFile { vmid, kind, read: host.read_config(&Self::guest_file(kind, vmid)) });
            }
        }
        PveEvidence {
            product: host.product(),
            cluster_fs: host.cluster_fs(),
            node: host.node(),
            storage_cfg: host.read_config("storage.cfg"),
            pci_mappings: host.read_config("mapping/pci.cfg"),
            guests,
            boot_uuids: host.read_boot_uuids(),
            running: host.running_guests(),
        }
        .decide()
    }

    fn pve_answer(host: &dyn RootHost) -> RootAnswer {
        match Self::pve(host) {
            PveView::Read(config) => RootAnswer::Pve(config),
            PveView::Unreadable(why) => RootAnswer::PveUnreadable(why),
            PveView::NotProxmox => RootAnswer::Refused { reason: "this host is not Proxmox VE".to_owned() },
        }
    }

    fn path(host: &dyn RootHost, generation: Generation, device: &DeviceRef) -> Result<String, RootAnswer> {
        if generation != host.generation() {
            return Err(RootAnswer::Refused { reason: "the request names a stale inventory generation".to_owned() });
        }
        host.device_path(device)
            .ok_or(RootAnswer::Refused { reason: "that identity is not in the inventory".to_owned() })
    }

    /// Answers one typed request.
    pub fn answer(host: &dyn RootHost, request: &RootRequest) -> RootAnswer {
        match request {
            // The three Proxmox questions read the same files and give one typed answer.
            RootRequest::PveStorage | RootRequest::PveGuests | RootRequest::PveBootUuids => Self::pve_answer(host),
            RootRequest::ProbeSignatures { generation, device } => match Self::path(host, *generation, device) {
                Err(refusal) => refusal,
                Ok(path) => {
                    let (exit, output) = host.run(&RootProbe::BlkidProbe { path });
                    match BlkidProbe::parse(exit, &output) {
                        Ok(signatures) => RootAnswer::Signatures(signatures),
                        Err(reason) => RootAnswer::Refused { reason },
                    }
                }
            },
            RootRequest::ExamineMember { generation, device } => match Self::path(host, *generation, device) {
                Err(refusal) => refusal,
                Ok(path) => {
                    let (exit, output) = host.run(&RootProbe::MdadmExamine { path });
                    match ExamineExport::parse(exit, &output) {
                        Ok(member) => RootAnswer::Member(member),
                        Err(reason) => RootAnswer::Refused { reason },
                    }
                }
            },
            RootRequest::ImportScan => {
                let (exit, output) = host.run(&RootProbe::ZpoolImportScan);
                match ImportScan::parse(exit, &output) {
                    Ok(pools) => RootAnswer::Importable(pools),
                    Err(reason) => RootAnswer::Refused { reason },
                }
            }
        }
    }

    /// Answers one request as it arrives on the socket: a line of JSON.
    /// Anything that is not exactly one of the known requests is refused,
    /// including a request that carries a path or any extra field: T-71.
    pub fn answer_line(host: &dyn RootHost, line: &str) -> String {
        let unknown = || RootAnswer::Refused { reason: "unknown request".to_owned() };
        // The keys are checked by hand: a request may carry exactly the fields
        // its kind defines. In particular nothing may smuggle in a path.
        let keys_ok = serde_json::from_str::<serde_json::Value>(line).ok().and_then(|value| {
            let object = value.as_object()?;
            let takes_device = matches!(object.get("request")?.as_str()?, "probe_signatures" | "examine_member");
            let allowed: &[&str] = if takes_device { &["request", "generation", "device"] } else { &["request"] };
            Some(object.keys().all(|key| allowed.contains(&key.as_str())))
        });
        let answer = match (keys_ok, serde_json::from_str::<RootRequest>(line)) {
            (Some(true), Ok(request)) => Self::answer(host, &request),
            _ => unknown(),
        };
        serde_json::to_string(&answer)
            .unwrap_or_else(|_| "{\"answer\":\"refused\",\"reason\":\"encoding failed\"}".to_owned())
    }
}
