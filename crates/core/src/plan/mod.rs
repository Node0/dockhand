//! A plan is compiled output. The user states an intent, the planner lowers it
//! to ordered steps, and each step says what it does, why that value was
//! chosen, and how success will be verified. Nothing runs that was not displayed.
mod brief;
mod render;

pub use brief::{BriefItem, BriefLine, BriefTone};
pub use render::{Lowering, RenderedPlan};

use crate::catalog::{OpId, Status};
use crate::diagnostic::{DiagCode, Diagnostic};
use crate::geometry::{DiskGeometry, Extent};
use crate::ids::{DeviceRef, DiskId, Generation, PoolGuid, StableId};
use crate::inventory::Inventory;
use crate::layout::{Consistency, MdLevel, MdMetadata, PoolSpec};
use crate::remedy::{Grade, Remedy};
use serde::Serialize;

/// A device a step names. Devices are inventory identities; the path is what
/// the plan displays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanDevice {
    Existing {
        device: DeviceRef,
        path: String,
    },
    /// An array created earlier in the same plan. It is resolved through its
    /// verified producing step and its UUID, never through a guessed path: E-4.
    Pending {
        name: String,
    },
}

impl PlanDevice {
    /// What the rendered command shows.
    pub fn shown(&self) -> String {
        match self {
            PlanDevice::Existing { path, .. } => path.clone(),
            PlanDevice::Pending { name } => format!("@{name}"),
        }
    }
}

/// One step's typed payload. Providers lower it to an argument vector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    GptInitialize {
        disk: DiskId,
        path: String,
        disk_guid: String,
        geometry: DiskGeometry,
    },
    GptAddPartition {
        disk: DiskId,
        path: String,
        number: u32,
        extent: Extent,
        type_guid: String,
        part_guid: String,
        label: String,
    },
    MdCreate {
        name: String,
        level: MdLevel,
        chunk_bytes: Option<u64>,
        metadata: MdMetadata,
        consistency: Consistency,
        devices: Vec<PlanDevice>,
        spares: Vec<PlanDevice>,
    },
    MkfsExt4 {
        device: DeviceRef,
        path: String,
        label: String,
    },
    Mount {
        device: DeviceRef,
        path: String,
        mountpoint: String,
        options: String,
    },
    ZpoolCreate {
        spec: PoolSpec,
        vdev_paths: Vec<Vec<String>>,
    },
    ZfsCreate {
        dataset: String,
        mountpoint: String,
        properties: Vec<(String, String)>,
    },
    ZpoolExport {
        pool: PoolGuid,
        name: String,
    },
    /// A line Dockhand displays and never runs: DH-19.
    Display {
        argv: Vec<String>,
        grade: Grade,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub op: OpId,
    /// The names the hazard applies to, as the user knows them.
    pub targets: Vec<String>,
    pub does: String,
    /// Names the inputs of the calculation, not a general virtue.
    pub why: String,
    pub verify: String,
    pub action: Action,
    /// The draft field that produced this step, like a source map.
    pub origin: &'static str,
}

/// Something the user must explicitly accept on the review page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Acknowledgement {
    pub key: &'static str,
    pub text: String,
}

/// Lines shown for the user to apply afterward. Dockhand never applies them: DH-13.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Afterward {
    pub title: String,
    pub lines: Vec<String>,
    pub grade: Option<Grade>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    /// Such as `create RAID 50 "fifty"  6 disks`.
    pub title: String,
    /// The capacity and survival line, when the plan creates redundancy or lacks it.
    pub summary: Option<String>,
    pub generation: Generation,
    pub steps: Vec<Step>,
    /// Notices that do not block, shown on the review page.
    pub notices: Vec<Diagnostic>,
    pub acknowledgements: Vec<Acknowledgement>,
    pub afterward: Vec<Afterward>,
    /// What each target looked like at planning time. A change invalidates the plan.
    pub fingerprints: Vec<(StableId, String)>,
}

