//! Puts the parsed pieces together into the inventory's `Pool`.
use super::dataset::DatasetList;
use super::error::ZfsError;
use super::facts::PoolFacts;
use super::status::PoolStatus;
use dockhand_core::inventory::Pool;

impl PoolStatus {
    /// Builds the inventory pool from this topology, every reading of the
    /// pool's numbers in `facts`, and its datasets. Entries about other pools
    /// are skipped. Leaves keep their path and no device: resolving a path to
    /// an inventory device is not a parser's job.
    pub fn into_pool(self, facts: &[PoolFacts], datasets: &DatasetList) -> Result<Pool, ZfsError> {
        let mut known = PoolFacts::named(&self.name);
        known.guid = self.guid;
        for reading in facts.iter().filter(|f| f.name == self.name) {
            known.merge(reading);
        }
        let missing = |fact| ZfsError::MissingFact { pool: self.name.clone(), fact };
        Ok(Pool {
            guid: known.guid.ok_or_else(|| missing("guid"))?,
            // Raw bytes including parity: spec section 9.
            size_bytes: known.size_bytes.ok_or_else(|| missing("size"))?,
            allocated_bytes: known.allocated_bytes.ok_or_else(|| missing("allocated"))?,
            free_bytes: known.free_bytes.ok_or_else(|| missing("free"))?,
            compatibility: known.compatibility,
            ashift: known.ashift,
            datasets: datasets.of_pool(&self.name),
            state: self.state,
            scan: self.scan,
            vdevs: self.vdevs,
            name: self.name,
        })
    }
}
