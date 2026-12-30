//! An in-memory host for tests, with a log of every probe and the identity it
//! would have run under.
use crate::facts::{ChildIdentity, CommandResult, DirEntry, HostFacts, Invoker, Probe};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedCall {
    pub probe: Probe,
    pub identity: ChildIdentity,
}

#[derive(Debug)]
pub struct FakeHost {
    invoker: Invoker,
    files: BTreeMap<String, String>,
    directories: BTreeMap<String, Vec<DirEntry>>,
    present: BTreeSet<String>,
    commands: HashMap<Probe, CommandResult>,
    calls: RefCell<Vec<RecordedCall>>,
}

impl FakeHost {
    /// An empty host: no files, and every probe fails to launch.
    pub fn new(invoker: Invoker) -> Self {
        Self {
            invoker,
            files: BTreeMap::new(),
            directories: BTreeMap::new(),
            present: BTreeSet::new(),
            commands: HashMap::new(),
            calls: RefCell::new(Vec::new()),
        }
    }

    pub fn file(&mut self, path: &str, content: &str) {
        self.files.insert(path.to_owned(), content.to_owned());
    }

    /// A path that exists but is never read, such as an executable.
    pub fn present(&mut self, path: &str) {
        self.present.insert(path.to_owned());
    }

    pub fn remove(&mut self, path: &str) {
        self.files.remove(path);
        self.present.remove(path);
        self.directories.remove(path);
    }

    /// A directory whose entries are all `age_days` old.
    pub fn directory(&mut self, path: &str, names: &[&str], age_days: u32) {
        let entries = names.iter().map(|name| DirEntry { name: (*name).to_owned(), age_days: Some(age_days) });
        self.directories.insert(path.to_owned(), entries.collect());
    }

    pub fn command(&mut self, probe: Probe, exit: i32, output: &str) {
        self.commands.insert(probe, CommandResult { exit: Some(exit), output: output.to_owned() });
    }

    pub fn timeout(&mut self, probe: Probe) {
        self.commands.insert(probe, CommandResult::not_run());
    }

    pub fn calls(&self) -> Vec<RecordedCall> {
        self.calls.borrow().clone()
    }
}

impl HostFacts for FakeHost {
    fn invoker(&self) -> Invoker {
        self.invoker
    }

    fn read_file(&self, path: &str) -> Option<String> {
        self.files.get(path).cloned()
    }

    fn list_dir(&self, path: &str) -> Option<Vec<DirEntry>> {
        self.directories.get(path).cloned()
    }

    fn path_exists(&self, path: &str) -> bool {
        self.files.contains_key(path) || self.present.contains(path) || self.directories.contains_key(path)
    }

    fn run(&self, probe: &Probe) -> CommandResult {
        self.calls.borrow_mut().push(RecordedCall { probe: probe.clone(), identity: self.invoker.child_identity() });
        self.commands.get(probe).cloned().unwrap_or_else(CommandResult::not_run)
    }
}
