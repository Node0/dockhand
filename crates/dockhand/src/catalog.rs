//! `dockhand catalog`: the capability matrix. Planned entries are shown with
//! their status, so nobody has to wonder whether a feature was forgotten.
use dockhand_core::catalog::Catalog;

pub fn table() -> String {
    let all = Catalog::all();
    let mut out = format!("{:<26} {:<12} {:<10} {:<4} {}\n", "OPERATION", "HAZARD", "STATUS", "LAB", "WHAT IT DOES");
    for op in &all {
        let lab = if op.lab { "yes" } else { "" };
        let scope = op.scope.map(|s| format!(" [{s}]")).unwrap_or_default();
        out.push_str(&format!(
            "{:<26} {:<12} {:<10} {:<4} {}{scope}\n",
            op.name,
            op.hazard.name(),
            op.status.name(),
            lab,
            op.does
        ));
    }
    let count = |status: &str| all.iter().filter(|op| op.status.name() == status).count();
    out.push_str(&format!(
        "\n{} operations: {} planned, {} simulated, {} lab_verified.\n",
        all.len(),
        count("planned"),
        count("simulated"),
        count("lab_verified")
    ));
    out.push_str("LAB marks operations exercised in lab VMs with captured output. None is live: live writes need lab_verified on the running platform.\n");
    out
}
