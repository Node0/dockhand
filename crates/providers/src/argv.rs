//! Argument vectors. Every command Dockhand can display or launch is built
//! here from a typed action: no shell interpolation, no arbitrary switches,
//! no auto-yes, and no sudo (DH-15).
use dockhand_core::layout::{Consistency, MdLevel, PoolSpec, Vdev};
use dockhand_core::plan::{Action, Lowering, PlanDevice};

/// Everything `mdadm --create` is given.
#[derive(Debug, Clone, Copy)]
pub struct MdCreate<'a> {
    pub name: &'a str,
    pub level: MdLevel,
    pub chunk_bytes: Option<u64>,
    pub metadata: &'a str,
    pub consistency: &'a Consistency,
    pub devices: &'a [PlanDevice],
    pub spares: &'a [PlanDevice],
    pub journal_path: Option<&'a str>,
}

/// The one lowering from typed actions to commands.
pub struct Argv;

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

impl Argv {
    /// `mdadm --create`. Never passes `--run`: with stdin closed, mdadm then
    /// aborts when it finds an existing signature, which is a second line of
    /// defense behind Dockhand's own probe (E-9). Always passes `--metadata`,
    /// and states the consistency choice for every level with redundancy,
    /// because defaults and prompts differ between versions (E-19). T-15.
    pub fn md_create(create: &MdCreate<'_>) -> Vec<String> {
        let MdCreate { name, level, chunk_bytes, metadata, consistency, devices, spares, journal_path } = *create;
        let mut argv = strings(&["mdadm", "--create"]);
        argv.push(format!("/dev/md/{name}"));
        argv.push(format!("--level={}", level.mdadm_value()));
        argv.push(format!("--raid-devices={}", devices.len()));
        if let Some(chunk) = chunk_bytes {
            argv.push(format!("--chunk={}", chunk / 1024));
        }
        if let MdLevel::Raid10(layout) = level {
            argv.push(format!("--layout={}", layout.mdadm_value()));
        }
        argv.push(format!("--metadata={metadata}"));
        match consistency {
            Consistency::NotApplicable => {}
            Consistency::BitmapInternal => argv.push("--bitmap=internal".to_owned()),
            Consistency::BitmapNone => argv.push("--bitmap=none".to_owned()),
            Consistency::PartialParityLog => argv.push("--consistency-policy=ppl".to_owned()),
            Consistency::Journal(_) => {
                argv.push(format!("--write-journal={}", journal_path.unwrap_or_default()));
            }
        }
        if !spares.is_empty() {
            argv.push(format!("--spare-devices={}", spares.len()));
        }
        argv.extend(devices.iter().chain(spares).map(PlanDevice::shown));
        argv
    }

    /// `zpool create`. The pool root keeps mountpoint=none; compression starts
    /// at lz4 and dedup stays off; the compatibility property makes the pool
    /// importable on both LTS releases when asked (DH-11, DH-20).
    pub fn zpool_create(spec: &PoolSpec, vdev_paths: &[Vec<String>]) -> Vec<String> {
        let mut argv = strings(&["zpool", "create", "-o"]);
        argv.push(format!("ashift={}", spec.ashift));
        if let Some(set) = spec.portability.compatibility() {
            argv.extend(["-o".to_owned(), format!("compatibility={set}")]);
        }
        argv.extend(strings(&["-O", "mountpoint=none", "-O", "compression=lz4"]));
        argv.push(spec.name.clone());
        let mut paths = vdev_paths.iter();
        let mut class = |keyword: Option<&str>, vdevs: &[Vdev], argv: &mut Vec<String>| {
            for (index, vdev) in vdevs.iter().enumerate() {
                if index == 0 {
                    argv.extend(keyword.map(str::to_owned));
                }
                argv.extend(vdev.zpool_keyword());
                argv.extend(paths.next().cloned().unwrap_or_default());
            }
        };
        class(None, &spec.data, &mut argv);
        class(Some("special"), &spec.special, &mut argv);
        class(Some("dedup"), &spec.dedup, &mut argv);
        class(Some("log"), &spec.logs, &mut argv);
        for keyword in ["cache", "spare"] {
            let devices = paths.next().cloned().unwrap_or_default();
            if !devices.is_empty() {
                argv.push(keyword.to_owned());
                argv.extend(devices);
            }
        }
        argv
    }
}

impl Lowering for Argv {
    fn argv(&self, action: &Action) -> Vec<Vec<String>> {
        match action {
            // Dockhand writes GPT itself; there is no external command.
            Action::GptInitialize { .. } | Action::GptAddPartition { .. } => Vec::new(),
            Action::MdCreate { name, level, chunk_bytes, metadata, consistency, devices, spares } => {
                vec![Self::md_create(&MdCreate {
                    name,
                    level: *level,
                    chunk_bytes: *chunk_bytes,
                    metadata: metadata.mdadm_value(),
                    consistency,
                    devices,
                    spares,
                    journal_path: None,
                })]
            }
            Action::MkfsExt4 { path, label, .. } => vec![strings(&["mkfs.ext4", "-L", label, path])],
            Action::Mount { path, mountpoint, options, .. } => {
                vec![strings(&["mount", "-o", options, path, mountpoint])]
            }
            Action::ZpoolCreate { spec, vdev_paths } => vec![Self::zpool_create(spec, vdev_paths)],
            Action::ZfsCreate { dataset, mountpoint, properties } => {
                let mut argv = strings(&["zfs", "create", "-o"]);
                argv.push(format!("mountpoint={mountpoint}"));
                for (key, value) in properties {
                    argv.extend(["-o".to_owned(), format!("{key}={value}")]);
                }
                argv.push(dataset.clone());
                vec![argv]
            }
            Action::ZpoolExport { name, .. } => vec![strings(&["zpool", "export", name])],
            Action::Display { argv, .. } => vec![argv.clone()],
        }
    }
}
