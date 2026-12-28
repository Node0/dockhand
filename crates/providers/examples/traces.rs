//! Prints the traces the delivery asks for, from the simulator:
//! a stale-device rejection and a blocked Proxmox export.
use dockhand_core::plan::PlanOutcome;
use dockhand_core::planner::{Intent, Planner};
use dockhand_core::session::{Dialog, Key};
use dockhand_providers::argv::Argv;
use dockhand_providers::sim::{Driver, SimHost, Stage};

fn main() {
    println!("== Stale-device rejection ==");
    let mut host = SimHost::at(Stage::Blank);
    let disks: Vec<_> = ["nvme0n1", "nvme1n1", "nvme2n1"].iter().filter_map(|k| host.disk_id(k)).collect();
    let PlanOutcome::Ready(plan) = Planner::plan(host.inventory(), &Intent::RaidPartitions { disks }) else {
        unreachable!()
    };
    println!("reviewed: {}", plan.render(&Argv).text.lines().next().unwrap_or(""));
    println!("then: the drive in the nvme1n1 slot is replaced by one with serial LAB-NV-X");
    host.replace_disk("nvme1n1", "LAB-NV-X");
    let execution = host.apply(&plan);
    println!("phase: {:?}", execution.phase);
    for d in &execution.diagnostics {
        println!("{}", d.render());
    }
    for step in &execution.steps {
        println!("  {:<9} {}  {}", format!("{:?}", step.phase).to_lowercase(), step.op, step.detail);
    }
    for line in &execution.narration {
        println!("{}", line.line());
    }
    println!("writes recorded: {}", host.writes().len());

    println!("\n== Blocked Proxmox export ==");
    let mut host = SimHost::at(Stage::PveStorageRegistered);
    let tank = host.inventory().pool_named("tank").expect("tank").guid;
    let show = |host: &SimHost, when: &str| {
        println!("-- {when}");
        match Planner::plan(host.inventory(), &Intent::ZpoolExport { pool: tank }) {
            PlanOutcome::Blocked { diagnostics } => diagnostics.iter().for_each(|d| println!("{}", d.render())),
            PlanOutcome::Ready(plan) => print!("{}", plan.render(&Argv).text),
            PlanOutcome::Needs { because, .. } => println!("needs: {because}"),
        }
    };
    show(&host, "as found");
    host.pve_disable_storage("tank-guests");
    show(&host, "after `pvesm set tank-guests --disable 1` in another terminal");
    host.pve_stop_guest(102);
    show(&host, "after VM 102 is shut down in Proxmox");
    println!("writes recorded: {}", host.writes().len());

    keystroke_paths();
}

/// A driver that remembers what was pressed, to print the shortest paths.
struct Recorder {
    driver: Driver,
    pressed: Vec<String>,
}

impl Recorder {
    fn press(&mut self, key: Key) {
        let name = match key {
            Key::Char(c) => c.to_uppercase().to_string(),
            Key::Space => "Space".into(),
            Key::Enter => "Enter".into(),
            Key::Down => "↓".into(),
            Key::Tab => "Tab".into(),
            Key::PageDown => "PgDn".into(),
            other => format!("{other:?}"),
        };
        self.pressed.push(name);
        self.driver.press(key);
    }

    fn keys(&mut self, keys: &[Key]) {
        keys.iter().for_each(|k| self.press(*k));
    }

    fn text(&mut self, text: &str) {
        text.chars().for_each(|c| {
            self.pressed.push(c.to_string());
            self.driver.press(Key::Char(c));
        });
    }

    /// Reads every page, accepts every acknowledgement, applies, and closes or returns.
    fn approve(&mut self) {
        let Some(Dialog::Review { seen, accepted, .. }) = &self.driver.session.dialog else {
            panic!("expected a review: {:?} {:?}", self.driver.session.dialog, self.driver.session.status)
        };
        let (pages, acks) = (seen.len(), accepted.len());
        (1..pages).for_each(|_| self.press(Key::PageDown));
        (0..acks).for_each(|_| self.keys(&[Key::Tab, Key::Space]));
        self.keys(&[Key::Tab, Key::Enter, Key::Enter]);
    }

    fn report(&self, title: &str) {
        println!("\n== {title} ==\n{} keys: {}", self.pressed.len(), self.pressed.join(" "));
    }
}

fn keystroke_paths() {
    use Key::{Char, Down, Enter, Space};
    // Three blank simulated disks to a mounted cache, at 120x36.
    let mut r = Recorder { driver: Driver::new(Stage::Blank), pressed: Vec::new() };
    r.driver.session.set_review_geometry(110, 22);
    r.keys(&[Char('3'), Space, Down, Space, Down, Space, Char('w'), Enter, Char('w')]);
    r.approve();
    r.keys(&[Char('2'), Char('e')]);
    r.text("hotcache");
    r.press(Enter);
    r.text("/srv/cache");
    r.keys(&[Enter, Char('f'), Enter, Char('w')]);
    r.approve();
    r.press(Char('f'));
    r.approve();
    r.press(Char('m'));
    r.approve();
    let mounted = r.driver.inventory().mounts.iter().filter(|m| m.target == "/srv/cache").count();
    r.report(&format!("Three blank disks to a mounted cache ({mounted} mount at /srv/cache)"));

    // Eight blank simulated disks to a RAID 60.
    let mut r = Recorder { driver: Driver::new(Stage::Blank), pressed: Vec::new() };
    r.driver.session.set_review_geometry(110, 22);
    r.keys(&[Char('3'), Down, Down, Down, Down]);
    (0..8).for_each(|_| r.keys(&[Space, Down]));
    r.press(Char('l'));
    (0..11).for_each(|_| r.press(Down));
    r.keys(&[Enter, Char('w'), Enter, Char('w')]);
    r.approve();
    r.press(Char('w'));
    r.approve();
    let sixty = r.driver.inventory().array_named("cache").map(|a| (a.level.display_name(), a.slots.len()));
    let legs = r.driver.inventory().arrays.len() - 1;
    r.report(&format!("Eight blank disks to a RAID 60 (outer {sixty:?}, {legs} RAID 6 legs)"));

    // Eight blank simulated disks to a stripe of mirrors.
    let mut r = Recorder { driver: Driver::new(Stage::Blank), pressed: Vec::new() };
    r.driver.session.set_review_geometry(110, 22);
    r.keys(&[Char('4'), Down, Down, Down, Down]);
    (0..8).for_each(|_| r.keys(&[Space, Down]));
    r.keys(&[Char('l'), Down, Down, Enter, Char('w')]);
    r.approve();
    let pool = r.driver.inventory().pool_named("tank").map(|p| p.vdevs.len());
    r.report(&format!("Eight blank disks to a stripe of mirrors (pool tank, {pool:?} mirror vdevs)"));
}