impl Plan {
    /// Whether the targets still look as they did when the plan was made.
    /// A changed device invalidates the remaining work.
    pub fn check_fresh(&self, inventory: &Inventory) -> Result<(), Vec<Diagnostic>> {
        let mut out = Vec::new();
        for (id, expected) in &self.fingerprints {
            let now = inventory.fingerprint(id);
            if now.as_deref() != Some(expected.as_str()) {
                let name = match id {
                    StableId::Device(device) => inventory.device_label(device),
                    other => format!("{other:?}"),
                };
                out.push(
                    Diagnostic::error(
                        DiagCode::IdentityChanged,
                        format!("{name} changed after this plan was reviewed."),
                    )
                    .with_advice("The approval has expired. Review the plan again."),
                );
            }
        }
        if out.is_empty() { Ok(()) } else { Err(out) }
    }

    /// Why this plan may not run live on this host. Nothing is live until its
    /// operation is `lab_verified` for the running platform: DH-2.
    pub fn live_blockers(&self) -> Vec<Diagnostic> {
        let mut out: Vec<Diagnostic> = Vec::new();
        for step in &self.steps {
            let op = step.op.operation();
            if !matches!(op.status, Status::LabVerified(_)) && !out.iter().any(|d| d.cause.contains(op.name)) {
                out.push(Diagnostic::error(
                    DiagCode::NotLabVerified,
                    format!(
                        "{} is {} and has not been verified in the lab on this platform.",
                        op.name,
                        op.status.name()
                    ),
                ));
            }
        }
        out
    }
}

/// What a planner returns: spec section 7.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PlanOutcome {
    Ready(Box<Plan>),
    /// "You cannot do that yet, here is what to do."
    Needs {
        because: String,
        remedies: Vec<Remedy>,
    },
    Blocked {
        diagnostics: Vec<Diagnostic>,
    },
}

impl PlanOutcome {
    pub fn blocked(diagnostic: Diagnostic) -> Self {
        PlanOutcome::Blocked { diagnostics: vec![diagnostic] }
    }

    pub fn ready(self) -> Option<Plan> {
        match self {
            PlanOutcome::Ready(plan) => Some(*plan),
            _ => None,
        }
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        match self {
            PlanOutcome::Blocked { diagnostics } => diagnostics,
            _ => &[],
        }
    }

    pub fn has_code(&self, code: DiagCode) -> bool {
        self.diagnostics().iter().any(|d| d.code == code)
    }
}

impl Inventory {
    /// A short description of what a target is now: identity, size, contents,
    /// and who uses it. Compared before execution.
    pub fn fingerprint(&self, id: &StableId) -> Option<String> {
        match id {
            StableId::Device(device) => {
                let size = self.device_size(device)?;
                let signature = self.device_signature(device).map(|s| format!("{:?}/{:?}", s.kind, s.uuid));
                let holder = self.array_holding(device).map(|a| a.uuid.as_hex().to_owned());
                let serial = self.parent_disk(device).map(|d| format!("{}/{:?}", d.serial, d.wwn));
                let parts = match device {
                    DeviceRef::Disk(disk) => self.disk(disk)?.partitions.len(),
                    _ => 0,
                };
                let mounts = self.mounts_of(device).len();
                Some(format!("{serial:?} {size} {signature:?} {holder:?} {parts} {mounts}"))
            }
            StableId::Pool(guid) => {
                let pool = self.pool(*guid)?;
                Some(format!("{} {:?} {}", pool.name, pool.state, pool.vdevs.len()))
            }
            StableId::Dataset(name) => self
                .pools
                .iter()
                .flat_map(|p| &p.datasets)
                .find(|d| &d.name == name)
                .map(|d| format!("{:?} {:?} {}", d.kind, d.mountpoint, d.mounted)),
            StableId::PveStorage(_) | StableId::PveGuest(_) => Some(String::new()),
        }
    }
}
