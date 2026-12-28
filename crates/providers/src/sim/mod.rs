//! The simulation provider. It applies a reviewed plan to a synthetic
//! inventory and nothing else: fake writes change only the fixture. It is a
//! separate implementation from the live providers, and no result it produces
//! may appear as live success.
mod apply;
mod driver;
mod parts;
mod pve_stages;
mod stage;

pub use driver::Driver;
pub use stage::Stage;

use dockhand_core::diagnostic::{DiagCode, Diagnostic};
use dockhand_core::ids::{DeviceRef, DiskId};
use dockhand_core::inventory::Inventory;
use dockhand_core::lifecycle::Phase;
use dockhand_core::narrate::{LogType, Narration};
use dockhand_core::plan::Plan;
use dockhand_core::provider::Provider;
use dockhand_core::pve::PveView;

/// Things that go wrong, injected by tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The step's command fails. Later steps are skipped.
    FailStep(usize),
    /// The step does not return before its deadline. The outcome is uncertain,
    /// never "nothing happened" (DH-24).
    TimeoutStep(usize),
    /// The write succeeds but the kernel reread fails. Partial success is not
    /// permission to continue.
    RereadFails(usize),
    /// A freshly built leg exposes an old superblock (E-9).
    StaleSignatureInLeg(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepPhase {
    Verified,
    Failed,
    Partial,
    Uncertain,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResult {
    pub op: &'static str,
    pub phase: StepPhase,
    pub detail: String,
}

/// What happened when a plan was applied. Each step has its own outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Execution {
    pub phase: Phase,
    pub steps: Vec<StepResult>,
    pub diagnostics: Vec<Diagnostic>,
    pub narration: Vec<Narration>,
}

impl Execution {
    pub fn verified(&self) -> bool {
        self.phase == Phase::Verified
    }
}

pub struct SimHost {
    inventory: Inventory,
    /// One line per simulated write. Refusals must leave this empty.
    writes: Vec<String>,
    faults: Vec<Fault>,
    sequence: u64,
}

/// Simulated time is fixed, so narration and golden files are deterministic.
const SIM_TIME: &str = "2026-12-28T09:14:02Z";

impl SimHost {
    pub fn new(inventory: Inventory) -> Self {
        Self { inventory, writes: Vec::new(), faults: Vec::new(), sequence: 0 }
    }

    pub fn at(stage: Stage) -> Self {
        Self::new(stage.inventory())
    }

    pub fn inventory(&self) -> &Inventory {
        &self.inventory
    }

    pub fn writes(&self) -> &[String] {
        &self.writes
    }

    pub fn inject(&mut self, fault: Fault) {
        self.faults.push(fault);
    }

    fn narrate(log_type: LogType, subject: &str, message: String) -> Narration {
        Narration { log_type, time: SIM_TIME.to_owned(), subject: subject.to_owned(), message }
    }

    /// Applies a plan step by step. One operation at a time; a changed device
    /// or a failed step invalidates the remaining work. Writes are never replayed.
    pub fn apply(&mut self, plan: &Plan) -> Execution {
        let mut out =
            Execution { phase: Phase::Verified, steps: Vec::new(), diagnostics: Vec::new(), narration: Vec::new() };
        let skip_all = |out: &mut Execution, from: usize| {
            for step in &plan.steps[from..] {
                out.steps.push(StepResult {
                    op: step.op.name(),
                    phase: StepPhase::Skipped,
                    detail: "not started".into(),
                });
            }
        };
        // Re-probe just before launch. Drift expires the approval.
        let mut drift = plan.check_fresh(&self.inventory).err().unwrap_or_default();
        if plan.generation != self.inventory.generation && drift.is_empty() {
            drift.push(
                Diagnostic::error(DiagCode::StaleInventory, "The inventory changed after this plan was reviewed.")
                    .with_advice("Review the plan again against the current inventory."),
            );
        }
        if !drift.is_empty() {
            out.phase = Phase::Expired;
            out.narration.push(Self::narrate(
                LogType::Failure,
                "plan",
                format!("approval expired: {}", drift[0].cause),
            ));
            out.diagnostics = drift;
            skip_all(&mut out, 0);
            return out;
        }
        for (index, step) in plan.steps.iter().enumerate() {
            let name = step.op.name();
            out.narration.push(Self::narrate(LogType::Starting, name, step.does.clone()));
            let stop = |out: &mut Execution, phase: StepPhase, overall: Phase, log: LogType, detail: String| {
                out.narration.push(Self::narrate(log, name, detail.clone()));
                out.steps.push(StepResult { op: name, phase, detail });
                out.phase = overall;
            };
            if self.faults.contains(&Fault::FailStep(index)) {
                let overall = if index == 0 { Phase::Failed } else { Phase::Partial };
                stop(
                    &mut out,
                    StepPhase::Failed,
                    overall,
                    LogType::Failure,
                    "the command failed; nothing after it was started".into(),
                );
                skip_all(&mut out, index + 1);
                break;
            }
            if self.faults.contains(&Fault::TimeoutStep(index)) {
                // The command may still complete later. Reconciliation watches for it.
                let detail = "no answer before the deadline; the outcome is uncertain and the writer lock stays held";
                stop(&mut out, StepPhase::Uncertain, Phase::Uncertain, LogType::Critical, detail.into());
                out.diagnostics
                    .push(Diagnostic::error(DiagCode::Uncertain, "A step did not return. It may still complete."));
                skip_all(&mut out, index + 1);
                break;
            }
            self.sequence += 1;
            let detail = match apply::apply_action(&mut self.inventory, &step.action, self.sequence) {
                Ok(detail) => detail,
                Err(why) => {
                    let overall = if index == 0 { Phase::Failed } else { Phase::Partial };
                    out.diagnostics.push(Diagnostic::error(DiagCode::VerifyFailed, why.clone()));
                    stop(&mut out, StepPhase::Failed, overall, LogType::Failure, why);
                    skip_all(&mut out, index + 1);
                    break;
                }
            };
            self.writes.push(format!("{name}: {detail}"));
            if self.faults.contains(&Fault::RereadFails(index)) {
                let detail = "written, but the kernel did not re-read the table; this is partial success, not permission to continue";
                out.diagnostics
                    .push(Diagnostic::error(DiagCode::Partial, "The table was written but could not be re-read."));
                stop(&mut out, StepPhase::Partial, Phase::Partial, LogType::Warning, detail.into());
                skip_all(&mut out, index + 1);
                break;
            }
            let stale_leg = self.faults.iter().find_map(|f| match f {
                Fault::StaleSignatureInLeg(leg) if detail.starts_with(&format!("{leg} ")) => Some(leg.clone()),
                _ => None,
            });
            out.narration.push(Self::narrate(LogType::State, name, format!("{detail}; verified by re-reading")));
            out.steps.push(StepResult { op: name, phase: StepPhase::Verified, detail });
            if let Some(leg) = stale_leg {
                // Probe every leg after creating it. If something is found, stop: rule 5, T-14.
                out.diagnostics.push(
                    Diagnostic::error(
                        DiagCode::StaleLegSignature,
                        format!("New leg {leg} exposes an old superblock left by an earlier array."),
                    )
                    .with_advice(format!(
                        "Clear it with fs.clear_signature on {leg}, as its own reviewed operation, then continue."
                    )),
                );
                out.phase = Phase::Partial;
                out.narration.push(Self::narrate(
                    LogType::Failure,
                    name,
                    format!("stale signature inside {leg}; the outer array was not created"),
                ));
                skip_all(&mut out, index + 1);
                break;
            }
        }
        // After each operation, rescan.
        self.inventory.generation.0 += 1;
        out
    }

    /// A rescan with no change, as R does.
    pub fn refresh(&mut self) {
        self.inventory.generation.0 += 1;
    }

    /// The user swapped a drive: same slot and kernel name, new identity.
    pub fn replace_disk(&mut self, kname: &str, new_serial: &str) {
        if let Some(disk) = self.inventory.disks.iter_mut().find(|d| d.kname == kname) {
            let fresh = parts::disk(
                &format!("disk-{}", new_serial.to_lowercase()),
                kname,
                &disk.model,
                new_serial,
                disk.transport,
                disk.geometry.size_bytes,
            );
            *disk = DiskReplace::keep_bus(fresh, disk.pci_address.clone());
        }
        self.inventory.generation.0 += 1;
    }

    /// The user ran the displayed install command in another terminal.
    pub fn install_provider(&mut self, provider: Provider) {
        let ready = match provider {
            Provider::Mdadm => parts::ready(Provider::Mdadm, "4.3", None),
            Provider::Zfs => parts::ready(Provider::Zfs, "2.2.2", Some("2.2.2")),
        };
        if let Some(status) = self.inventory.providers.iter_mut().find(|p| p.provider == provider) {
            *status = ready;
        }
    }

    /// The kernel renumbered the drives after a reboot: every NVMe kernel name
    /// rotates by one. Identities do not change (DH-21).
    pub fn renumber_nvme(&mut self) {
        let names: Vec<String> =
            self.inventory.disks.iter().filter(|d| d.kname.starts_with("nvme")).map(|d| d.kname.clone()).collect();
        let mut rotated = names.clone();
        rotated.rotate_left(1);
        for disk in self.inventory.disks.iter_mut().filter(|d| d.kname.starts_with("nvme")) {
            let at = names.iter().position(|n| n == &disk.kname).unwrap_or(0);
            let new = rotated[at].clone();
            for part in &mut disk.partitions {
                part.kname = dockhand_core::planner::partition_kname(&new, part.number);
            }
            disk.kname = new;
        }
        self.inventory.generation.0 += 1;
    }

    /// The user ran `pvesm set <storage> --disable 1` in another terminal.
    pub fn pve_disable_storage(&mut self, name: &str) {
        if let PveView::Read(config) = &mut self.inventory.pve {
            config.storages.iter_mut().filter(|s| s.name == name).for_each(|s| s.enabled = false);
        }
        self.inventory.generation.0 += 1;
    }

    /// The user shut a guest down in Proxmox. Its volumes close.
    pub fn pve_stop_guest(&mut self, vmid: u32) {
        if let PveView::Read(config) = &mut self.inventory.pve {
            config.guests.iter_mut().filter(|g| g.vmid == vmid).for_each(|g| g.running = false);
        }
        let marker = format!("-{vmid}-");
        for dataset in self.inventory.pools.iter_mut().flat_map(|p| p.datasets.iter_mut()) {
            if dataset.name.contains(&marker) {
                dataset.open = false;
            }
        }
        self.inventory.generation.0 += 1;
    }

    pub fn disk_id(&self, kname: &str) -> Option<DiskId> {
        self.inventory.disks.iter().find(|d| d.kname == kname).map(|d| d.id.clone())
    }

    pub fn part_ref(&self, kname: &str) -> Option<DeviceRef> {
        self.inventory
            .disks
            .iter()
            .flat_map(|d| &d.partitions)
            .find(|p| p.kname == kname)
            .map(|p| DeviceRef::Part(p.id.clone()))
    }
}

/// Keeps the bus position when a drive is swapped in place.
struct DiskReplace;

impl DiskReplace {
    fn keep_bus(mut fresh: dockhand_core::inventory::Disk, pci: Option<String>) -> dockhand_core::inventory::Disk {
        fresh.pci_address = pci;
        fresh
    }
}
