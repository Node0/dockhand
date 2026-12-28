//! Operation lifecycle. Each phase name is a claim about the world, not about
//! code that ran: spec section 9.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Drafted,
    Planned,
    Approved,
    Running,
    Verifying,
    /// Dockhand re-read the system and every postcondition held. Never
    /// "the command exited 0".
    Verified,
    Failed,
    /// A timeout, disconnect, or crash after launch. Never "nothing happened".
    Uncertain,
    Partial,
    Expired,
}

impl Phase {
    pub fn is_terminal(self) -> bool {
        matches!(self, Phase::Verified | Phase::Failed | Phase::Uncertain | Phase::Partial | Phase::Expired)
    }

    /// The transitions that exist. `Verified` is entered only from `Verifying`.
    pub fn can_become(self, next: Phase) -> bool {
        use Phase::*;
        match (self, next) {
            (Drafted, Planned) | (Planned, Approved) | (Approved, Running) | (Running, Verifying) => true,
            (Verifying, Verified) => true,
            (Planned | Approved, Expired) => true,
            (Planned | Approved, Drafted) => true, // edit or cancel returns to the draft
            (Running | Verifying, Failed | Uncertain | Partial) => true,
            _ => false,
        }
    }
}

/// One appended record. The current phase is always the fold of the records,
/// so the journal and the screen cannot disagree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    pub phase: Phase,
    pub cause: String,
    pub evidence: Vec<String>,
    /// RFC 3339, UTC.
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IllegalTransition {
    pub from: Phase,
    pub to: Phase,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lifecycle {
    records: Vec<Transition>,
}

impl Lifecycle {
    pub fn new() -> Self {
        Self::default()
    }

    /// The fold of the records.
    pub fn phase(&self) -> Phase {
        self.records.last().map_or(Phase::Drafted, |r| r.phase)
    }

    pub fn records(&self) -> &[Transition] {
        &self.records
    }

    pub fn advance(&mut self, record: Transition) -> Result<(), IllegalTransition> {
        let from = self.phase();
        if !from.can_become(record.phase) {
            return Err(IllegalTransition { from, to: record.phase });
        }
        self.records.push(record);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to(phase: Phase) -> Transition {
        Transition { phase, cause: "test".into(), evidence: vec![], time: "2026-12-28T00:00:00Z".into() }
    }

    #[test]
    fn verified_is_entered_only_from_verifying() {
        for from in [Phase::Drafted, Phase::Planned, Phase::Approved, Phase::Running, Phase::Failed] {
            assert!(!from.can_become(Phase::Verified), "{from:?}");
        }
        assert!(Phase::Verifying.can_become(Phase::Verified));
    }

    #[test]
    fn phase_is_the_fold_of_the_records() {
        let mut life = Lifecycle::new();
        assert_eq!(life.phase(), Phase::Drafted);
        for phase in [Phase::Planned, Phase::Approved, Phase::Running, Phase::Verifying] {
            life.advance(to(phase)).unwrap();
        }
        // A timeout after launch is uncertain, and nothing follows it automatically.
        life.advance(to(Phase::Uncertain)).unwrap();
        assert_eq!(
            life.advance(to(Phase::Verified)),
            Err(IllegalTransition { from: Phase::Uncertain, to: Phase::Verified })
        );
        assert_eq!(life.records().len(), 5);
        assert!(life.phase().is_terminal());
    }
}
