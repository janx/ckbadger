use anyhow::{bail, Result};
use std::collections::{HashMap, HashSet};
use tracing::warn;

use ckbadger_store::batch::StoreBatch;
use ckbadger_store::keys;
use ckbadger_store::types::{
    AddressBalance, ScriptFamilyInfo, ScriptReferenceInfo, ScriptVersionInfo,
};

use super::entity_stats::{apply_daily_pair, EntityStatsOverlay};
use crate::sync::types::{EntityDailyChanges, ScriptDailyKey};

use super::BatchWriter;

// The four `checked_next_script*` helpers: a stored usage metric the delta
// takes below zero is rebuild-required (the stored aggregate no longer
// matches the chain, D-4c); an overflow stays a plain error, as in finding 13.

fn checked_next_script_reference_metric_i64(
    reference_hash: &[u8],
    hash_type: u8,
    metric: &str,
    current: i64,
    delta: i64,
) -> Result<i64> {
    let next = current.checked_add(delta).ok_or_else(|| {
        anyhow::anyhow!(
            "script reference {} overflow: reference_hash=0x{}, hash_type={}, current={}, delta={}",
            metric,
            hex::encode(reference_hash),
            hash_type,
            current,
            delta
        )
    })?;
    if next < 0 {
        return Err(super::aggregate_underflow(format!(
            "script reference {} underflow: reference_hash=0x{}, hash_type={}, current={}, delta={}, next={}",
            metric,
            hex::encode(reference_hash),
            hash_type,
            current,
            delta,
            next
        )));
    }
    Ok(next)
}

fn checked_next_script_reference_metric_i128(
    reference_hash: &[u8],
    hash_type: u8,
    metric: &str,
    current: i128,
    delta: i128,
) -> Result<i128> {
    let next = current.checked_add(delta).ok_or_else(|| {
        anyhow::anyhow!(
            "script reference {} overflow: reference_hash=0x{}, hash_type={}, current={}, delta={}",
            metric,
            hex::encode(reference_hash),
            hash_type,
            current,
            delta
        )
    })?;
    if next < 0 {
        return Err(super::aggregate_underflow(format!(
            "script reference {} underflow: reference_hash=0x{}, hash_type={}, current={}, delta={}, next={}",
            metric,
            hex::encode(reference_hash),
            hash_type,
            current,
            delta,
            next
        )));
    }
    Ok(next)
}

fn clear_script_family_usage(info: &mut ScriptFamilyInfo) {
    info.deprecated = true;
    info.versions_count = 0;
    info.live_cells_count = 0;
    info.cells_count = 0;
    info.lock_cells_count = 0;
    info.type_cells_count = 0;
    info.owned_capacity_sum = 0;
    info.owned_knowledge_sum = 0;
}

fn checked_add_version_i64(
    version_hash: &[u8],
    metric: &str,
    current: i64,
    delta: i64,
) -> Result<i64> {
    current.checked_add(delta).ok_or_else(|| {
        anyhow::anyhow!(
            "script version {} overflow: version_hash=0x{}, current={}, delta={}",
            metric,
            hex::encode(version_hash),
            current,
            delta
        )
    })
}

fn checked_add_version_i128(
    version_hash: &[u8],
    metric: &str,
    current: i128,
    delta: i128,
) -> Result<i128> {
    current.checked_add(delta).ok_or_else(|| {
        anyhow::anyhow!(
            "script version {} overflow: version_hash=0x{}, current={}, delta={}",
            metric,
            hex::encode(version_hash),
            current,
            delta
        )
    })
}

fn checked_add_family_i64(family_id: &str, metric: &str, current: i64, delta: i64) -> Result<i64> {
    current.checked_add(delta).ok_or_else(|| {
        anyhow::anyhow!(
            "script family {} overflow: family_id={}, current={}, delta={}",
            metric,
            family_id,
            current,
            delta
        )
    })
}

#[derive(Debug, Clone)]
pub(crate) struct TypeIdCodeChange {
    pub reference_hash: Vec<u8>,
    /// None retires the currently bound executable; historical versions remain.
    pub version_hash: Option<Vec<u8>>,
    pub block_number: i64,
}

/// Bind only observed ELF code to a registered type-id's family. Registry
/// binaries are labels; the chain supplies upgrades, including unknown ones.
fn apply_type_id_lineage(
    versions: &mut HashMap<Vec<u8>, ScriptVersionInfo>,
    templates: &HashMap<Vec<u8>, ScriptVersionInfo>,
    observed: &TypeIdCodeChange,
) -> Result<()> {
    let Some(version_hash) = &observed.version_hash else {
        return Ok(());
    };
    let template = templates.get(&observed.reference_hash);
    let version = versions
        .entry(version_hash.clone())
        .or_insert_with(|| ScriptVersionInfo {
            version_hash: version_hash.clone(),
            ..Default::default()
        });
    if let Some(template) = template {
        // Type ID lineage priority: a registered type-id template owns the
        // binary's family even when metadata-by-data-hash already bound a
        // different family_id. Warn and rebind rather than failing the sync.
        if let Some(actual) = &version.family_id {
            if Some(actual.as_str()) != template.family_id.as_deref() {
                warn!(
                    block = observed.block_number,
                    reference = %format!("0x{}", hex::encode(&observed.reference_hash)),
                    binary = %format!("0x{}", hex::encode(version_hash)),
                    expected = ?template.family_id,
                    actual = %actual,
                    "type-id lineage priority: rebinding binary to registered template family"
                );
                version.family_id = template.family_id.clone();
                version.name = template.name.clone();
                version.category = template.category.clone();
                version.website = template.website.clone();
                version.description = template.description.clone();
                // Drop the conflicting family's imported identity: its
                // registrations, canonical anchor and deprecation belong to the
                // old metadata entry, not the Type ID owner. The anchor below
                // then becomes the observed registered reference.
                version.registered_references.clear();
                version.canonical_reference_hash = None;
                version.canonical_hash_type = None;
                version.deprecated = false;
            }
        } else {
            version.family_id = template.family_id.clone();
            version.name = template.name.clone();
            version.category = template.category.clone();
            version.website = template.website.clone();
            version.description = template.description.clone();
        }
    }
    // Imported canonical metadata is not changed by arbitrary code copies.
    // A newly discovered registered-lineage version may display that anchor,
    // but it does not acquire an imported registration of its own.
    if template.is_some() && version.canonical_reference_hash.is_none() {
        version.canonical_reference_hash = Some(observed.reference_hash.clone());
        version.canonical_hash_type = Some(1);
    }
    let deployment = (observed.reference_hash.clone(), observed.block_number);
    if !version.type_id_deployments.contains(&deployment) {
        version.type_id_deployments.push(deployment);
    }
    Ok(())
}

fn type_id_family_templates(
    versions: &HashMap<Vec<u8>, ScriptVersionInfo>,
) -> Result<HashMap<Vec<u8>, ScriptVersionInfo>> {
    let mut templates: HashMap<Vec<u8>, ScriptVersionInfo> = HashMap::new();
    let mut ordered: Vec<_> = versions.iter().collect();
    ordered.sort_by_key(|(hash, _)| *hash);
    for (_, version) in ordered {
        if version.family_id.is_none() {
            continue;
        }
        for (reference, kind) in &version.registered_references {
            if *kind != 1 {
                continue;
            }
            if let Some(previous) = templates.get(reference) {
                if previous.family_id != version.family_id {
                    bail!("type-id reference registered in conflicting families: reference=0x{} families={:?}/{:?}", hex::encode(reference), previous.family_id, version.family_id);
                }
            } else {
                templates.insert(reference.clone(), version.clone());
            }
        }
    }
    Ok(templates)
}

/// Each family's `versions_count`: the number of version rows naming the
/// family. THE one computation of the field — the rollup builder and label
/// import (which writes families before any block recomputes the rollup) both
/// count with it, so a label import that changes no label changes no count.
pub(crate) fn family_versions_counts<'a>(
    versions: impl IntoIterator<Item = &'a ScriptVersionInfo>,
) -> Result<HashMap<String, i64>> {
    let mut counts: HashMap<String, i64> = HashMap::new();
    for version in versions {
        if let Some(family_id) = version.family_id.as_deref() {
            let count = counts.entry(family_id.to_string()).or_insert(0);
            *count = checked_add_family_i64(family_id, "versions_count", *count, 1)?;
        }
    }
    Ok(counts)
}

/// A version row's family and name, the keys of its two index rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VersionLabels {
    pub(crate) family_id: Option<String>,
    pub(crate) name: Option<String>,
}

impl VersionLabels {
    fn of(version: &ScriptVersionInfo) -> Self {
        Self {
            family_id: version.family_id.clone(),
            name: version.name.clone(),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ScriptReferenceRollupState {
    /// Every version row the rollup leaves.
    pub(crate) versions: HashMap<Vec<u8>, ScriptVersionInfo>,
    /// Every family row the rollup leaves.
    pub(crate) families: HashMap<String, ScriptFamilyInfo>,
    /// The version rows the rollup changed (usage, Type ID lineage metadata,
    /// or a new row), sorted, each with the labels its row had before
    /// (`None`: a new row).
    pub(crate) changed_versions: Vec<(Vec<u8>, Option<VersionLabels>)>,
    /// The family rows the rollup changed or created, sorted.
    pub(crate) changed_families: Vec<String>,
}

/// What each generic (non Type ID) type reference runs: the lead's ruling's
/// `ReferenceCode` from the binaries its live code cells hold. Its own input
/// to the rollup, beside the bindings (a generic reference has no binding:
/// the indexer binds a type reference only through Type ID lineage).
pub(crate) type GenericTypeCodes = HashMap<Vec<u8>, ckbadger_store::ReferenceCode>;

/// What a generic type reference runs, from `live` (binary -> its live code
/// cells): THE reading bulk finalize and the live rollup share.
pub(crate) fn apply_generic_type_code(
    generic: &mut GenericTypeCodes,
    reference: &[u8],
    live: &std::collections::BTreeMap<Vec<u8>, u32>,
) {
    generic.insert(
        reference.to_vec(),
        ckbadger_store::ReferenceCode::of_live_binaries(live.keys().cloned().collect()),
    );
}

pub(crate) fn build_script_reference_rollup_state_with_lineage(
    store: &ckbadger_store::CkbadgerStore,
    reference_mappings: Vec<((Vec<u8>, u8), Option<Vec<u8>>)>,
    generic: &GenericTypeCodes,
    reference_info_map: HashMap<(Vec<u8>, u8), ScriptReferenceInfo>,
    lineage: &[TypeIdCodeChange],
    at_block: i64,
) -> Result<ScriptReferenceRollupState> {
    let versions: HashMap<Vec<u8>, ScriptVersionInfo> =
        store.list_script_versions()?.into_iter().collect();
    let families: HashMap<String, ScriptFamilyInfo> =
        store.list_script_families()?.into_iter().collect();
    let mappings: HashMap<(Vec<u8>, u8), Option<Vec<u8>>> =
        reference_mappings.into_iter().collect();
    build_script_reference_rollup_state_over(
        versions,
        families,
        &mappings,
        generic,
        &reference_info_map,
        lineage,
        at_block,
    )
}

/// One version's usage: the sum of the usage of the references that resolve
/// to it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct VersionUsage {
    lock_cells_count: i64,
    lock_live_cells_count: i64,
    lock_capacity_sum: i128,
    lock_owned_capacity_sum: i128,
    lock_used_capacity_sum: i128,
    lock_owned_knowledge_sum: i128,
    type_cells_count: i64,
    type_live_cells_count: i64,
    type_capacity_sum: i128,
    type_owned_capacity_sum: i128,
    type_used_capacity_sum: i128,
    type_owned_knowledge_sum: i128,
}

impl VersionUsage {
    fn of(version: &ScriptVersionInfo) -> Self {
        Self {
            lock_cells_count: version.lock_cells_count,
            lock_live_cells_count: version.lock_live_cells_count,
            lock_capacity_sum: version.lock_capacity_sum,
            lock_owned_capacity_sum: version.lock_owned_capacity_sum,
            lock_used_capacity_sum: version.lock_used_capacity_sum,
            lock_owned_knowledge_sum: version.lock_owned_knowledge_sum,
            type_cells_count: version.type_cells_count,
            type_live_cells_count: version.type_live_cells_count,
            type_capacity_sum: version.type_capacity_sum,
            type_owned_capacity_sum: version.type_owned_capacity_sum,
            type_used_capacity_sum: version.type_used_capacity_sum,
            type_owned_knowledge_sum: version.type_owned_knowledge_sum,
        }
    }

    fn apply_to(self, version: &mut ScriptVersionInfo) {
        version.lock_cells_count = self.lock_cells_count;
        version.lock_live_cells_count = self.lock_live_cells_count;
        version.lock_capacity_sum = self.lock_capacity_sum;
        version.lock_owned_capacity_sum = self.lock_owned_capacity_sum;
        version.lock_used_capacity_sum = self.lock_used_capacity_sum;
        version.lock_owned_knowledge_sum = self.lock_owned_knowledge_sum;
        version.type_cells_count = self.type_cells_count;
        version.type_live_cells_count = self.type_live_cells_count;
        version.type_capacity_sum = self.type_capacity_sum;
        version.type_owned_capacity_sum = self.type_owned_capacity_sum;
        version.type_used_capacity_sum = self.type_used_capacity_sum;
        version.type_owned_knowledge_sum = self.type_owned_knowledge_sum;
    }

    fn add(&mut self, version_hash: &[u8], info: &ScriptReferenceInfo) -> Result<()> {
        let i64s = [
            (
                "lock_cells_count",
                &mut self.lock_cells_count,
                info.lock_cells_count,
            ),
            (
                "lock_live_cells_count",
                &mut self.lock_live_cells_count,
                info.lock_live_cells_count,
            ),
            (
                "type_cells_count",
                &mut self.type_cells_count,
                info.type_cells_count,
            ),
            (
                "type_live_cells_count",
                &mut self.type_live_cells_count,
                info.type_live_cells_count,
            ),
        ];
        for (metric, current, delta) in i64s {
            *current = checked_add_version_i64(version_hash, metric, *current, delta)?;
        }
        let i128s = [
            (
                "lock_capacity_sum",
                &mut self.lock_capacity_sum,
                info.lock_capacity_sum,
            ),
            (
                "lock_owned_capacity_sum",
                &mut self.lock_owned_capacity_sum,
                info.lock_owned_capacity_sum,
            ),
            (
                "lock_used_capacity_sum",
                &mut self.lock_used_capacity_sum,
                info.lock_used_capacity_sum,
            ),
            (
                "lock_owned_knowledge_sum",
                &mut self.lock_owned_knowledge_sum,
                info.lock_owned_knowledge_sum,
            ),
            (
                "type_capacity_sum",
                &mut self.type_capacity_sum,
                info.type_capacity_sum,
            ),
            (
                "type_owned_capacity_sum",
                &mut self.type_owned_capacity_sum,
                info.type_owned_capacity_sum,
            ),
            (
                "type_used_capacity_sum",
                &mut self.type_used_capacity_sum,
                info.type_used_capacity_sum,
            ),
            (
                "type_owned_knowledge_sum",
                &mut self.type_owned_knowledge_sum,
                info.type_owned_knowledge_sum,
            ),
        ];
        for (metric, current, delta) in i128s {
            *current = checked_add_version_i128(version_hash, metric, *current, delta)?;
        }
        Ok(())
    }
}

/// The rollup of `reference_info_map` under `mappings` (reference → binary,
/// one entry per reference of `reference_info_map`), on top of the version
/// and family rows `versions` / `families` (their metadata; usage is
/// recomputed from the references). The one computation behind every rollup
/// the indexer writes: bulk finalize passes the rows label import left, the
/// per-block live rollup the rows the previous block left. The rows are
/// updated in place (no copy of the version table per call) and the result
/// names the rows that changed. `at_block` is the block the rows stand at
/// (the live step's block, bulk finalize's last block): the family rule
/// reads each declared retired Type ID reference there (registry 14).
pub(crate) fn build_script_reference_rollup_state_over(
    mut version_map: HashMap<Vec<u8>, ScriptVersionInfo>,
    mut family_map: HashMap<String, ScriptFamilyInfo>,
    mappings: &HashMap<(Vec<u8>, u8), Option<Vec<u8>>>,
    generic: &GenericTypeCodes,
    reference_info_map: &HashMap<(Vec<u8>, u8), ScriptReferenceInfo>,
    lineage: &[TypeIdCodeChange],
    at_block: i64,
) -> Result<ScriptReferenceRollupState> {
    let templates = type_id_family_templates(&version_map)?;
    // Type ID lineage changes the metadata of the binaries it observes (only
    // blocks that deploy code): keep each one's row from before the rollup.
    let mut lineage_before: HashMap<Vec<u8>, Option<ScriptVersionInfo>> = HashMap::new();
    for observation in lineage {
        if let Some(version_hash) = &observation.version_hash {
            if !lineage_before.contains_key(version_hash) {
                lineage_before.insert(version_hash.clone(), version_map.get(version_hash).cloned());
            }
            apply_type_id_lineage(&mut version_map, &templates, observation)?;
        }
    }

    // Each version's usage, summed over the references that resolve to it.
    let mut usage: HashMap<&[u8], VersionUsage> = HashMap::new();
    for (key, reference_info) in reference_info_map {
        let (reference_hash, hash_type) = key;
        let Some(resolved) = mappings.get(key) else {
            bail!(
                "missing script reference mapping while building rollups: reference_hash=0x{}, hash_type={}",
                hex::encode(reference_hash),
                hash_type
            );
        };
        // A generic type reference runs what its live code cells hold (one
        // binary is its version); every other form its binding.
        if let Some(code) = generic.get(reference_hash).filter(|_| *hash_type == 1) {
            if let Some(version_hash) = code.current() {
                usage
                    .entry(version_hash)
                    .or_default()
                    .add(version_hash, reference_info)?;
            }
            continue;
        }
        let Some(version_hash) = resolved else {
            continue;
        };
        if *hash_type == 1 {
            if let Some(template) = templates.get(reference_hash) {
                let family = version_map
                    .get(version_hash)
                    .and_then(|version| version.family_id.as_ref());
                if family != template.family_id.as_ref() {
                    bail!("registered type-id resolved outside its observed binary family: reference=0x{} binary=0x{} family={:?}", hex::encode(reference_hash), hex::encode(version_hash), template.family_id);
                }
            }
        }
        usage
            .entry(version_hash.as_slice())
            .or_default()
            .add(version_hash, reference_info)?;
    }

    let mut changed: std::collections::BTreeMap<Vec<u8>, Option<VersionLabels>> =
        std::collections::BTreeMap::new();
    for (version_hash, version) in version_map.iter_mut() {
        // A version no reference resolves to has the empty sum (zero usage).
        let next = usage.remove(version_hash.as_slice()).unwrap_or_default();
        let usage_changed = VersionUsage::of(version) != next;
        if usage_changed {
            next.apply_to(version);
        }
        match lineage_before.get(version_hash) {
            // Lineage observed this binary: compare its whole row.
            Some(Some(before)) => {
                if before != version {
                    changed.insert(version_hash.clone(), Some(VersionLabels::of(before)));
                }
            }
            // Lineage created it.
            Some(None) => {
                changed.insert(version_hash.clone(), None);
            }
            None => {
                if usage_changed {
                    changed.insert(version_hash.clone(), Some(VersionLabels::of(version)));
                }
            }
        }
    }
    for (version_hash, next) in usage {
        let mut version = ScriptVersionInfo {
            version_hash: version_hash.to_vec(),
            ..Default::default()
        };
        next.apply_to(&mut version);
        version_map.insert(version_hash.to_vec(), version);
        changed.insert(version_hash.to_vec(), None);
    }

    let families_before = family_map.clone();
    for family in family_map.values_mut() {
        clear_script_family_usage(family);
    }

    // Family deprecation follows labeled (imported) versions only. Unregistered
    // on-chain observations default to deprecated=false and must not revive a
    // family whose registered versions are all deprecated (PW Lock, COTA, …).
    let mut family_label_state: HashMap<String, (bool, bool)> = HashMap::new();
    for version in version_map.values() {
        let Some(family_id) = version.family_id.as_deref() else {
            continue;
        };
        let family = family_map
            .entry(family_id.to_string())
            .or_insert_with(|| ScriptFamilyInfo {
                family_id: family_id.to_string(),
                ..Default::default()
            });
        family.family_id = family_id.to_string();
        if !version.registered_references.is_empty() {
            let state = family_label_state
                .entry(family_id.to_string())
                .or_insert((false, false));
            state.0 = true;
            if !version.deprecated {
                state.1 = true;
            }
        }
    }
    for (family_id, count) in family_versions_counts(version_map.values())? {
        let family = family_map.get_mut(&family_id).ok_or_else(|| {
            anyhow::anyhow!("missing family row for a version's family: family={family_id}")
        })?;
        family.versions_count = count;
    }
    // The one rule: a family is deprecated iff it has at least one labeled
    // version and every labeled version is deprecated. A family with no
    // labeled version (only Type ID lineage or other on-chain observations) is
    // never deprecated — deprecation is a label fact, and no label speaks for
    // that family.
    for (family_id, family) in family_map.iter_mut() {
        family.deprecated = match family_label_state.get(family_id) {
            Some((true, any_active)) => !any_active,
            _ => false,
        };
    }

    // Family membership is stable provenance; a current binary mapping may be
    // absent after retirement. Sum each canonical reference form once instead
    // of summing version counters, which describe current binary resolution.
    let membership = ckbadger_store::ScriptFamilyMembershipIndex::new(
        version_map.values(),
        family_map.values(),
        at_block,
    )?;
    let mut family_usage: HashMap<String, ckbadger_store::ScriptFamilyUsage> = HashMap::new();
    for (key, info) in reference_info_map {
        let (reference, hash_type) = key;
        let current = mappings.get(key).ok_or_else(|| {
            anyhow::anyhow!(
                "missing script reference mapping while building family usage: reference=0x{} hash_type={}",
                hex::encode(reference),
                hash_type
            )
        })?;
        // THE family of the form, from what it runs (the one rule the API
        // names it by: `ScriptFamilyMembershipIndex::family_of_form`).
        let code = match (generic.get(reference.as_slice()), *hash_type) {
            (Some(code), 1) => code.clone(),
            _ => match current {
                Some(binary) => ckbadger_store::ReferenceCode::One(binary.clone()),
                None => ckbadger_store::ReferenceCode::None,
            },
        };
        if let Some(family) = membership.family_of_form(reference, *hash_type, &code, None)? {
            family_usage
                .entry(family.to_owned())
                .or_default()
                .add_reference(info)?;
        }
    }
    for (family_id, usage) in family_usage {
        let family = family_map.get_mut(&family_id).ok_or_else(|| {
            anyhow::anyhow!("missing family metadata for observed membership: family={family_id}")
        })?;
        usage.apply_to(family);
    }

    let mut changed_families: Vec<String> = family_map
        .iter()
        .filter(|(family_id, family)| families_before.get(*family_id) != Some(family))
        .map(|(family_id, _)| family_id.clone())
        .collect();
    changed_families.sort();

    Ok(ScriptReferenceRollupState {
        versions: version_map,
        families: family_map,
        changed_versions: changed.into_iter().collect(),
        changed_families,
    })
}

/// The rollup inputs a live batch advances block by block.
struct RollupSteps {
    reference_info_map: HashMap<(Vec<u8>, u8), ScriptReferenceInfo>,
    versions: HashMap<Vec<u8>, ScriptVersionInfo>,
    families: HashMap<String, ScriptFamilyInfo>,
    /// Reference -> binary, read once per batch and moved by Type ID lineage
    /// (and, for a generic type reference, by its live code cells).
    mappings: HashMap<(Vec<u8>, u8), Option<Vec<u8>>>,
    /// The type references with no Type ID binding: what they run is what
    /// their live code cells hold (`generic_live`).
    generic_refs: std::collections::BTreeSet<Vec<u8>>,
    /// Type hash -> binary -> its live code cells under that type script (not
    /// Type ID), read from the store the first time the batch needs it and
    /// moved by the batch's code cells block by block.
    generic_live: HashMap<Vec<u8>, std::collections::BTreeMap<Vec<u8>, u32>>,
    /// What each generic type reference runs now.
    generic: GenericTypeCodes,
}

/// A cell under a type script that is not Type ID, created (+1) or consumed
/// (-1) in a block, which can move what that generic type reference runs.
///
/// THE definition (resync fix round S3): a CODE cell is a cell whose data is
/// code (`keys::is_code_cell`: it starts with the ELF magic). A cell's data
/// and its type script are fixed when it is created and never change while it
/// lives (a CKB cell is immutable: "updating" one consumes it and creates
/// another), so a cell is or is not a code cell, under one type script, for
/// its whole life. What a generic type reference T runs is the set of
/// distinct binaries of the live code cells whose type script hash is T, and
/// that set changes on exactly two events: a code cell under T is created, or
/// a code cell under T is consumed (a rollback undoes either through the
/// block journal). Both are a change here: every created output under a
/// non-Type-ID type whose data is code, and every consumed input under one
/// (it is a code cell exactly when its binary is among T's live code
/// binaries: an equal data hash is equal data). Nothing else moves the set: a
/// Type ID binding decides whether the reference is generic at all (every
/// cell under one type hash carries the one script, so a Type ID reference
/// has no generic cells), never what its code cells hold. The rollup step
/// keeps `live_code_cells_by_type` (domain store, the block's scope) from
/// these changes and reads a reference's answer from it.
#[derive(Debug, Clone)]
pub(crate) struct GenericTypeCodeChange {
    pub reference_hash: Vec<u8>,
    pub binary: Vec<u8>,
    pub created: bool,
    pub block_number: i64,
    /// The cell: the output created, or the input's previous output consumed.
    pub tx_hash: Vec<u8>,
    pub output_index: i16,
    /// A created code cell's lock, its row's (lane "scripts list"); `None`
    /// for a consumed cell, whose row the key alone names.
    pub lock: Option<ckbadger_store::CodeCellLock>,
}

/// A code cell under the consensus Type ID script created or consumed in a
/// block (lane "scripts list"): its `live_code_cells_by_type` row is written
/// when it is created (with its lock and the Type ID flag) and deleted when
/// it is consumed, in that block's scope. A Type ID input is a code cell
/// exactly when its data hash is the reference's binding (the binding is the
/// live Type ID code cell's binary while it lives: lineage binds it when the
/// cell is created and retires it when the cell is consumed), the condition
/// the lineage retires the binding on. It moves no generic reference: a Type
/// ID reference is not generic.
#[derive(Debug, Clone)]
pub(crate) struct TypeIdCodeCellChange {
    pub reference_hash: Vec<u8>,
    pub binary: [u8; 32],
    pub block_number: i64,
    pub tx_hash: Vec<u8>,
    pub output_index: i16,
    /// `Some(lock)`: created under that lock; `None`: consumed.
    pub created: Option<ckbadger_store::CodeCellLock>,
}

/// A created cell's lock as its code cell row holds it; an error names the
/// cell (block, transaction, output).
fn code_cell_lock_of(
    cell: &crate::parser::cell::ParsedCell,
    block_number: i64,
    tx_hash: &[u8],
    output_index: usize,
) -> Result<ckbadger_store::CodeCellLock> {
    let code_hash: [u8; 32] = cell.lock_code_hash.as_slice().try_into().map_err(|_| {
        anyhow::anyhow!(
            "code cell lock code hash is {} bytes: block={} cell=0x{}:{}",
            cell.lock_code_hash.len(),
            block_number,
            hex::encode(tx_hash),
            output_index
        )
    })?;
    ckbadger_store::CodeCellLock::new(code_hash, cell.lock_hash_type, cell.lock_args.clone())
        .map_err(|e| {
            anyhow::anyhow!(
                "{e}: block={} cell=0x{}:{}",
                block_number,
                hex::encode(tx_hash),
                output_index
            )
        })
}

/// Whether a script reference names its binary by data hash (`data` /
/// `data1` / `data2`) rather than by type hash (`type`); any other hash type
/// is an error.
pub(crate) fn is_data_hash_reference(reference_hash: &[u8], hash_type: u8) -> Result<bool> {
    match hash_type {
        0 | 2 | 4 => Ok(true),
        1 => Ok(false),
        _ => bail!(
            "unsupported script reference hash_type: reference_hash=0x{}, hash_type={}",
            hex::encode(reference_hash),
            hash_type
        ),
    }
}

/// The binary a script reference resolves to: THE one classification, shared
/// by bulk finalize and the live per-block rollup so both write the same
/// `script_reference_to_version` and `script_versions` rows.
///
/// A data-hash reference is its binary's hash — `reference -> version` is
/// direct and immutable (docs/SCRIPTS_CODE_CELLS_AND_REFS.md) — and its
/// mapping row exists from the block that first observes the reference. A
/// type-hash reference resolves to the Type ID binding chain progression
/// maintains (`type_id_binding`: bulk's in-memory lineage, or the stored row
/// on the live path), or to no binary.
pub(crate) fn reference_binary(
    reference_hash: &[u8],
    hash_type: u8,
    type_id_binding: impl FnOnce() -> Result<Option<Vec<u8>>>,
) -> Result<Option<Vec<u8>>> {
    if is_data_hash_reference(reference_hash, hash_type)? {
        Ok(Some(reference_hash.to_vec()))
    } else {
        type_id_binding()
    }
}

impl BatchWriter {
    pub fn read_address_balances(
        &self,
        lock_hashes: &[&Vec<u8>],
    ) -> Result<HashMap<Vec<u8>, Option<AddressBalance>>> {
        if lock_hashes.is_empty() {
            return Ok(HashMap::new());
        }

        let cf_keys: Vec<_> = lock_hashes
            .iter()
            .map(|k| (self.store.cf_addr_balance(), k.as_slice()))
            .collect();
        let results = self.store.multi_get_cf(cf_keys);

        let mut map = HashMap::with_capacity(lock_hashes.len());
        for (res, lock_hash) in results.into_iter().zip(lock_hashes.iter()) {
            let existing: Option<AddressBalance> = match res {
                // An undecodable row is rebuild-required (D-4c, finding
                // 12's sibling); a failed read below stays plain.
                Ok(Some(value)) => Some(
                    ckbadger_store::decode_address_balance(lock_hash, &value).map_err(|e| {
                        super::corrupt_stored_row(format!(
                            "failed to deserialize address balance: lock_hash=0x{}, error={:#}",
                            hex::encode(lock_hash),
                            e
                        ))
                    })?,
                ),
                Ok(None) => None,
                Err(e) => {
                    bail!(
                        "failed to read address balance: lock_hash=0x{}, error={}",
                        hex::encode(lock_hash),
                        e
                    );
                }
            };
            map.insert((*lock_hash).clone(), existing);
        }

        Ok(map)
    }

    /// Apply a live batch's address deltas block by block: each block's
    /// deltas on top of the balances the previous block left, written in that
    /// block's scope of the block overlay.
    pub fn apply_address_balance_changes(
        &self,
        mut current: HashMap<Vec<u8>, Option<AddressBalance>>,
        changes: &crate::sync::types::AddressBalanceChanges,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        for (block, block_changes) in changes.by_block() {
            let updated =
                self.apply_address_balance_deltas(&current, block_changes, &mut batch.at(*block))?;
            for (lock_hash, balance) in updated {
                current.insert(lock_hash, Some(balance));
            }
        }
        Ok(())
    }

    /// Apply ONE block's address deltas on top of `existing`; returns the
    /// rows written.
    pub fn apply_address_balance_deltas(
        &self,
        existing: &HashMap<Vec<u8>, Option<AddressBalance>>,
        changes: &HashMap<Vec<u8>, crate::sync::types::AddressBalanceDelta>,
        batch: &mut StoreBatch,
    ) -> Result<HashMap<Vec<u8>, AddressBalance>> {
        let mut written = HashMap::with_capacity(changes.len());
        if changes.is_empty() {
            return Ok(written);
        }

        for (lock_hash, delta) in changes {
            let prev = existing.get(lock_hash).and_then(|o| o.as_ref());

            let updated = match prev {
                Some(bal) => {
                    let mut bal = bal.clone();
                    let next_balance =
                        bal.balance
                            .checked_add(delta.balance_delta)
                            .ok_or_else(|| {
                                anyhow::anyhow!(
                            "address balance overflow: lock_hash=0x{}, balance={}, delta={}",
                            hex::encode(lock_hash),
                            bal.balance,
                            delta.balance_delta
                        )
                            })?;
                    if next_balance < 0 {
                        return Err(super::aggregate_underflow(format!(
                            "address balance underflow: lock_hash=0x{}, balance={}, delta={}",
                            hex::encode(lock_hash),
                            bal.balance,
                            delta.balance_delta
                        )));
                    }
                    let next_used = bal.used_capacity.checked_add(delta.used_delta).ok_or_else(|| {
                        anyhow::anyhow!(
                            "address used capacity overflow: lock_hash=0x{}, used_capacity={}, delta={}",
                            hex::encode(lock_hash),
                            bal.used_capacity,
                            delta.used_delta
                        )
                    })?;
                    if next_used < 0 {
                        return Err(super::aggregate_underflow(format!(
                            "address used capacity underflow: lock_hash=0x{}, used_capacity={}, delta={}",
                            hex::encode(lock_hash),
                            bal.used_capacity,
                            delta.used_delta
                        )));
                    }
                    let next_live_cells = bal.live_cells_count.checked_add(delta.live_delta).ok_or_else(|| {
                        anyhow::anyhow!(
                            "address live_cells_count overflow: lock_hash=0x{}, live_cells_count={}, delta={}",
                            hex::encode(lock_hash),
                            bal.live_cells_count,
                            delta.live_delta
                        )
                    })?;
                    if next_live_cells < 0 {
                        return Err(super::aggregate_underflow(format!(
                            "address live_cells_count underflow: lock_hash=0x{}, live_cells_count={}, delta={}",
                            hex::encode(lock_hash),
                            bal.live_cells_count,
                            delta.live_delta
                        )));
                    }
                    let next_total_cells = bal.total_cells_count.checked_add(delta.total_delta as i64).ok_or_else(|| {
                        anyhow::anyhow!(
                            "address total_cells_count overflow: lock_hash=0x{}, total_cells_count={}, delta={}",
                            hex::encode(lock_hash),
                            bal.total_cells_count,
                            delta.total_delta
                        )
                    })?;
                    if next_total_cells < 0 {
                        return Err(super::aggregate_underflow(format!(
                            "address total_cells_count underflow: lock_hash=0x{}, total_cells_count={}, delta={}",
                            hex::encode(lock_hash),
                            bal.total_cells_count,
                            delta.total_delta
                        )));
                    }
                    let next_txs_count =
                        bal.txs_count.checked_add(delta.tx_delta).ok_or_else(|| {
                            anyhow::anyhow!(
                            "address txs_count overflow: lock_hash=0x{}, txs_count={}, delta={}",
                            hex::encode(lock_hash),
                            bal.txs_count,
                            delta.tx_delta
                        )
                        })?;
                    if next_txs_count < 0 {
                        return Err(super::aggregate_underflow(format!(
                            "address txs_count underflow: lock_hash=0x{}, txs_count={}, delta={}",
                            hex::encode(lock_hash),
                            bal.txs_count,
                            delta.tx_delta
                        )));
                    }
                    let next_cellbase_txs_count = bal
                        .cellbase_txs_count
                        .checked_add(delta.cellbase_tx_delta)
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "address cellbase_txs_count overflow: lock_hash=0x{}, cellbase_txs_count={}, delta={}",
                                hex::encode(lock_hash),
                                bal.cellbase_txs_count,
                                delta.cellbase_tx_delta
                            )
                        })?;
                    if next_cellbase_txs_count < 0 || next_cellbase_txs_count > next_txs_count {
                        return Err(super::aggregate_out_of_range(format!(
                            "address cellbase_txs_count outside 0..=txs_count: lock_hash=0x{}, cellbase_txs_count={}, delta={}, next_txs_count={}",
                            hex::encode(lock_hash),
                            bal.cellbase_txs_count,
                            delta.cellbase_tx_delta,
                            next_txs_count
                        )));
                    }
                    bal.balance = next_balance;
                    bal.used_capacity = next_used;
                    bal.live_cells_count = next_live_cells;
                    bal.total_cells_count = next_total_cells;
                    bal.txs_count = next_txs_count;
                    bal.cellbase_txs_count = next_cellbase_txs_count;
                    bal.last_activity_block = delta.last_activity_block;
                    bal.last_activity_tx_idx = delta.last_activity_tx_idx;
                    bal
                }
                None => {
                    if delta.balance_delta < 0
                        || delta.used_delta < 0
                        || delta.live_delta < 0
                        || delta.total_delta < 0
                        || delta.tx_delta < 0
                        || delta.cellbase_tx_delta < 0
                        || delta.cellbase_tx_delta > delta.tx_delta
                    {
                        return Err(super::aggregate_underflow(format!(
                            "address delta underflow for unseen address: lock_hash=0x{}, balance_delta={}, used_delta={}, live_delta={}, total_delta={}, tx_delta={}, cellbase_tx_delta={}",
                            hex::encode(lock_hash),
                            delta.balance_delta,
                            delta.used_delta,
                            delta.live_delta,
                            delta.total_delta,
                            delta.tx_delta,
                            delta.cellbase_tx_delta
                        )));
                    }
                    AddressBalance {
                        balance: delta.balance_delta,
                        used_capacity: delta.used_delta,
                        live_cells_count: delta.live_delta,
                        total_cells_count: delta.total_delta as i64,
                        txs_count: delta.tx_delta,
                        cellbase_txs_count: delta.cellbase_tx_delta,
                        first_seen_block: delta.first_seen_block,
                        first_seen_tx_idx: delta.first_seen_tx_idx,
                        last_activity_block: delta.last_activity_block,
                        last_activity_tx_idx: delta.last_activity_tx_idx,
                    }
                }
            };

            batch.put_addr_balance(lock_hash, &updated);
            written.insert(lock_hash.clone(), updated);
        }

        Ok(written)
    }

    pub fn read_script_reference_info(
        &self,
        references: &[(Vec<u8>, u8)],
    ) -> Result<HashMap<(Vec<u8>, u8), Option<ScriptReferenceInfo>>> {
        if references.is_empty() {
            return Ok(HashMap::new());
        }

        let encoded_keys: Vec<Vec<u8>> = references
            .iter()
            .map(|(reference_hash, hash_type)| {
                keys::encode_script_reference_key(*hash_type, reference_hash).to_vec()
            })
            .collect();
        let cf_keys: Vec<_> = encoded_keys
            .iter()
            .map(|key| (self.store.cf_script_reference_info(), key.as_slice()))
            .collect();
        let results = self.store.multi_get_cf(cf_keys);

        let mut map = HashMap::with_capacity(references.len());
        for (((reference_hash, hash_type), key), res) in
            references.iter().zip(encoded_keys.iter()).zip(results)
        {
            let existing: Option<ScriptReferenceInfo> = match res {
                // An undecodable row is rebuild-required (D-4c, finding
                // 12's sibling); a failed read below stays plain.
                Ok(Some(value)) => Some(bincode::deserialize(&value).map_err(|e| {
                    super::corrupt_stored_row(format!(
                        "failed to deserialize script reference info: key=0x{}, hash_type={}, reference_hash=0x{}, error={}",
                        hex::encode(key),
                        hash_type,
                        hex::encode(reference_hash),
                        e
                    ))
                })?),
                Ok(None) => None,
                Err(e) => {
                    bail!(
                        "failed to read script reference info: hash_type={}, reference_hash=0x{}, error={}",
                        hash_type,
                        hex::encode(reference_hash),
                        e
                    );
                }
            };
            map.insert((reference_hash.clone(), *hash_type), existing);
        }

        Ok(map)
    }

    /// Apply a live batch's script reference usage block by block (see
    /// [`Self::apply_address_balance_changes`]); returns the rows each block
    /// wrote.
    pub(crate) fn apply_script_reference_usage_changes(
        &self,
        mut current: HashMap<(Vec<u8>, u8), Option<ScriptReferenceInfo>>,
        changes: &crate::sync::types::ScriptReferenceUsageChanges,
        batch: &mut StoreBatch,
    ) -> Result<Vec<(i64, HashMap<(Vec<u8>, u8), ScriptReferenceInfo>)>> {
        let mut written = Vec::new();
        for (block, block_changes) in changes.by_block() {
            let updated = self.apply_script_reference_usage_deltas(
                &current,
                block_changes,
                &mut batch.at(*block),
            )?;
            for (key, info) in &updated {
                current.insert(key.clone(), Some(info.clone()));
            }
            written.push((*block, updated));
        }
        Ok(written)
    }

    pub fn apply_script_reference_usage_deltas(
        &self,
        existing: &HashMap<(Vec<u8>, u8), Option<ScriptReferenceInfo>>,
        changes: &HashMap<(Vec<u8>, u8, bool), (i64, i64, i128, i128, i128, i128)>,
        batch: &mut StoreBatch,
    ) -> Result<HashMap<(Vec<u8>, u8), ScriptReferenceInfo>> {
        if changes.is_empty() {
            return Ok(HashMap::new());
        }

        let mut updated_map: HashMap<(Vec<u8>, u8), ScriptReferenceInfo> =
            HashMap::with_capacity(existing.len());

        for (
            (reference_hash, hash_type, is_type),
            (
                cells_delta,
                live_delta,
                capacity_delta,
                owned_cap_delta,
                used_delta,
                owned_knowledge_delta,
            ),
        ) in changes
        {
            let key = (reference_hash.clone(), *hash_type);
            let existing_info = existing.get(&key).and_then(|o| o.clone());
            if existing_info.is_none()
                && (*cells_delta < 0
                    || *live_delta < 0
                    || *capacity_delta < 0
                    || *owned_cap_delta < 0
                    || *used_delta < 0
                    || *owned_knowledge_delta < 0)
            {
                return Err(super::aggregate_underflow(format!(
                    "script reference delta underflow for unseen reference: reference_hash=0x{}, hash_type={}, is_type={}, cells_delta={}, live_delta={}, capacity_delta={}, owned_capacity_delta={}, used_delta={}, owned_knowledge_delta={}",
                    hex::encode(reference_hash),
                    hash_type,
                    is_type,
                    cells_delta,
                    live_delta,
                    capacity_delta,
                    owned_cap_delta,
                    used_delta,
                    owned_knowledge_delta
                )));
            }

            let info = updated_map.entry(key).or_insert_with(|| {
                existing_info.unwrap_or_else(|| ScriptReferenceInfo {
                    reference_hash: reference_hash.clone(),
                    hash_type: *hash_type,
                    ..Default::default()
                })
            });

            if *is_type {
                let next_cells_count = checked_next_script_reference_metric_i64(
                    reference_hash,
                    *hash_type,
                    "type cells_count",
                    info.type_cells_count,
                    *cells_delta,
                )?;
                let next_live_cells_count = checked_next_script_reference_metric_i64(
                    reference_hash,
                    *hash_type,
                    "type live_cells_count",
                    info.type_live_cells_count,
                    *live_delta,
                )?;
                let next_capacity_sum = checked_next_script_reference_metric_i128(
                    reference_hash,
                    *hash_type,
                    "type capacity_sum",
                    info.type_capacity_sum,
                    *capacity_delta,
                )?;
                let next_owned_capacity_sum = checked_next_script_reference_metric_i128(
                    reference_hash,
                    *hash_type,
                    "type owned_capacity_sum",
                    info.type_owned_capacity_sum,
                    *owned_cap_delta,
                )?;
                let next_used_capacity_sum = checked_next_script_reference_metric_i128(
                    reference_hash,
                    *hash_type,
                    "type used_capacity_sum",
                    info.type_used_capacity_sum,
                    *used_delta,
                )?;
                let next_owned_knowledge_sum = checked_next_script_reference_metric_i128(
                    reference_hash,
                    *hash_type,
                    "type owned_knowledge_sum",
                    info.type_owned_knowledge_sum,
                    *owned_knowledge_delta,
                )?;

                if next_used_capacity_sum > next_capacity_sum {
                    return Err(super::aggregate_out_of_range(format!(
                        "script reference type used capacity exceeds total: reference_hash=0x{}, hash_type={}, type_used_capacity_sum={}, type_capacity_sum={}",
                        hex::encode(reference_hash),
                        hash_type,
                        next_used_capacity_sum,
                        next_capacity_sum
                    )));
                }
                if next_owned_knowledge_sum > next_owned_capacity_sum {
                    return Err(super::aggregate_out_of_range(format!(
                        "script reference type owned knowledge exceeds owned capacity: reference_hash=0x{}, hash_type={}, type_owned_knowledge_sum={}, type_owned_capacity_sum={}",
                        hex::encode(reference_hash),
                        hash_type,
                        next_owned_knowledge_sum,
                        next_owned_capacity_sum
                    )));
                }

                info.type_cells_count = next_cells_count;
                info.type_live_cells_count = next_live_cells_count;
                info.type_capacity_sum = next_capacity_sum;
                info.type_owned_capacity_sum = next_owned_capacity_sum;
                info.type_used_capacity_sum = next_used_capacity_sum;
                info.type_owned_knowledge_sum = next_owned_knowledge_sum;
            } else {
                let next_cells_count = checked_next_script_reference_metric_i64(
                    reference_hash,
                    *hash_type,
                    "lock cells_count",
                    info.lock_cells_count,
                    *cells_delta,
                )?;
                let next_live_cells_count = checked_next_script_reference_metric_i64(
                    reference_hash,
                    *hash_type,
                    "lock live_cells_count",
                    info.lock_live_cells_count,
                    *live_delta,
                )?;
                let next_capacity_sum = checked_next_script_reference_metric_i128(
                    reference_hash,
                    *hash_type,
                    "lock capacity_sum",
                    info.lock_capacity_sum,
                    *capacity_delta,
                )?;
                let next_owned_capacity_sum = checked_next_script_reference_metric_i128(
                    reference_hash,
                    *hash_type,
                    "lock owned_capacity_sum",
                    info.lock_owned_capacity_sum,
                    *owned_cap_delta,
                )?;
                let next_used_capacity_sum = checked_next_script_reference_metric_i128(
                    reference_hash,
                    *hash_type,
                    "lock used_capacity_sum",
                    info.lock_used_capacity_sum,
                    *used_delta,
                )?;
                let next_owned_knowledge_sum = checked_next_script_reference_metric_i128(
                    reference_hash,
                    *hash_type,
                    "lock owned_knowledge_sum",
                    info.lock_owned_knowledge_sum,
                    *owned_knowledge_delta,
                )?;

                if next_used_capacity_sum > next_capacity_sum {
                    return Err(super::aggregate_out_of_range(format!(
                        "script reference lock used capacity exceeds total: reference_hash=0x{}, hash_type={}, lock_used_capacity_sum={}, lock_capacity_sum={}",
                        hex::encode(reference_hash),
                        hash_type,
                        next_used_capacity_sum,
                        next_capacity_sum
                    )));
                }
                if next_owned_knowledge_sum > next_owned_capacity_sum {
                    return Err(super::aggregate_out_of_range(format!(
                        "script reference lock owned knowledge exceeds owned capacity: reference_hash=0x{}, hash_type={}, lock_owned_knowledge_sum={}, lock_owned_capacity_sum={}",
                        hex::encode(reference_hash),
                        hash_type,
                        next_owned_knowledge_sum,
                        next_owned_capacity_sum
                    )));
                }

                info.lock_cells_count = next_cells_count;
                info.lock_live_cells_count = next_live_cells_count;
                info.lock_capacity_sum = next_capacity_sum;
                info.lock_owned_capacity_sum = next_owned_capacity_sum;
                info.lock_used_capacity_sum = next_used_capacity_sum;
                info.lock_owned_knowledge_sum = next_owned_knowledge_sum;
            }
        }

        for ((reference_hash, hash_type), info) in &updated_map {
            batch.put_script_reference_info(*hash_type, reference_hash, info);
        }

        Ok(updated_map)
    }

    pub fn update_script_reference_usage_batch(
        &self,
        changes: &HashMap<(Vec<u8>, u8, bool), (i64, i64, i128, i128, i128, i128)>,
        batch: &mut StoreBatch,
    ) -> Result<HashMap<(Vec<u8>, u8), ScriptReferenceInfo>> {
        if changes.is_empty() {
            return Ok(HashMap::new());
        }

        let mut seen = HashSet::new();
        let references: Vec<(Vec<u8>, u8)> = changes
            .keys()
            .filter_map(|(reference_hash, hash_type, _is_type)| {
                let key = (reference_hash.clone(), *hash_type);
                seen.insert(key.clone()).then_some(key)
            })
            .collect();
        let existing = self.read_script_reference_info(&references)?;
        self.apply_script_reference_usage_deltas(&existing, changes, batch)
    }

    #[allow(clippy::too_many_arguments)]
    /// Materialize the script version / family rollups block by block.
    ///
    /// `updated_references` holds, per block, the reference rows that block
    /// wrote (`apply_script_reference_usage_changes`). For every block that
    /// changes a reference or a Type ID binding, the rollup is recomputed with
    /// the one builder over the reference rows as of the end of that block,
    /// and the version / family rows it changes are written in that block's
    /// scope — so the journal restores the rollup at any fork point.
    pub(crate) fn materialize_script_versions_and_families_with_chain(
        &self,
        updated_references: &[(i64, HashMap<(Vec<u8>, u8), ScriptReferenceInfo>)],
        txs: &[crate::sync::types::TxData],
        input_cells: &HashMap<(Vec<u8>, i16), ckbadger_store::PositionedCellInfo>,
        batch_cells: &HashMap<(Vec<u8>, i16), ckbadger_store::PositionedCellInfo>,
        input_script_hashes: &crate::sync::types::InputScriptHashes,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        // Type ID bindings this batch observes, in chain order, and the code
        // cells it creates or consumes under any other type script.
        let mut lineage = Vec::new();
        let mut generic_changes: Vec<GenericTypeCodeChange> = Vec::new();
        let mut type_id_cells: Vec<TypeIdCodeCellChange> = Vec::new();
        let mut chain_mappings: HashMap<Vec<u8>, Option<Vec<u8>>> = HashMap::new();
        for tx in txs {
            if !tx.is_cellbase {
                for input in &tx.inputs {
                    let index = i16::try_from(input.previous_output_index).map_err(|_| anyhow::anyhow!(
                        "type-id input index exceeds storage range: block={} tx=0x{} input=0x{}:{}",
                        tx.block_number, hex::encode(tx.hash), hex::encode(input.previous_tx_hash), input.previous_output_index))?;
                    let key = (input.previous_tx_hash.to_vec(), index);
                    let cell = batch_cells.get(&key).or_else(|| input_cells.get(&key)).ok_or_else(|| anyhow::anyhow!(
                        "missing prefetched input for script lineage: block={} tx=0x{} input=0x{}:{}",
                        tx.block_number, hex::encode(tx.hash), hex::encode(input.previous_tx_hash), index))?;
                    let (_, type_script_hash) = input_script_hashes.get(&key).ok_or_else(|| anyhow::anyhow!(
                        "input has no derived script hashes for script lineage: block={} tx=0x{} input=0x{}:{}",
                        tx.block_number, hex::encode(tx.hash), hex::encode(input.previous_tx_hash), index))?;
                    let is_type_id_input = cell
                        .type_code_hash
                        .as_ref()
                        .map(|hash| hash.as_slice())
                        .zip(cell.type_hash_type)
                        .is_some_and(|(hash, kind)| {
                            kind == 1 && crate::parser::script::is_type_id(hash, 1)
                        });
                    // A consumed cell under another type script: a code cell
                    // there (its binary among the reference's live ones, which
                    // only code enters) leaves what the reference runs.
                    if let (Some(reference), Some(data_hash), false) =
                        (type_script_hash, cell.data_hash, is_type_id_input)
                    {
                        generic_changes.push(GenericTypeCodeChange {
                            reference_hash: reference.to_vec(),
                            binary: data_hash.to_vec(),
                            created: false,
                            block_number: tx.block_number,
                            tx_hash: input.previous_tx_hash.to_vec(),
                            output_index: index,
                            lock: None,
                        });
                    }
                    // A type-id input's reference is its type script hash.
                    let Some(reference) = type_script_hash.filter(|_| is_type_id_input) else {
                        continue;
                    };
                    let current = match chain_mappings.get(reference.as_slice()) {
                        Some(value) => value.clone(),
                        None => self
                            .store
                            .get_script_reference_version_hash(1, &reference)?,
                    };
                    // A stored binding and a stored input cell that
                    // contradict each other are a row set no sync leaves:
                    // rebuild-required (D-4c ruling).
                    if current.is_some() && cell.data_hash.is_none() {
                        return Err(super::corrupt_stored_row(format!("active type-id input lacks data hash: reference=0x{} block={} tx=0x{} input=0x{}:{}", hex::encode(reference), tx.block_number, hex::encode(tx.hash), hex::encode(input.previous_tx_hash), index)));
                    }
                    if let (Some(_), Some(binary)) = (
                        current.as_ref().filter(|current| {
                            Some(current.as_slice())
                                == cell.data_hash.as_ref().map(|hash| hash.as_slice())
                        }),
                        cell.data_hash,
                    ) {
                        lineage.push(TypeIdCodeChange {
                            reference_hash: reference.to_vec(),
                            version_hash: None,
                            block_number: tx.block_number,
                        });
                        chain_mappings.insert(reference.to_vec(), None);
                        // The bound binary's cell: the live Type ID code
                        // cell, consumed; its row goes in this block.
                        type_id_cells.push(TypeIdCodeCellChange {
                            reference_hash: reference.to_vec(),
                            binary,
                            block_number: tx.block_number,
                            tx_hash: input.previous_tx_hash.to_vec(),
                            output_index: index,
                            created: None,
                        });
                    }
                }
            }
            for (output_index, cell) in tx.cells.iter().enumerate() {
                // A code cell under a type script that is not Type ID moves
                // what that generic type reference runs.
                if let Some(reference) = cell.type_script_hash.as_ref().filter(|_| {
                    !cell
                        .type_code_hash
                        .as_deref()
                        .zip(cell.type_hash_type)
                        .is_some_and(|(hash, kind)| crate::parser::script::is_type_id(hash, kind))
                        && ckbadger_store::keys::is_code_cell(&cell.data)
                }) {
                    generic_changes.push(GenericTypeCodeChange {
                        reference_hash: reference.clone(),
                        binary: cell.data_hash.to_vec(),
                        created: true,
                        block_number: tx.block_number,
                        tx_hash: tx.hash.to_vec(),
                        output_index: i16::try_from(output_index).map_err(|_| {
                            anyhow::anyhow!(
                                "code cell output index exceeds storage range: block={} tx=0x{} output={}",
                                tx.block_number,
                                hex::encode(tx.hash),
                                output_index
                            )
                        })?,
                        lock: Some(code_cell_lock_of(cell, tx.block_number, &tx.hash, output_index)?),
                    });
                }
                if !cell
                    .type_code_hash
                    .as_deref()
                    .zip(cell.type_hash_type)
                    .is_some_and(|(hash, kind)| crate::parser::script::is_type_id(hash, kind))
                    || !ckbadger_store::keys::is_code_cell(&cell.data)
                {
                    continue;
                }
                let reference = cell.type_script_hash.as_ref().ok_or_else(|| {
                    anyhow::anyhow!(
                        "type-id output lacks script hash: block={} tx=0x{}",
                        tx.block_number,
                        hex::encode(tx.hash)
                    )
                })?;
                lineage.push(TypeIdCodeChange {
                    reference_hash: reference.clone(),
                    version_hash: Some(cell.data_hash.to_vec()),
                    block_number: tx.block_number,
                });
                chain_mappings.insert(reference.clone(), Some(cell.data_hash.to_vec()));
                type_id_cells.push(TypeIdCodeCellChange {
                    reference_hash: reference.clone(),
                    binary: cell.data_hash,
                    block_number: tx.block_number,
                    tx_hash: tx.hash.to_vec(),
                    output_index: i16::try_from(output_index).map_err(|_| {
                        anyhow::anyhow!(
                            "Type ID code cell output index exceeds storage range: block={} tx=0x{} output={}",
                            tx.block_number,
                            hex::encode(tx.hash),
                            output_index
                        )
                    })?,
                    created: Some(code_cell_lock_of(cell, tx.block_number, &tx.hash, output_index)?),
                });
            }
        }

        let mut blocks: std::collections::BTreeSet<i64> =
            updated_references.iter().map(|(block, _)| *block).collect();
        blocks.extend(lineage.iter().map(|change| change.block_number));
        blocks.extend(generic_changes.iter().map(|change| change.block_number));
        blocks.extend(type_id_cells.iter().map(|change| change.block_number));

        // The committed state, then advanced block by block.
        let mut state = RollupSteps {
            reference_info_map: self
                .store
                .list_script_reference_infos()?
                .into_iter()
                .collect(),
            versions: self.store.list_script_versions()?.into_iter().collect(),
            families: self.store.list_script_families()?.into_iter().collect(),
            mappings: HashMap::new(),
            generic_refs: std::collections::BTreeSet::new(),
            generic_live: HashMap::new(),
            generic: HashMap::new(),
        };
        let updated_by_block: HashMap<i64, &HashMap<(Vec<u8>, u8), ScriptReferenceInfo>> =
            updated_references
                .iter()
                .map(|(block, updated)| (*block, updated))
                .collect();
        // Registry 14: a declared retired Type ID reference takes its declared
        // family at its declared block whether or not anything else moves
        // there, so each block of the batch a declaration names is a step
        // (its rows in that block's scope).
        let declared_blocks: std::collections::BTreeSet<i64> = state
            .families
            .values()
            .filter_map(|family| family.retired_type_id.as_ref())
            .map(|declared| declared.retired_at_block)
            .collect();
        blocks.extend(
            txs.iter()
                .map(|tx| tx.block_number)
                .filter(|block| declared_blocks.contains(block)),
        );
        if blocks.is_empty() {
            // Nothing moved: the rollup of the committed state must equal the
            // committed rows, so this stages nothing (a difference is drift,
            // and a journaled batch refuses an unscoped write). The committed
            // rows stand at the store's synced block. The family rule reads a
            // block only for a declared retired Type ID reference: with none
            // declared every block reads alike, so the synced block is read
            // only when one is (the commit window's read budget,
            // `materialize_writes_only_changed_rollup_rows`).
            let at_block = if declared_blocks.is_empty() {
                0
            } else {
                self.store.get_sync_tip()?.0
            };
            return self.rollup_step(&mut state, &[], &[], &[], &[], at_block, batch);
        }
        for block in blocks {
            // References this block observes for the first time.
            let mut first_seen = Vec::new();
            if let Some(updated) = updated_by_block.get(&block) {
                for (key, info) in updated.iter() {
                    if state
                        .reference_info_map
                        .insert(key.clone(), info.clone())
                        .is_none()
                    {
                        first_seen.push(key.clone());
                    }
                }
            }
            first_seen.sort();
            let block_lineage: Vec<TypeIdCodeChange> = lineage
                .iter()
                .filter(|change| change.block_number == block)
                .cloned()
                .collect();
            let block_generic: Vec<GenericTypeCodeChange> = generic_changes
                .iter()
                .filter(|change| change.block_number == block)
                .cloned()
                .collect();
            let block_type_id_cells: Vec<TypeIdCodeCellChange> = type_id_cells
                .iter()
                .filter(|change| change.block_number == block)
                .cloned()
                .collect();
            self.rollup_step(
                &mut state,
                &block_lineage,
                &block_generic,
                &block_type_id_cells,
                &first_seen,
                block,
                &mut batch.at(block),
            )?;
        }
        Ok(())
    }

    /// The live rollup of the committed state, committed: what a store holds
    /// after the blocks that wrote its reference rows. Test fixtures that
    /// seed reference rows directly use it to seed the rollup they imply.
    #[cfg(test)]
    pub(crate) fn commit_rollup_of_committed_state_for_test(&self) -> Result<()> {
        let mut batch = StoreBatch::new(self.store.as_ref());
        self.materialize_script_versions_and_families_with_chain(
            &[],
            &[],
            &HashMap::new(),
            &HashMap::new(),
            &crate::sync::types::InputScriptHashes::new(),
            &mut batch,
        )?;
        if batch.is_empty() {
            return Ok(());
        }
        batch.commit()
    }

    /// One rollup step: write the binary rows of the data-hash references in
    /// `first_seen`, apply `lineage`'s Type ID bindings, recompute the rollup
    /// over the references as `state` holds them (each resolved by
    /// [`reference_binary`]), write the rows that changed and advance `state`
    /// to them.
    /// The live code cells under the type script whose hash is `reference`
    /// (not Type ID), by binary, as the committed store holds them: one
    /// prefix seek over `live_code_cells_by_type`, that type's code cells and
    /// nothing else (resync fix round S3; it read every live cell of the
    /// type, with its payload).
    fn generic_live_from_store(
        &self,
        reference: &[u8],
    ) -> Result<std::collections::BTreeMap<Vec<u8>, u32>> {
        let mut live = std::collections::BTreeMap::new();
        for row in self.store.list_live_code_cells_by_type(reference)? {
            // Every cell under one type hash carries the one type script: a
            // reference read as generic holds no Type ID row, or its binding
            // is missing (lane "scripts list").
            if row.value.native_type_id {
                return Err(super::corrupt_stored_row(format!(
                    "a type reference read as generic holds a live Type ID code cell 0x{}:{}: \
                     reference=0x{}",
                    hex::encode(&row.tx_hash),
                    row.output_index,
                    hex::encode(reference)
                )));
            }
            let count: &mut u32 = live.entry(row.value.binary.to_vec()).or_insert(0);
            *count = count.checked_add(1).ok_or_else(|| {
                anyhow::anyhow!(
                    "generic type reference live code count overflow: reference=0x{}",
                    hex::encode(reference)
                )
            })?;
        }
        Ok(live)
    }

    /// The live code binaries of `reference` the batch holds now: read from
    /// the store the first time the batch needs them.
    fn generic_live<'s>(
        &self,
        generic_live: &'s mut HashMap<Vec<u8>, std::collections::BTreeMap<Vec<u8>, u32>>,
        reference: &[u8],
    ) -> Result<&'s mut std::collections::BTreeMap<Vec<u8>, u32>> {
        if !generic_live.contains_key(reference) {
            let live = self.generic_live_from_store(reference)?;
            generic_live.insert(reference.to_vec(), live);
        }
        generic_live.get_mut(reference).ok_or_else(|| {
            anyhow::anyhow!(
                "generic type reference live code cells were not read: reference=0x{}",
                hex::encode(reference)
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn rollup_step(
        &self,
        state: &mut RollupSteps,
        lineage: &[TypeIdCodeChange],
        generic: &[GenericTypeCodeChange],
        type_id_cells: &[TypeIdCodeCellChange],
        first_seen: &[(Vec<u8>, u8)],
        at_block: i64,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        // This block's Type ID code cells: their rows, in this block's scope
        // (lane "scripts list"). No generic reference moves.
        for change in type_id_cells {
            match &change.created {
                Some(lock) => batch.put_live_code_cell(
                    &change.reference_hash,
                    &change.tx_hash,
                    change.output_index,
                    &ckbadger_store::LiveCodeCellValue {
                        binary: change.binary,
                        native_type_id: true,
                        lock: lock.clone(),
                    },
                ),
                None => batch.delete_live_code_cell(
                    &change.reference_hash,
                    &change.tx_hash,
                    change.output_index,
                ),
            }
        }
        // This block's code cells under type scripts that are not Type ID,
        // into the reference's live code binaries and into
        // `live_code_cells_by_type` (this block's scope: the journal restores
        // it), the one place both are moved.
        for change in generic {
            let live = self.generic_live(&mut state.generic_live, &change.reference_hash)?;
            let binary: [u8; 32] = change.binary.as_slice().try_into().map_err(|_| {
                anyhow::anyhow!(
                    "code cell binary is {} bytes, not a 32-byte data hash: reference=0x{} block={}",
                    change.binary.len(),
                    hex::encode(&change.reference_hash),
                    change.block_number
                )
            })?;
            if change.created {
                let count = live.entry(change.binary.clone()).or_insert(0);
                *count = count.checked_add(1).ok_or_else(|| {
                    anyhow::anyhow!(
                        "generic type reference live code count overflow: reference=0x{} block={}",
                        hex::encode(&change.reference_hash),
                        change.block_number
                    )
                })?;
                let lock = change.lock.clone().ok_or_else(|| {
                    anyhow::anyhow!(
                        "a created code cell carries no lock: reference=0x{} cell=0x{}:{} block={}",
                        hex::encode(&change.reference_hash),
                        hex::encode(&change.tx_hash),
                        change.output_index,
                        change.block_number
                    )
                })?;
                batch.put_live_code_cell(
                    &change.reference_hash,
                    &change.tx_hash,
                    change.output_index,
                    &ckbadger_store::LiveCodeCellValue {
                        binary,
                        native_type_id: false,
                        lock,
                    },
                );
            } else if let Some(count) = live.get_mut(&change.binary) {
                // Only a code cell entered the set; a consumed state cell
                // under the same type script is no binary (its binary is not
                // among the type's live code binaries: equal data hashes are
                // equal data).
                *count -= 1;
                if *count == 0 {
                    live.remove(&change.binary);
                }
                batch.delete_live_code_cell(
                    &change.reference_hash,
                    &change.tx_hash,
                    change.output_index,
                );
            }
        }
        for (reference_hash, hash_type) in first_seen {
            if is_data_hash_reference(reference_hash, *hash_type)? {
                batch.put_script_reference_to_version(*hash_type, reference_hash, reference_hash);
            }
        }
        for change in lineage {
            // A Type ID binding: the reference runs what lineage binds.
            state.generic_refs.remove(&change.reference_hash);
            state.generic.remove(&change.reference_hash);
            state.mappings.insert(
                (change.reference_hash.clone(), 1),
                change.version_hash.clone(),
            );
            match &change.version_hash {
                Some(hash) => {
                    batch.put_script_reference_to_version(1, &change.reference_hash, hash)
                }
                None => batch.delete_script_reference_to_version(1, &change.reference_hash),
            }
        }
        // Every reference's binary, resolved once per batch (`state.mappings`
        // carries it across the batch's blocks; lineage moves it).
        let RollupSteps {
            reference_info_map,
            mappings,
            generic_refs,
            generic_live,
            generic,
            ..
        } = &mut *state;
        for key in reference_info_map.keys() {
            if !mappings.contains_key(key) {
                let version_hash = reference_binary(&key.0, key.1, || {
                    self.store.get_script_reference_version_hash(key.1, &key.0)
                })?;
                // A type reference with no Type ID binding runs what its live
                // code cells hold (the lead's ruling).
                if key.1 == 1 && version_hash.is_none() {
                    generic_refs.insert(key.0.clone());
                }
                mappings.insert(key.clone(), version_hash);
            }
        }
        for reference in generic_refs.iter() {
            let live = self.generic_live(generic_live, reference)?;
            apply_generic_type_code(generic, reference, live);
        }

        let rollups = build_script_reference_rollup_state_over(
            std::mem::take(&mut state.versions),
            std::mem::take(&mut state.families),
            &state.mappings,
            &state.generic,
            &state.reference_info_map,
            lineage,
            at_block,
        )?;

        for (version_hash, labels_before) in &rollups.changed_versions {
            let info = rollups.versions.get(version_hash).ok_or_else(|| {
                anyhow::anyhow!(
                    "rollup names a changed version it does not hold: version=0x{}",
                    hex::encode(version_hash)
                )
            })?;
            batch.put_script_version(version_hash, info);
            // Type ID lineage (or any family rebind) must drop the old
            // by-family / by-label index rows; leaving them makes the next
            // label-import preflight see a contradictory family index.
            let prev_family = labels_before.as_ref().and_then(|l| l.family_id.as_ref());
            match (prev_family, info.family_id.as_ref()) {
                (Some(old), Some(new)) if old != new => {
                    batch.delete_script_version_by_family(old, version_hash);
                    batch.put_script_version_by_family(new, version_hash);
                }
                (Some(old), None) => {
                    batch.delete_script_version_by_family(old, version_hash);
                }
                (None, Some(new)) => {
                    batch.put_script_version_by_family(new, version_hash);
                }
                _ => {}
            }
            let prev_name = labels_before.as_ref().and_then(|l| l.name.as_ref());
            match (prev_name, info.name.as_ref()) {
                (Some(old), Some(new)) if old != new => {
                    batch.delete_script_version_by_label(old, version_hash);
                    batch.put_script_version_by_label(new, version_hash);
                }
                (Some(old), None) => {
                    batch.delete_script_version_by_label(old, version_hash);
                }
                (None, Some(new)) => {
                    batch.put_script_version_by_label(new, version_hash);
                }
                _ => {}
            }
        }
        for family_id in &rollups.changed_families {
            let info = rollups.families.get(family_id).ok_or_else(|| {
                anyhow::anyhow!(
                    "rollup names a changed family it does not hold: family={family_id}"
                )
            })?;
            batch.put_script_family(family_id, info);
        }
        state.versions = rollups.versions;
        state.families = rollups.families;
        Ok(())
    }

    /// Per-block script daily capacity/knowledge deltas.
    ///
    /// Every mutation goes through the batch overlay, which records the value
    /// as of the end of the previous block the first time a given block touches
    /// a given key. Its block journal entry is what restores these rows
    /// after a shallow fork.
    pub fn update_script_daily_deltas_batch(
        &self,
        changes: &EntityDailyChanges<ScriptDailyKey>,
        overlay: &mut EntityStatsOverlay,
    ) -> Result<()> {
        // One `multi_get` for every key this family touches, instead of a point
        // read per key inside the loop. The overlay keeps whatever a previous
        // writer already computed, so warming it can never resurrect a stale
        // pre-batch value (`prefetch_never_overwrites_a_value_the_batch_computed`).
        let mut prefetch_keys: Vec<Vec<u8>> = Vec::new();
        for (_, map) in changes.by_block() {
            for (key_parts, (capacity_delta, knowledge_delta)) in map {
                if *capacity_delta == 0 && *knowledge_delta == 0 {
                    continue;
                }
                let (code_hash, hash_type, is_type, date_yyyymmdd) = key_parts;
                prefetch_keys.push(
                    keys::encode_script_daily_key(code_hash, *hash_type, *is_type, *date_yyyymmdd)
                        .to_vec(),
                );
            }
        }
        prefetch_keys.sort_unstable();
        prefetch_keys.dedup();
        overlay.prefetch(self.store.as_ref(), &prefetch_keys)?;

        for (block, map) in changes.by_block() {
            for (key_parts, (capacity_delta, knowledge_delta)) in map {
                if *capacity_delta == 0 && *knowledge_delta == 0 {
                    continue;
                }
                let (code_hash, hash_type, is_type, date_yyyymmdd) = key_parts;
                let key =
                    keys::encode_script_daily_key(code_hash, *hash_type, *is_type, *date_yyyymmdd)
                        .to_vec();
                let ctx = || {
                    format!(
                        "script_daily code_hash=0x{} hash_type={} is_type={} date={}",
                        hex::encode(code_hash),
                        hash_type,
                        is_type,
                        date_yyyymmdd
                    )
                };
                let prev = overlay.current(self.store.as_ref(), &key)?;
                let next =
                    apply_daily_pair(prev.as_deref(), *capacity_delta, *knowledge_delta, &ctx)?;
                overlay.mutate(*block, &key, next)?;
            }
        }
        Ok(())
    }

    /// Test-only adapter: run a flat `(entity, delta)` map through the real
    /// per-block writer as a single block, then stage the overlay.
    ///
    /// The value semantics these callers assert (accumulate, delete on net
    /// zero, fail on a corrupt existing row) are unchanged by Task 2.3; the
    /// per-block journal semantics are covered by `entity_stats`' own unit tests
    /// and by `tests/entity_stats_rollback.rs`.
    #[cfg(test)]
    pub(crate) fn update_script_daily_deltas_batch_flat_for_test(
        &self,
        changes: &HashMap<(Vec<u8>, u8, bool, u32), (i128, i128)>,
        batch: &mut StoreBatch,
    ) -> Result<()> {
        let mut by_block = EntityDailyChanges::new();
        for (key, (capacity_delta, knowledge_delta)) in changes {
            by_block.add(1, key.clone(), *capacity_delta, *knowledge_delta)?;
        }
        let mut overlay = EntityStatsOverlay::standalone(self.store())?;
        self.update_script_daily_deltas_batch(&by_block, &mut overlay)?;
        overlay.stage_final(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use ckbadger_store::{CkbadgerStore, ScriptInfo, ScriptReferenceInfo};

    #[test]
    fn test_update_script_daily_deltas_batch_accumulates_and_deletes_zero_net() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let code_hash = vec![0xBB; 32];
        let date = 20240115u32;

        let mut first = HashMap::new();
        first.insert((code_hash.clone(), 1u8, false, date), (100i128, 60i128));
        let mut batch = StoreBatch::new(&store);
        writer
            .update_script_daily_deltas_batch_flat_for_test(&first, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let mut second = HashMap::new();
        second.insert((code_hash.clone(), 1u8, false, date), (-20i128, -10i128));
        let mut batch = StoreBatch::new(&store);
        writer
            .update_script_daily_deltas_batch_flat_for_test(&second, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let delta = store
            .get_script_daily_delta(&code_hash, 1, false, date)
            .unwrap()
            .unwrap();
        assert_eq!(delta.owned_capacity_delta, 80);
        assert_eq!(delta.owned_knowledge_delta, 50);

        let mut third = HashMap::new();
        third.insert((code_hash.clone(), 1u8, false, date), (-80i128, -50i128));
        let mut batch = StoreBatch::new(&store);
        writer
            .update_script_daily_deltas_batch_flat_for_test(&third, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let delta = store
            .get_script_daily_delta(&code_hash, 1, false, date)
            .unwrap();
        assert!(delta.is_none());
    }

    #[test]
    fn test_update_script_daily_deltas_batch_keeps_hash_type_forms_separate() {
        // Regression (B8 root cause): deltas of two hash_type forms sharing
        // the same code_hash bytes must land in independent rows.
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let code_hash = vec![0x9B; 32];
        let date = 20240115u32;

        let mut changes = HashMap::new();
        changes.insert((code_hash.clone(), 1u8, false, date), (500i128, 300i128));
        changes.insert((code_hash.clone(), 0u8, false, date), (98i128, 98i128));
        let mut batch = StoreBatch::new(&store);
        writer
            .update_script_daily_deltas_batch_flat_for_test(&changes, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let type_form = store
            .get_script_daily_delta(&code_hash, 1, false, date)
            .unwrap()
            .unwrap();
        assert_eq!(type_form.owned_capacity_delta, 500);
        assert_eq!(type_form.owned_knowledge_delta, 300);

        let data_form = store
            .get_script_daily_delta(&code_hash, 0, false, date)
            .unwrap()
            .unwrap();
        assert_eq!(data_form.owned_capacity_delta, 98);
        assert_eq!(data_form.owned_knowledge_delta, 98);
    }

    /// Lane rd/api-lock-names: the per-pair usage writer is the one script
    /// usage path (the lumped `script_info` writer is gone); an owned capacity
    /// its stored row cannot explain fails, rebuild-required.
    #[test]
    fn script_reference_usage_rejects_owned_capacity_underflow() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let reference = vec![0xAA; 32];
        let row = ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_capacity_sum: 100,
            lock_owned_capacity_sum: 100,
            lock_used_capacity_sum: 60,
            lock_owned_knowledge_sum: 60,
            ..Default::default()
        };
        let existing = HashMap::from([((reference.clone(), 1u8), Some(row))]);
        let changes = HashMap::from([((reference.clone(), 1u8, false), (0, -1, 0, -200, 0, -120))]);

        let mut batch = StoreBatch::new(&store);
        let err = writer
            .apply_script_reference_usage_deltas(&existing, &changes, &mut batch)
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("script reference lock owned_capacity_sum underflow"));
        // D-4c: the stored aggregate cannot explain the delta.
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
    }

    #[test]
    fn script_reference_usage_rejects_owned_knowledge_over_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let reference = vec![0xBB; 32];
        let row = ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            type_cells_count: 1,
            type_live_cells_count: 1,
            type_capacity_sum: 200,
            type_owned_capacity_sum: 200,
            type_used_capacity_sum: 100,
            type_owned_knowledge_sum: 100,
            ..Default::default()
        };
        let existing = HashMap::from([((reference.clone(), 1u8), Some(row))]);
        let changes = HashMap::from([((reference.clone(), 1u8, true), (0, 0, 0, 10, 0, 200))]);

        let mut batch = StoreBatch::new(&store);
        let err = writer
            .apply_script_reference_usage_deltas(&existing, &changes, &mut batch)
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("script reference type owned knowledge exceeds owned capacity"));
        // D-4c: an aggregate outside the range the chain can produce.
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
    }

    #[test]
    fn script_reference_usage_allows_capacity_sum_above_i64_max() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let reference = vec![0xCC; 32];
        let row = ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            lock_capacity_sum: i64::MAX as i128,
            lock_owned_capacity_sum: i64::MAX as i128,
            lock_used_capacity_sum: i64::MAX as i128 - 100,
            lock_owned_knowledge_sum: i64::MAX as i128 - 100,
            ..Default::default()
        };
        let existing = HashMap::from([((reference.clone(), 1u8), Some(row))]);
        let changes =
            HashMap::from([((reference.clone(), 1u8, false), (0, 0, 500, 500, 400, 400))]);

        let mut batch = StoreBatch::new(&store);
        writer
            .apply_script_reference_usage_deltas(&existing, &changes, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let updated = store
            .get_script_reference_info(1, &reference)
            .unwrap()
            .unwrap();
        assert_eq!(updated.lock_capacity_sum, i64::MAX as i128 + 500);
        assert_eq!(updated.lock_owned_capacity_sum, i64::MAX as i128 + 500);
        assert_eq!(updated.lock_used_capacity_sum, i64::MAX as i128 + 300);
        assert_eq!(updated.lock_owned_knowledge_sum, i64::MAX as i128 + 300);
    }

    #[test]
    fn script_reference_usage_accepts_capacity_delta_exceeding_i64() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let reference = vec![0xDD; 32];
        let row = ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            lock_cells_count: 1,
            lock_live_cells_count: 1,
            ..Default::default()
        };
        let existing = HashMap::from([((reference.clone(), 1u8), Some(row))]);
        let huge_delta = i128::from(i64::MAX) + 42;
        let changes = HashMap::from([(
            (reference.clone(), 1u8, false),
            (0, 0, huge_delta, huge_delta, 0, 0),
        )]);

        let mut batch = StoreBatch::new(&store);
        writer
            .apply_script_reference_usage_deltas(&existing, &changes, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let updated = store
            .get_script_reference_info(1, &reference)
            .unwrap()
            .unwrap();
        assert_eq!(updated.lock_capacity_sum, huge_delta);
        assert_eq!(updated.lock_owned_capacity_sum, huge_delta);
    }

    /// Lane rd/api-lock-names: the per-pair usage writer
    /// (`apply_script_reference_usage_deltas`) writes the pair's reference row
    /// only; the registry's label row (label import's alone) is left exactly
    /// as it was, and no other label row appears. A pin of this writer, not of
    /// the live path: it never wrote `script_info` at the base either. The
    /// live path's pin is `sync/batch.rs`
    /// `live_batch_writes_no_script_info_row_and_counts_each_pair_apart`, and
    /// a block's batch that wrote a label row is refused at commit (store.rs
    /// `label_import_is_the_only_writer_of_script_info`).
    #[test]
    fn script_usage_update_leaves_the_label_row_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let code_hash = vec![0x9b; 32];
        let label = ScriptInfo {
            name: "Default Lock".to_string(),
            deprecated: true,
            description: Some("mainnet default lock".to_string()),
            ..Default::default()
        };
        store.put_script_info_direct(&code_hash, 1, &label).unwrap();

        let existing = HashMap::from([((code_hash.clone(), 1u8), None)]);
        let changes = HashMap::from([((code_hash.clone(), 1u8, false), (1, 1, 100, 100, 61, 61))]);
        let mut batch = StoreBatch::new(&store);
        writer
            .apply_script_reference_usage_deltas(&existing, &changes, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        assert_eq!(
            store.list_script_infos().unwrap(),
            vec![((code_hash.clone(), 1), label)]
        );
        let usage = store
            .get_script_reference_info(1, &code_hash)
            .unwrap()
            .unwrap();
        assert_eq!(
            (
                usage.lock_cells_count,
                usage.lock_live_cells_count,
                usage.lock_owned_capacity_sum
            ),
            (1, 1, 100)
        );
    }

    #[test]
    fn test_update_script_reference_usage_batch_persists_distinct_hash_types() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let reference_hash = vec![0x7a; 32];
        let mut existing = HashMap::new();
        existing.insert(
            (reference_hash.clone(), 0u8),
            Some(ScriptReferenceInfo {
                reference_hash: reference_hash.clone(),
                hash_type: 0,
                lock_cells_count: 2,
                lock_live_cells_count: 2,
                lock_capacity_sum: 200,
                lock_owned_capacity_sum: 200,
                lock_used_capacity_sum: 120,
                lock_owned_knowledge_sum: 120,
                type_cells_count: 0,
                type_live_cells_count: 0,
                type_capacity_sum: 0,
                type_owned_capacity_sum: 0,
                type_used_capacity_sum: 0,
                type_owned_knowledge_sum: 0,
            }),
        );
        existing.insert((reference_hash.clone(), 1u8), None);

        let mut changes = HashMap::new();
        changes.insert(
            (reference_hash.clone(), 0u8, false),
            (1, 1, 100, 100, 61, 61),
        );
        changes.insert(
            (reference_hash.clone(), 1u8, true),
            (3, 2, 300, 300, 183, 183),
        );

        let mut batch = StoreBatch::new(&store);
        writer
            .apply_script_reference_usage_deltas(&existing, &changes, &mut batch)
            .unwrap();
        batch.commit().unwrap();

        let data_hash_info = store
            .get_script_reference_info(0, &reference_hash)
            .unwrap()
            .unwrap();
        assert_eq!(data_hash_info.lock_cells_count, 3);
        assert_eq!(data_hash_info.lock_live_cells_count, 3);
        assert_eq!(data_hash_info.lock_capacity_sum, 300);
        assert_eq!(data_hash_info.lock_owned_capacity_sum, 300);
        assert_eq!(data_hash_info.lock_used_capacity_sum, 181);
        assert_eq!(data_hash_info.lock_owned_knowledge_sum, 181);
        assert_eq!(data_hash_info.type_cells_count, 0);

        let type_hash_info = store
            .get_script_reference_info(1, &reference_hash)
            .unwrap()
            .unwrap();
        assert_eq!(type_hash_info.type_cells_count, 3);
        assert_eq!(type_hash_info.type_live_cells_count, 2);
        assert_eq!(type_hash_info.type_capacity_sum, 300);
        assert_eq!(type_hash_info.type_owned_capacity_sum, 300);
        assert_eq!(type_hash_info.type_used_capacity_sum, 183);
        assert_eq!(type_hash_info.type_owned_knowledge_sum, 183);
        assert_eq!(type_hash_info.lock_cells_count, 0);
    }

    #[test]
    fn persisted_mainnet_mnft_lineage_survives_bundled_reimport() {
        assert_persisted_mainnet_lineage_survives_bundled_reimport(
            "m-nft-issuer",
            "b59879b6ea6fff985223117fa499ce84f8cfb028c4ffdfdf5d3ec19e905a11ed",
        );
    }

    #[test]
    fn persisted_mainnet_joyid_lineage_survives_bundled_reimport() {
        assert_persisted_mainnet_lineage_survives_bundled_reimport(
            "joyid",
            "d23761b364210735c19c60561d213fb3beae2fd6172743719eff6920e020baac",
        );
    }

    fn script_startup_rows(
        store: &CkbadgerStore,
    ) -> std::collections::BTreeMap<(String, Vec<u8>), Vec<u8>> {
        [
            ckbadger_store::CF_SCRIPT_VERSIONS,
            ckbadger_store::CF_SCRIPT_VERSIONS_BY_FAMILY,
            ckbadger_store::CF_SCRIPT_VERSIONS_BY_LABEL,
            ckbadger_store::CF_SCRIPT_FAMILIES,
            ckbadger_store::CF_SCRIPT_REFERENCE_INFO,
            ckbadger_store::CF_SCRIPT_REFERENCE_TO_VERSION,
        ]
        .into_iter()
        .flat_map(|cf| {
            store
                .iterator_cf(store.cf(cf), rocksdb::IteratorMode::Start)
                .map(move |row| {
                    let (key, value) = row.unwrap();
                    ((cf.to_owned(), key.to_vec()), value.to_vec())
                })
        })
        .collect()
    }

    fn assert_persisted_mainnet_lineage_survives_bundled_reimport(
        family: &str,
        foreign_reference_hex: &str,
    ) {
        // These compact cases were verified read-only with get_block_by_number
        // on 2026-10-27: native Type ID script hashes and ELF data hashes were
        // recomputed from the node's actual bytes. Keep block/tx/outpoint/type
        // provenance in the fixture; do not fabricate ELF bytes for these hashes.
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/native_typeid_lineage_mainnet_startup_cases.json"
        )))
        .unwrap();
        let case = cases.iter().find(|case| case["family"] == family).unwrap();
        let decode = |field: &str| {
            hex::decode(case[field].as_str().unwrap().trim_start_matches("0x")).unwrap()
        };
        let reference = decode("reference_hash");
        let binary = decode("binary_hash");
        let block = case["block_number"].as_i64().unwrap();
        let script: crate::rpc::Script =
            serde_json::from_value(case["type_script"].clone()).unwrap();
        assert_eq!(
            crate::parser::ScriptParser::compute_script_hash(&script),
            reference
        );
        let foreign_reference = hex::decode(foreign_reference_hex).unwrap();

        let tuples: Vec<(String, String, i64)> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/native_typeid_lineage_mainnet_0_12m.json"
        )))
        .unwrap();
        assert_eq!(tuples.len(), 471);
        let mut observations: Vec<_> = tuples
            .into_iter()
            .map(|(reference, binary, block_number)| TypeIdCodeChange {
                reference_hash: hex::decode(reference).unwrap(),
                version_hash: Some(hex::decode(binary).unwrap()),
                block_number,
            })
            .collect();
        let joyid = cases.iter().find(|case| case["family"] == "joyid").unwrap();
        observations.push(TypeIdCodeChange {
            reference_hash: hex::decode(
                joyid["reference_hash"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches("0x"),
            )
            .unwrap(),
            version_hash: Some(
                hex::decode(
                    joyid["binary_hash"]
                        .as_str()
                        .unwrap()
                        .trim_start_matches("0x"),
                )
                .unwrap(),
            ),
            block_number: joyid["block_number"].as_i64().unwrap(),
        });
        assert!(observations.iter().any(|observation| {
            observation.reference_hash == reference
                && observation.version_hash.as_ref() == Some(&binary)
                && observation.block_number == block
        }));
        let current_binary = observations
            .iter()
            .rev()
            .find(|observation| observation.reference_hash == reference)
            .unwrap()
            .version_hash
            .clone()
            .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let domain_path = dir.path().join("domain");
        let append_path = dir.path().join("append");
        let payload_key = keys::encode_outpoint(&[0x76; 32], 0);
        let (expected_rows, expected_version, expected_payload) = {
            let store = Arc::new(CkbadgerStore::open_domain(&domain_path).unwrap());
            let append = Arc::new(CkbadgerStore::open_append_only(&append_path).unwrap());
            let imported =
                crate::label_import::run_label_import_bundled(&store, "mainnet").unwrap();
            assert!(imported.errors.is_empty(), "{:?}", imported.errors);
            assert!(store.get_script_version(&binary).unwrap().is_none());
            let writer = BatchWriter::new(store.clone(), append.clone());

            // Synthetic nonzero usage exercises every rollup field, independently
            // of the exact chain deployment observations. Only domain is mutable.
            let changes = HashMap::from([
                ((reference.clone(), 1, false), (9, 7, 900, 700, 549, 427)),
                ((reference.clone(), 1, true), (5, 3, 500, 300, 305, 183)),
            ]);
            let mut batch = StoreBatch::new(&store);
            let infos = writer
                .update_script_reference_usage_batch(&changes, &mut batch)
                .unwrap();
            let rollup = build_script_reference_rollup_state_with_lineage(
                &store,
                vec![((reference.clone(), 1), Some(current_binary.clone()))],
                &GenericTypeCodes::new(),
                infos,
                &observations,
                0,
            )
            .unwrap();
            // Persist the shared rollup exactly as bulk final materialization:
            // version/family/index rows, and only the observed current binding.
            // There is no undo on the bulk path and no chain replay on reopen.
            batch.put_script_reference_to_version(1, &reference, &current_binary);
            for (hash, version) in rollup.versions {
                batch.put_script_version(&hash, &version);
                if let Some(family) = &version.family_id {
                    batch.put_script_version_by_family(family, &hash);
                }
                if let Some(name) = &version.name {
                    batch.put_script_version_by_label(name, &hash);
                }
            }
            for (family, info) in rollup.families {
                batch.put_script_family(&family, &info);
            }
            batch.commit().unwrap();
            let version = store.get_script_version(&binary).unwrap().unwrap();
            assert_eq!(version.family_id.as_deref(), Some(family));
            assert_eq!(version.canonical_reference_hash, Some(reference.clone()));
            assert_eq!(version.canonical_hash_type, Some(1));
            assert_eq!(
                version.type_id_deployments,
                vec![(reference.clone(), block)]
            );
            assert!(version.registered_references.is_empty());
            let info = store.get_script_family(family).unwrap().unwrap();
            assert_eq!((info.cells_count, info.live_cells_count), (14, 10));
            assert_eq!(
                (info.owned_capacity_sum, info.owned_knowledge_sum),
                (1000, 610)
            );

            // An unrelated immutable payload guards the store boundary. The
            // metadata import and rollup must never update/delete append-only CF_CELLS.
            let mut payload = StoreBatch::new(&append);
            payload
                .put_cell_payload(
                    &payload_key,
                    &ckbadger_store::LiveCellInfo {
                        capacity: 10000,
                        lock_code_hash: [0x22; 32],
                        lock_hash_type: 1,
                        lock_args: vec![],
                        type_code_hash: None,
                        type_hash_type: None,
                        type_args: None,
                        data_size: 0,
                        udt_amount: None,
                        data_hash: None,
                    },
                )
                .unwrap();
            payload.commit().unwrap();
            (
                script_startup_rows(&store),
                version,
                append
                    .get_cf(append.cf_cells(), &payload_key)
                    .unwrap()
                    .unwrap(),
            )
        }; // All writer/store handles drop here: no in-memory lineage survives.

        for startup in 1..=2 {
            let store = Arc::new(CkbadgerStore::open_domain(&domain_path).unwrap());
            let append = Arc::new(CkbadgerStore::open_append_only(&append_path).unwrap());
            assert_eq!(
                script_startup_rows(&store),
                expected_rows,
                "before startup {startup}"
            );
            let imported =
                crate::label_import::run_label_import_bundled(&store, "mainnet").unwrap();
            assert!(imported.errors.is_empty(), "{:?}", imported.errors);
            // Startup writes no script rollup row (B-5c): the import is the
            // only step that may touch these rows, and it must change none.
            let imported_version = store.get_script_version(&binary).unwrap().unwrap();
            let family_key = keys::encode_script_version_by_family_key(family, &binary);
            let label_key = keys::encode_script_version_by_label_key(
                expected_version.name.as_deref().unwrap(),
                &binary,
            );
            let family_index = store
                .get_cf(store.cf_script_versions_by_family(), &family_key)
                .unwrap();
            let label_index = store
                .get_cf(store.cf_script_versions_by_label(), &label_key)
                .unwrap();
            assert_eq!(
                imported_version, expected_version,
                "{family} lost persisted lineage metadata during startup {startup}"
            );
            assert_eq!(
                family_index,
                Some(vec![]),
                "{family} family index after import"
            );
            assert_eq!(
                label_index,
                Some(vec![]),
                "{family} label index after import"
            );
            assert_eq!(
                script_startup_rows(&store),
                expected_rows,
                "after startup {startup}"
            );
            let versions = store.list_script_versions().unwrap();
            assert!(
                versions.iter().all(|(_, version)| !version
                    .registered_references
                    .iter()
                    .any(|(anchor, _)| anchor == &foreign_reference)),
                "{family} imported a testnet anchor on mainnet"
            );
            let membership = ckbadger_store::ScriptFamilyMembershipIndex::new(
                versions.iter().map(|(_, version)| version),
                std::iter::empty(),
                0,
            )
            .unwrap();
            assert_eq!(
                membership
                    .resolve_family(&reference, 1, Some(&current_binary))
                    .unwrap(),
                Some(family)
            );
            assert_eq!(
                append.get_cf(append.cf_cells(), &payload_key).unwrap(),
                Some(expected_payload.clone())
            );
        }
    }

    #[test]
    fn real_mainnet_type_id_deployments_preserve_imported_family_boundaries() {
        // Exact native Type ID ELF outputs at heights 0..=12,000,000, collected
        // read-only from the node. Each tuple is (type hash, binary hash, block).
        let tuples: Vec<(String, String, i64)> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/native_typeid_lineage_mainnet_0_12m.json"
        )))
        .unwrap();
        assert_eq!(tuples.len(), 471);
        let observations: Vec<_> = tuples
            .into_iter()
            .map(|(reference, binary, block)| TypeIdCodeChange {
                reference_hash: hex::decode(reference).unwrap(),
                version_hash: Some(hex::decode(binary).unwrap()),
                block_number: block,
            })
            .collect();
        assert!(observations
            .windows(2)
            .all(|pair| pair[0].block_number <= pair[1].block_number));
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let result = crate::label_import::run_label_import_bundled(&store, "mainnet").unwrap();
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let imported: HashMap<_, _> = store.list_script_versions().unwrap().into_iter().collect();
        let rollup = build_script_reference_rollup_state_with_lineage(
            &store,
            vec![],
            &GenericTypeCodes::new(),
            HashMap::new(),
            &observations,
            12_000_000,
        )
        .unwrap();
        let versions: HashMap<_, _> = rollup.versions.into_iter().collect();
        let families: HashMap<_, _> = rollup.families.into_iter().collect();
        // The fixture's last block, and the block the bundled registry declares the first `.bit`
        // account deployment retired at (registry 14): the index at either refuses a deployment
        // under the declared reference at or past that block, so building it is the check that
        // none of the 471 is (D6).
        let membership_at = |block: i64| {
            ckbadger_store::ScriptFamilyMembershipIndex::new(
                versions.values(),
                families.values(),
                block,
            )
            .unwrap()
        };
        let membership = membership_at(12_000_000);
        let copy = hex::decode("e305abb02155db4393497ac45377808b7210bee5a0fe9b28f3e793d35714fec2")
            .unwrap();
        assert_eq!(
            families["bit-account-first-deployment"].retired_type_id,
            Some(ckbadger_store::types::RetiredTypeId {
                reference_hash: copy.clone(),
                retired_at_block: 4_919_802,
            })
        );
        let latest_under_copy = observations
            .iter()
            .filter(|observation| observation.reference_hash == copy)
            .map(|observation| observation.block_number)
            .max();
        assert_eq!(
            latest_under_copy,
            Some(4_872_142),
            "no deployment at or past 4,919,802"
        );
        assert!(versions.values().all(|version| !version
            .registered_references
            .iter()
            .any(|(reference, _)| reference == &copy)));
        let mut copied_families = std::collections::BTreeSet::new();
        let mut copy_observations = 0;
        for observation in &observations {
            let hash = observation.version_hash.as_ref().unwrap();
            let version = &versions[hash];
            assert!(version
                .type_id_deployments
                .contains(&(observation.reference_hash.clone(), observation.block_number)));
            if observation.reference_hash == copy {
                copy_observations += 1;
                // below the declared block the copy follows the binary it runs
                assert_eq!(
                    membership_at(4_919_801)
                        .resolve_family(&copy, 1, Some(hash))
                        .unwrap(),
                    version.family_id.as_deref()
                );
                if let Some(family) = &version.family_id {
                    copied_families.insert(family.as_str());
                }
            }
        }
        assert_eq!(copy_observations, 6);
        assert_eq!(
            copied_families,
            std::collections::BTreeSet::from(["bit-account", "bit-lock"])
        );
        // Registry 14: the copy the registry declares has, retired at or past its block, the
        // declared family; one block before, the old rule (no family once retired). The other
        // retired unregistered copies of the same binaries keep the old rule at every block.
        assert_eq!(
            membership.resolve_family(&copy, 1, None).unwrap(),
            Some("bit-account-first-deployment")
        );
        assert_eq!(
            membership_at(4_919_802)
                .resolve_family(&copy, 1, None)
                .unwrap(),
            Some("bit-account-first-deployment")
        );
        assert_eq!(
            membership_at(4_919_801)
                .resolve_family(&copy, 1, None)
                .unwrap(),
            None,
            "unregistered copy has no permanent family after retirement"
        );
        for undeclared in [
            "303ead37be5eebfcf3504847155538cb623a26f237609df24bd296750c123078",
            "5ecd4a2a4a19e8d27a681783ba31da02ae21723c3f572b3a74d1a291b4608ab2",
        ] {
            let undeclared = hex::decode(undeclared).unwrap();
            assert!(observations
                .iter()
                .any(|observation| observation.reference_hash == undeclared));
            assert_eq!(membership.declared_family(&undeclared), None);
            assert_eq!(
                membership.resolve_family(&undeclared, 1, None).unwrap(),
                None,
                "an undeclared retired copy keeps the old clause"
            );
            // bound to the .bit lock binary it ran, it is that binary's family
            let bit_lock =
                hex::decode("e683b04139344768348499c23eb1326d5a52d6db006c0d2fece00a831f3660d7")
                    .unwrap();
            assert_eq!(
                membership
                    .resolve_family(&undeclared, 1, Some(&bit_lock))
                    .unwrap(),
                Some("bit-lock")
            );
        }
        // the declaration registers no binary: the declared family has no version
        assert!(versions
            .values()
            .all(|version| version.family_id.as_deref() != Some("bit-account-first-deployment")));
        for (hash, version) in &versions {
            match imported.get(hash) {
                Some(seed) => {
                    assert_eq!(version.registered_references, seed.registered_references);
                    assert_eq!(
                        version.canonical_reference_hash,
                        seed.canonical_reference_hash
                    );
                    assert_eq!(version.canonical_hash_type, seed.canonical_hash_type);
                }
                None => assert!(
                    version.registered_references.is_empty(),
                    "chain discovery must never invent registration"
                ),
            }
        }
    }

    /// Protocol drift round, lane X: the shape that stopped the round's first
    /// testnet bed in bulk finalize, against the BUNDLED testnet registry
    /// (`xudt.toml`, `usdi-asset.toml`). Chain facts (a testnet node, read by
    /// the lead 2026-12-06): USDI Asset's registered Type ID `0xcc9dc33e…7037`
    /// deployed the standard xUDT binary `0x50bd8d66…1b95` at block 15,069,956
    /// and replaced it with USDI Asset's own `0x28a734e1…94d8` at 15,880,637;
    /// xUDT's own Type ID `0x25c29dc3…75bb` runs `0x50bd8d66…` (its deployment
    /// block is not among the facts read: 10,000,000 stands for "before").
    /// The rollup bulk finalize and the live per-block rollup share
    /// (`build_script_reference_rollup_state_with_lineage`), at the three
    /// heights, with usage made up per reference form: it stops nowhere, the
    /// xUDT binary keeps its family and registrations (no re-label, no WARN),
    /// USDI Asset's Type ID is counted in USDI Asset whatever it runs, the
    /// xUDT binary's data form and Type ID in xUDT, nothing twice in a family,
    /// and a version's usage is the sum over the references that run it now.
    #[test]
    fn the_real_testnet_usdi_shape_against_the_bundled_registry_stops_nothing() {
        let hash = |text: &str| hex::decode(text).unwrap();
        let xudt_type_id = hash("25c29dc317811a6f6f3985a7a9ebc4838bd388d19d0feeecf0bcd60f6c0975bb");
        let usdi_type_id = hash("cc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037");
        let xudt_binary = hash("50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95");
        let usdi_binary = hash("28a734e118e2f972004f44063a2e795088ca2ed1340dc48ad85ac9d84dcc94d8");
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let imported = crate::label_import::run_label_import_bundled(&store, "testnet").unwrap();
        assert!(imported.errors.is_empty(), "{:?}", imported.errors);
        let imported_xudt = store.get_script_version(&xudt_binary).unwrap().unwrap();
        assert_eq!(imported_xudt.family_id.as_deref(), Some("xudt"));
        assert!(imported_xudt
            .registered_references
            .contains(&(xudt_type_id.clone(), 1)));
        let usage = |reference: &[u8], hash_type: u8, cells: i64| ScriptReferenceInfo {
            reference_hash: reference.to_vec(),
            hash_type,
            type_cells_count: cells,
            type_live_cells_count: cells,
            type_capacity_sum: i128::from(cells) * 300,
            type_used_capacity_sum: i128::from(cells) * 183,
            type_owned_capacity_sum: i128::from(cells) * 300,
            type_owned_knowledge_sum: i128::from(cells) * 183,
            ..Default::default()
        };
        let observe = |reference: &[u8], binary: &[u8], block: i64| TypeIdCodeChange {
            reference_hash: reference.to_vec(),
            version_hash: Some(binary.to_vec()),
            block_number: block,
        };
        let lineage = [
            observe(&xudt_type_id, &xudt_binary, 10_000_000),
            observe(&usdi_type_id, &xudt_binary, 15_069_956),
            observe(&usdi_type_id, &usdi_binary, 15_880_637),
        ];
        // (height, lineage observed by then, what USDI's Type ID runs, its
        // cells, the xUDT binary's version usage, USDI's version usage)
        for (height, observed, usdi_runs, usdi_cells, xudt_version_cells, usdi_version_cells) in [
            (15_069_955, 1, None, 0, 5, 0),
            (15_069_956, 2, Some(&xudt_binary), 4, 9, 0),
            (15_880_637, 3, Some(&usdi_binary), 4, 5, 4),
        ] {
            let mut mappings = vec![
                ((xudt_type_id.clone(), 1), Some(xudt_binary.clone())),
                ((xudt_binary.clone(), 2), Some(xudt_binary.clone())),
            ];
            let mut infos = HashMap::from([
                ((xudt_type_id.clone(), 1), usage(&xudt_type_id, 1, 3)),
                ((xudt_binary.clone(), 2), usage(&xudt_binary, 2, 2)),
            ]);
            if let Some(binary) = usdi_runs {
                mappings.push(((usdi_type_id.clone(), 1), Some(binary.clone())));
                infos.insert(
                    (usdi_type_id.clone(), 1),
                    usage(&usdi_type_id, 1, usdi_cells),
                );
            }
            let (rollup, warnings) =
                crate::label_import::test_log_capture::capture_warnings(|| {
                    build_script_reference_rollup_state_with_lineage(
                        &store,
                        mappings,
                        &GenericTypeCodes::new(),
                        infos,
                        &lineage[..observed],
                        height,
                    )
                });
            let rollup = rollup.unwrap_or_else(|error| panic!("at {height}: {error:#}"));
            assert!(
                !warnings.contains("rebinding"),
                "no binary is re-labelled at {height}: {warnings}"
            );
            let xudt = &rollup.versions[&xudt_binary];
            assert_eq!(xudt.family_id.as_deref(), Some("xudt"), "at {height}");
            assert_eq!(xudt.name, imported_xudt.name, "at {height}");
            assert_eq!(
                xudt.registered_references, imported_xudt.registered_references,
                "the registry's registrations stay at {height}"
            );
            assert_eq!(
                (
                    xudt.canonical_reference_hash.as_ref(),
                    xudt.canonical_hash_type
                ),
                (
                    imported_xudt.canonical_reference_hash.as_ref(),
                    imported_xudt.canonical_hash_type
                ),
                "at {height}"
            );
            let mut deployments = vec![(xudt_type_id.clone(), 10_000_000)];
            if observed >= 2 {
                deployments.push((usdi_type_id.clone(), 15_069_956));
            }
            assert_eq!(xudt.type_id_deployments, deployments, "at {height}");
            assert_eq!(xudt.type_cells_count, xudt_version_cells, "at {height}");
            let usdi = &rollup.versions[&usdi_binary];
            assert_eq!(usdi.family_id.as_deref(), Some("usdi-asset"));
            assert_eq!(usdi.type_cells_count, usdi_version_cells, "at {height}");
            let families = &rollup.families;
            assert_eq!(
                families["xudt"].type_cells_count, 5,
                "xUDT counts its Type ID (3) and its binary's data form (2) at {height}"
            );
            assert_eq!(
                families["usdi-asset"].type_cells_count, usdi_cells,
                "USDI Asset counts its Type ID's cells, whatever it runs, at {height}"
            );
            assert_eq!(families["usdi-asset"].versions_count, 1, "at {height}");
        }
    }

    /// Lane X: the mainnet arrangement (`xudt.toml`'s two mainnet versions:
    /// the xUDT binary by `data1` and by USDI's mainnet Type ID
    /// `0xbfa35a9c…6bfc`, the registry edit `ee1f3a1e`) is unchanged by the
    /// rule: its deployment at block 14,861,099 leaves the binary's row as
    /// label import wrote it, but for the deployment, and both forms count in
    /// xUDT.
    #[test]
    fn the_mainnet_usdi_type_id_under_xudt_keeps_its_rows() {
        let hash = |text: &str| hex::decode(text).unwrap();
        let usdi_type_id = hash("bfa35a9c38a676682b65ade8f02be164d48632281477e36f8dc2f41f79e56bfc");
        let xudt_binary = hash("50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95");
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let imported = crate::label_import::run_label_import_bundled(&store, "mainnet").unwrap();
        assert!(imported.errors.is_empty(), "{:?}", imported.errors);
        let before = store.get_script_version(&xudt_binary).unwrap().unwrap();
        assert_eq!(before.family_id.as_deref(), Some("xudt"));
        assert!(before
            .registered_references
            .contains(&(usdi_type_id.clone(), 1)));
        assert!(before
            .registered_references
            .contains(&(xudt_binary.clone(), 2)));
        let info = |reference: &[u8], hash_type: u8| ScriptReferenceInfo {
            reference_hash: reference.to_vec(),
            hash_type,
            type_cells_count: 2,
            type_live_cells_count: 2,
            ..Default::default()
        };
        let rollup = build_script_reference_rollup_state_with_lineage(
            &store,
            vec![
                ((usdi_type_id.clone(), 1), Some(xudt_binary.clone())),
                ((xudt_binary.clone(), 2), Some(xudt_binary.clone())),
            ],
            &GenericTypeCodes::new(),
            HashMap::from([
                ((usdi_type_id.clone(), 1), info(&usdi_type_id, 1)),
                ((xudt_binary.clone(), 2), info(&xudt_binary, 2)),
            ]),
            &[TypeIdCodeChange {
                reference_hash: usdi_type_id.clone(),
                version_hash: Some(xudt_binary.clone()),
                block_number: 14_861_099,
            }],
            21_000_000,
        )
        .unwrap();
        let after = &rollup.versions[&xudt_binary];
        assert_eq!(
            ScriptVersionInfo {
                type_id_deployments: vec![],
                type_cells_count: 0,
                type_live_cells_count: 0,
                ..after.clone()
            },
            before,
            "the row label import wrote, but for the deployment and its usage"
        );
        assert_eq!(after.type_id_deployments, vec![(usdi_type_id, 14_861_099)]);
        assert_eq!(after.type_cells_count, 4);
        assert_eq!(rollup.families["xudt"].type_cells_count, 4);
        assert!(!rollup.families.contains_key("usdi-asset"));
    }

    #[test]
    fn unregistered_type_id_copy_preserves_imported_canonical_reference() {
        let version_hash = vec![0x41; 32];
        let registered = vec![0x51; 32];
        let copy = vec![0xe3; 32];
        let original = ScriptVersionInfo {
            version_hash: version_hash.clone(),
            family_id: Some("family".into()),
            registered_references: vec![(registered.clone(), 1)],
            canonical_reference_hash: Some(registered.clone()),
            canonical_hash_type: Some(1),
            ..Default::default()
        };
        let mut versions = HashMap::from([(version_hash.clone(), original)]);
        let templates = super::type_id_family_templates(&versions).unwrap();
        super::apply_type_id_lineage(
            &mut versions,
            &templates,
            &super::TypeIdCodeChange {
                reference_hash: copy.clone(),
                version_hash: Some(version_hash.clone()),
                block_number: 4_872_142,
            },
        )
        .unwrap();
        let result = &versions[&version_hash];
        assert_eq!(result.canonical_reference_hash, Some(registered.clone()));
        assert_eq!(result.registered_references, vec![(registered, 1)]);
        assert_eq!(result.type_id_deployments, vec![(copy.clone(), 4_872_142)]);
        assert!(!super::type_id_family_templates(&versions)
            .unwrap()
            .contains_key(&copy));
    }

    #[test]
    fn type_id_lineage_priority_rebinds_conflicting_metadata_family() {
        // Binary already tagged by metadata-by-data-hash with family A; a
        // registered type-id template for family B observes the same binary.
        // Lineage priority binds to the template family instead of bailing.
        let version_hash = vec![0x42; 32];
        let registered = vec![0x52; 32];
        let mut versions = HashMap::from([(
            version_hash.clone(),
            ScriptVersionInfo {
                version_hash: version_hash.clone(),
                family_id: Some("metadata-family".into()),
                name: Some("from-data-hash".into()),
                registered_references: vec![(vec![0xaa; 32], 0)],
                canonical_reference_hash: Some(vec![0xaa; 32]),
                canonical_hash_type: Some(0),
                deprecated: true,
                ..Default::default()
            },
        )]);
        versions.insert(
            vec![0x99; 32],
            ScriptVersionInfo {
                version_hash: vec![0x99; 32],
                family_id: Some("template-family".into()),
                name: Some("Template Name".into()),
                category: Some("lock".into()),
                website: Some("https://example.invalid".into()),
                description: Some("registered template".into()),
                registered_references: vec![(registered.clone(), 1)],
                canonical_reference_hash: Some(registered.clone()),
                canonical_hash_type: Some(1),
                ..Default::default()
            },
        );
        let templates = super::type_id_family_templates(&versions).unwrap();
        assert!(templates.contains_key(&registered));
        super::apply_type_id_lineage(
            &mut versions,
            &templates,
            &super::TypeIdCodeChange {
                reference_hash: registered.clone(),
                version_hash: Some(version_hash.clone()),
                block_number: 100,
            },
        )
        .unwrap();
        let result = &versions[&version_hash];
        assert_eq!(result.family_id.as_deref(), Some("template-family"));
        assert_eq!(result.name.as_deref(), Some("Template Name"));
        assert_eq!(result.category.as_deref(), Some("lock"));
        assert_eq!(result.website.as_deref(), Some("https://example.invalid"));
        assert_eq!(result.description.as_deref(), Some("registered template"));
        assert!(
            result.registered_references.is_empty(),
            "rebind must drop the conflicting family's imported registrations"
        );
        assert_eq!(
            (
                result.canonical_reference_hash.as_deref(),
                result.canonical_hash_type
            ),
            (Some(registered.as_slice()), Some(1)),
            "rebind must replace the conflicting family's canonical data reference"
        );
        assert!(
            !result.deprecated,
            "rebind must drop the conflicting family's deprecation flag"
        );
        assert_eq!(result.type_id_deployments, vec![(registered, 100)]);
    }

    #[test]
    fn type_id_lineage_rebind_drops_old_indexes_and_label_import_survives_restart() {
        // F1: after lineage rebinds a binary from metadata-family to
        // template-family, old by-family/by-label rows must be deleted and the
        // next label-import startup must not fatal on the conflict.
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path().join("domain")).unwrap());
        let append = Arc::new(CkbadgerStore::open_append_only(dir.path().join("append")).unwrap());
        let writer = BatchWriter::new(store.clone(), append.clone());
        let binary = vec![0x42; 32];
        let registered = vec![0x52; 32];
        let type_id = ckbadger_store::keys::TYPE_ID_CODE_HASH.to_vec();

        store
            .put_script_version(
                &binary,
                &ScriptVersionInfo {
                    version_hash: binary.clone(),
                    family_id: Some("metadata-family".into()),
                    name: Some("From Data Hash".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version_by_family_direct("metadata-family", &binary)
            .unwrap();
        store
            .insert_script_version_by_label("From Data Hash", &binary)
            .unwrap();
        store
            .put_script_version(
                &[0x99; 32],
                &ScriptVersionInfo {
                    version_hash: vec![0x99; 32],
                    family_id: Some("template-family".into()),
                    name: Some("Template Family".into()),
                    registered_references: vec![(registered.clone(), 1)],
                    canonical_reference_hash: Some(registered.clone()),
                    canonical_hash_type: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_family_direct(
                "template-family",
                &ScriptFamilyInfo {
                    family_id: "template-family".into(),
                    name: "Template Family".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_family_direct(
                "metadata-family",
                &ScriptFamilyInfo {
                    family_id: "metadata-family".into(),
                    name: "From Data Hash".into(),
                    ..Default::default()
                },
            )
            .unwrap();

        let data = b"\x7fELFrebound".to_vec();
        let data_hash: [u8; 32] = binary.as_slice().try_into().unwrap();
        let cell = crate::parser::cell::ParsedCell {
            capacity: 10_000,
            lock_code_hash: vec![0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            lock_script_hash: vec![0x11; 32],
            type_code_hash: Some(type_id),
            type_hash_type: Some(1),
            type_args: Some(vec![0x33; 32]),
            type_script_hash: Some(registered.clone()),
            data_hash,
            data_size: data.len() as i32,
            data,
        };
        let tx = crate::sync::types::TxData {
            hash: [0x44; 32],
            block_number: 100,
            tx_index: 1,
            inputs_count: 0,
            outputs_count: 1,
            is_cellbase: false,
            inputs: vec![],
            cells: vec![cell],
            witnesses: vec![],
            total_input_capacity: 0,
            total_output_capacity: 10_000,
            fee: 0,
            tx_size: 0,
            cycles: None,
            timestamp: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            semantic_tags: 0,
        };
        let mut batch = StoreBatch::new(&store);
        writer
            .materialize_script_versions_and_families_with_chain(
                &[],
                std::slice::from_ref(&tx),
                &HashMap::new(),
                &HashMap::new(),
                &crate::sync::types::derive_input_script_hashes(
                    std::slice::from_ref(&tx),
                    &HashMap::new(),
                    &HashMap::new(),
                ),
                &mut batch,
            )
            .unwrap();
        batch.commit().unwrap();

        let version = store.get_script_version(&binary).unwrap().unwrap();
        assert_eq!(version.family_id.as_deref(), Some("template-family"));
        assert!(
            !store
                .list_script_version_hashes_by_family("metadata-family")
                .unwrap()
                .contains(&binary),
            "old by-family index must be deleted on lineage rebind"
        );
        assert!(store
            .list_script_version_hashes_by_family("template-family")
            .unwrap()
            .contains(&binary));
        assert!(
            !store
                .list_script_version_hashes_by_label("From Data Hash")
                .unwrap()
                .contains(&binary),
            "old by-label index must be deleted on lineage rebind"
        );

        // Restart path: metadata still lists the binary under the old family.
        // Label import must accept Type ID lineage priority instead of aborting.
        let metadata_family = serde_json::from_value(serde_json::json!({
            "metadata_slug": "metadata-family",
            "name": "From Data Hash",
            "mainnet": {"versions": [{
                "version_hash": format!("0x{}", hex::encode(&binary)),
                "canonical_ref_hash": format!("0x{}", "aa".repeat(32)),
                "canonical_hash_type": "data1"
            }]}
        }))
        .unwrap();
        let template_family = serde_json::from_value(serde_json::json!({
            "metadata_slug": "template-family",
            "name": "Template Family",
            "mainnet": {"versions": [{
                "version_hash": format!("0x{}", "99".repeat(32)),
                "canonical_ref_hash": format!("0x{}", hex::encode(&registered)),
                "canonical_hash_type": "type"
            }]}
        }))
        .unwrap();
        let result = crate::label_import::import_all(
            store.as_ref(),
            "mainnet",
            &[],
            &[metadata_family, template_family],
        )
        .unwrap();
        assert!(
            result.errors.is_empty(),
            "label import after lineage rebind must not fail: {:?}",
            result.errors
        );
        assert_eq!(
            store
                .get_script_version(&binary)
                .unwrap()
                .unwrap()
                .family_id
                .as_deref(),
            Some("template-family"),
            "metadata must not steal lineage-owned binary"
        );
    }

    #[test]
    fn type_id_lineage_rebind_undo_restores_old_family_indexes() {
        // G1: deleting old by-family/by-label rows must record undo pre-images,
        // otherwise rolling back the rebind block restores the version row but
        // permanently drops the old family's index membership.
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path().join("domain")).unwrap());
        let append = Arc::new(CkbadgerStore::open_append_only(dir.path().join("append")).unwrap());
        let writer = BatchWriter::new(store.clone(), append.clone());
        crate::db::writer::journal_test_support::journaled_headers(&store, 100..=100);
        let binary = vec![0x42; 32];
        let registered = vec![0x52; 32];
        let type_id = ckbadger_store::keys::TYPE_ID_CODE_HASH.to_vec();

        store
            .put_script_version(
                &binary,
                &ScriptVersionInfo {
                    version_hash: binary.clone(),
                    family_id: Some("metadata-family".into()),
                    name: Some("From Data Hash".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version_by_family_direct("metadata-family", &binary)
            .unwrap();
        store
            .insert_script_version_by_label("From Data Hash", &binary)
            .unwrap();
        store
            .put_script_version(
                &[0x99; 32],
                &ScriptVersionInfo {
                    version_hash: vec![0x99; 32],
                    family_id: Some("template-family".into()),
                    name: Some("Template Family".into()),
                    registered_references: vec![(registered.clone(), 1)],
                    canonical_reference_hash: Some(registered.clone()),
                    canonical_hash_type: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_family_direct(
                "template-family",
                &ScriptFamilyInfo {
                    family_id: "template-family".into(),
                    name: "Template Family".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_family_direct(
                "metadata-family",
                &ScriptFamilyInfo {
                    family_id: "metadata-family".into(),
                    name: "From Data Hash".into(),
                    ..Default::default()
                },
            )
            .unwrap();

        let data = b"\x7fELFrebound".to_vec();
        let data_hash: [u8; 32] = binary.as_slice().try_into().unwrap();
        let cell = crate::parser::cell::ParsedCell {
            capacity: 10_000,
            lock_code_hash: vec![0x22; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            lock_script_hash: vec![0x11; 32],
            type_code_hash: Some(type_id),
            type_hash_type: Some(1),
            type_args: Some(vec![0x33; 32]),
            type_script_hash: Some(registered.clone()),
            data_hash,
            data_size: data.len() as i32,
            data,
        };
        let tx = crate::sync::types::TxData {
            hash: [0x44; 32],
            block_number: 100,
            tx_index: 1,
            inputs_count: 0,
            outputs_count: 1,
            is_cellbase: false,
            inputs: vec![],
            cells: vec![cell],
            witnesses: vec![],
            total_input_capacity: 0,
            total_output_capacity: 10_000,
            fee: 0,
            tx_size: 0,
            cycles: None,
            timestamp: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            semantic_tags: 0,
        };
        ckbadger_store::commit_journaled(&store, |batch| {
            writer
                .materialize_script_versions_and_families_with_chain(
                    &[],
                    std::slice::from_ref(&tx),
                    &HashMap::new(),
                    &HashMap::new(),
                    &crate::sync::types::derive_input_script_hashes(
                        std::slice::from_ref(&tx),
                        &HashMap::new(),
                        &HashMap::new(),
                    ),
                    batch,
                )
                .unwrap();
        })
        .unwrap();

        assert_eq!(
            store
                .get_script_version(&binary)
                .unwrap()
                .unwrap()
                .family_id
                .as_deref(),
            Some("template-family")
        );
        store.rollback_to_block(99).unwrap();

        let restored = store.get_script_version(&binary).unwrap().unwrap();
        assert_eq!(
            restored.family_id.as_deref(),
            Some("metadata-family"),
            "version row must roll back to the pre-rebind family"
        );
        assert!(
            store
                .list_script_version_hashes_by_family("metadata-family")
                .unwrap()
                .contains(&binary),
            "old by-family index must be restored on reorg"
        );
        assert!(
            store
                .list_script_version_hashes_by_label("From Data Hash")
                .unwrap()
                .contains(&binary),
            "old by-label index must be restored on reorg"
        );
        assert!(
            !store
                .list_script_version_hashes_by_family("template-family")
                .unwrap()
                .contains(&binary),
            "new by-family index must be removed on reorg"
        );
    }

    /// The lead's ruling on the live path (lane rd/api-lock-names): the code
    /// cells a batch creates and consumes under a type script that is not
    /// Type ID move what that generic type reference runs, block by block, and
    /// its family count follows. Block 20 deploys two versions of one family:
    /// the reference is counted in it. Block 21 consumes one and stands a
    /// binary outside the registry beside the other: counted in none.
    #[test]
    fn live_code_cells_move_a_generic_type_references_family_block_by_block() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path().join("domain")).unwrap());
        let append = Arc::new(CkbadgerStore::open_append_only(dir.path().join("append")).unwrap());
        let writer = BatchWriter::new(store.clone(), append.clone());
        crate::db::writer::journal_test_support::journaled_headers(&store, 20..=23);
        let code = vec![0x13u8; 32];
        let args = vec![0x5eu8; 4];
        let reference = crate::parser::ScriptParser::compute_script_hash_raw(&code, 1, &args);
        let elf = |tag: u8| {
            let mut data = b"\x7fELF\x02\x01\x01".to_vec();
            data.push(tag);
            data
        };
        let (data_one, data_two, data_foreign) = (elf(1), elf(2), elf(9));
        let hash = |data: &[u8]| crate::parser::ScriptParser::compute_data_hash(data);
        store
            .put_script_family_direct(
                "pair",
                &ScriptFamilyInfo {
                    family_id: "pair".into(),
                    name: "Pair Family".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        for data in [&data_one, &data_two] {
            let version = hash(data).to_vec();
            store
                .put_script_version(
                    &version,
                    &ScriptVersionInfo {
                        version_hash: version.clone(),
                        name: Some("Pair Family".into()),
                        family_id: Some("pair".into()),
                        registered_references: vec![(version.clone(), 0)],
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let mut seed = StoreBatch::new(&store);
        seed.put_script_reference_info(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                lock_cells_count: 4,
                lock_live_cells_count: 3,
                ..Default::default()
            },
        );
        seed.commit().unwrap();
        let code_cell = |data: &[u8]| crate::parser::cell::ParsedCell {
            capacity: 10000,
            lock_code_hash: vec![0x11; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            lock_script_hash: vec![0x22; 32],
            type_code_hash: Some(code.clone()),
            type_hash_type: Some(1),
            type_args: Some(args.clone()),
            type_script_hash: Some(reference.clone()),
            data_hash: hash(data),
            data_size: data.len() as i32,
            data: data.to_vec(),
        };
        let tx = |hash_byte: u8,
                  block: i64,
                  inputs: Vec<crate::parser::transaction::ParsedInput>,
                  cells: Vec<crate::parser::cell::ParsedCell>| {
            crate::sync::types::TxData {
                hash: [hash_byte; 32],
                block_number: block,
                tx_index: 1,
                inputs_count: inputs.len() as i16,
                outputs_count: cells.len() as i16,
                is_cellbase: false,
                inputs,
                cells,
                witnesses: vec![],
                total_input_capacity: 0,
                total_output_capacity: 0,
                fee: 0,
                tx_size: 0,
                cycles: None,
                timestamp: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
                semantic_tags: 0,
            }
        };
        let run = |txs: &[crate::sync::types::TxData],
                   input_cells: &HashMap<(Vec<u8>, i16), ckbadger_store::PositionedCellInfo>| {
            ckbadger_store::commit_journaled(&store, |batch| {
                writer
                    .materialize_script_versions_and_families_with_chain(
                        &[],
                        txs,
                        input_cells,
                        &HashMap::new(),
                        &crate::sync::types::derive_input_script_hashes(
                            txs,
                            input_cells,
                            &HashMap::new(),
                        ),
                        batch,
                    )
                    .unwrap();
            })
            .unwrap();
            store
                .get_script_family("pair")
                .unwrap()
                .unwrap()
                .live_cells_count
        };

        let deploy = tx(
            0x44,
            20,
            vec![],
            vec![code_cell(&data_one), code_cell(&data_two)],
        );
        assert_eq!(
            run(std::slice::from_ref(&deploy), &HashMap::new()),
            3,
            "two versions of one family deployed: counted in it"
        );

        // The deployed cells as the batch writer leaves them indexed.
        let positioned = |data: &[u8]| {
            ckbadger_store::PositionedCellInfo::new(
                ckbadger_store::LiveCellInfo {
                    capacity: 10000,
                    lock_code_hash: [0x11; 32],
                    lock_hash_type: 1,
                    lock_args: vec![],
                    type_code_hash: Some(code.clone().try_into().unwrap()),
                    type_hash_type: Some(1),
                    type_args: Some(args.clone()),
                    data_size: data.len() as i32,
                    udt_amount: None,
                    data_hash: Some(hash(data)),
                },
                20,
            )
        };
        let mut cells = StoreBatch::new(&store);
        let mut payloads = StoreBatch::new(&append);
        for (index, data) in [&data_one, &data_two].into_iter().enumerate() {
            let outpoint = keys::encode_outpoint(&deploy.hash, index as i16);
            payloads
                .put_cell_payload(&outpoint, &positioned(data).cell)
                .unwrap();
            cells.put_live_cell_marker(&outpoint, 20);
            cells.put_cell_by_type(&reference, 20, &deploy.hash, index as i16);
            cells.put_cell_by_data_hash(
                &hash(data),
                20,
                &deploy.hash,
                index as i16,
                ckbadger_store::CodeCellPlace {
                    tx_index: 0,
                    timestamp_ms: 0,
                },
            );
        }
        payloads.commit().unwrap();
        cells.commit().unwrap();

        let replace = tx(
            0x45,
            21,
            vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash: deploy.hash,
                previous_output_index: 0,
                since: 0,
            }],
            vec![code_cell(&data_foreign)],
        );
        let consumed = HashMap::from([((deploy.hash.to_vec(), 0), positioned(&data_one))]);
        assert_eq!(
            run(std::slice::from_ref(&replace), &consumed),
            0,
            "one version left beside a binary outside the registry: counted in none"
        );
    }

    /// resync fix round S3 (the lead's option B): the live rollup settles a
    /// generic type reference from its live CODE cells only. The reference's
    /// type holds two live code cells (deployed through the step at block 20)
    /// and fifty live cells that are not code, each a trap: its append-only
    /// payload is withheld, so any read of it fails. A batch that moves
    /// nothing (block 21: a plain transfer) settles the reference without
    /// touching a trap, and changes no row the rollup owns.
    #[test]
    fn the_rollup_reads_a_generic_references_code_cells_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path().join("domain")).unwrap());
        let append = Arc::new(CkbadgerStore::open_append_only(dir.path().join("append")).unwrap());
        let writer = BatchWriter::new(store.clone(), append.clone());
        crate::db::writer::journal_test_support::journaled_headers(&store, 20..=23);
        let code = vec![0x13u8; 32];
        let args = vec![0x5eu8; 4];
        let reference = crate::parser::ScriptParser::compute_script_hash_raw(&code, 1, &args);
        let elf = |tag: u8| {
            let mut data = b"\x7fELF\x02\x01\x01".to_vec();
            data.push(tag);
            data
        };
        let (data_one, data_two) = (elf(1), elf(2));
        let hash = |data: &[u8]| crate::parser::ScriptParser::compute_data_hash(data);
        store
            .put_script_family_direct(
                "pair",
                &ScriptFamilyInfo {
                    family_id: "pair".into(),
                    name: "Pair Family".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        for data in [&data_one, &data_two] {
            let version = hash(data).to_vec();
            store
                .put_script_version(
                    &version,
                    &ScriptVersionInfo {
                        version_hash: version.clone(),
                        name: Some("Pair Family".into()),
                        family_id: Some("pair".into()),
                        registered_references: vec![(version.clone(), 0)],
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let mut seed = StoreBatch::new(&store);
        seed.put_script_reference_info(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                lock_cells_count: 4,
                lock_live_cells_count: 3,
                ..Default::default()
            },
        );
        seed.commit().unwrap();
        let code_cell = |data: &[u8]| crate::parser::cell::ParsedCell {
            capacity: 10000,
            lock_code_hash: vec![0x11; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            lock_script_hash: vec![0x22; 32],
            type_code_hash: Some(code.clone()),
            type_hash_type: Some(1),
            type_args: Some(args.clone()),
            type_script_hash: Some(reference.clone()),
            data_hash: hash(data),
            data_size: data.len() as i32,
            data: data.to_vec(),
        };
        let plain_cell = crate::parser::cell::ParsedCell {
            capacity: 10000,
            lock_code_hash: vec![0x11; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            lock_script_hash: vec![0x22; 32],
            type_code_hash: None,
            type_hash_type: None,
            type_args: None,
            type_script_hash: None,
            data_hash: hash(&[]),
            data_size: 0,
            data: vec![],
        };
        let tx = |hash_byte: u8, block: i64, cells: Vec<crate::parser::cell::ParsedCell>| {
            crate::sync::types::TxData {
                hash: [hash_byte; 32],
                block_number: block,
                tx_index: 1,
                inputs_count: 0,
                outputs_count: cells.len() as i16,
                is_cellbase: false,
                inputs: vec![],
                cells,
                witnesses: vec![],
                total_input_capacity: 0,
                total_output_capacity: 0,
                fee: 0,
                tx_size: 0,
                cycles: None,
                timestamp: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
                semantic_tags: 0,
            }
        };
        let run = |txs: &[crate::sync::types::TxData]| {
            ckbadger_store::commit_journaled(&store, |batch| {
                writer
                    .materialize_script_versions_and_families_with_chain(
                        &[],
                        txs,
                        &HashMap::new(),
                        &HashMap::new(),
                        &crate::sync::types::derive_input_script_hashes(
                            txs,
                            &HashMap::new(),
                            &HashMap::new(),
                        ),
                        batch,
                    )
                    .unwrap();
            })
        };

        let deploy = tx(0x44, 20, vec![code_cell(&data_one), code_cell(&data_two)]);
        run(std::slice::from_ref(&deploy)).unwrap();
        // The two code cells as the cell writer indexes them, and fifty live
        // cells of the same type that are not code, each a trap: its payload
        // is withheld from the append-only store, so a read of it fails.
        let positioned = |data: &[u8]| {
            ckbadger_store::PositionedCellInfo::new(
                ckbadger_store::LiveCellInfo {
                    capacity: 10000,
                    lock_code_hash: [0x11; 32],
                    lock_hash_type: 1,
                    lock_args: vec![],
                    type_code_hash: Some(code.clone().try_into().unwrap()),
                    type_hash_type: Some(1),
                    type_args: Some(args.clone()),
                    data_size: data.len() as i32,
                    udt_amount: None,
                    data_hash: Some(hash(data)),
                },
                20,
            )
        };
        let mut cells = StoreBatch::new(&store);
        let mut payloads = StoreBatch::new(&append);
        for (index, data) in [&data_one, &data_two].into_iter().enumerate() {
            let outpoint = keys::encode_outpoint(&deploy.hash, index as i16);
            payloads
                .put_cell_payload(&outpoint, &positioned(data).cell)
                .unwrap();
            cells.put_live_cell_marker(&outpoint, 20);
            cells.put_cell_by_type(&reference, 20, &deploy.hash, index as i16);
            cells.put_cell_by_data_hash(
                &hash(data),
                20,
                &deploy.hash,
                index as i16,
                ckbadger_store::CodeCellPlace {
                    tx_index: 0,
                    timestamp_ms: 0,
                },
            );
        }
        for trap in 0..50u8 {
            let tx_hash = [0xa0u8.wrapping_add(trap); 32];
            cells.put_live_cell_marker(&keys::encode_outpoint(&tx_hash, 0), 20);
            cells.put_cell_by_type(&reference, 20, &tx_hash, 0);
        }
        payloads.commit().unwrap();
        cells.commit().unwrap();
        let family_live_cells = || {
            store
                .get_script_family("pair")
                .unwrap()
                .unwrap()
                .live_cells_count
        };
        assert_eq!(family_live_cells(), 3, "fixture: counted in its family");
        // Tests report NOTE-4: the rows the rollup owns include
        // `live_code_cells_by_type`; the step wrote the two code cells' rows
        // at block 20 (deploy outputs 0 and 1, each by its binary).
        let code_cell_rows = || {
            store
                .list_live_code_cells_by_type(&reference)
                .unwrap()
                .into_iter()
                .map(|row| (row.tx_hash, row.output_index, row.value.binary))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            code_cell_rows(),
            vec![
                (deploy.hash.to_vec(), 0, hash(&data_one)),
                (deploy.hash.to_vec(), 1, hash(&data_two)),
            ],
            "the step's rows at block 20"
        );
        let rollup_rows = || {
            (
                crate::sync::bulk_build::collect_script_binding_rows_for_test(&store).unwrap(),
                code_cell_rows(),
            )
        };
        let before = rollup_rows();

        // Block 21 moves nothing the reference depends on: a plain output.
        let plain = tx(0x46, 21, vec![plain_cell]);
        let settled = run(std::slice::from_ref(&plain));
        assert!(
            settled.is_ok(),
            "the step settles the reference from its code cells, touching no other cell: {:?}",
            settled.err()
        );
        assert_eq!(
            rollup_rows(),
            before,
            "a batch that moves nothing changes no row"
        );
        assert_eq!(family_live_cells(), 3);
    }

    #[test]
    fn live_type_id_upgrade_adds_family_version_inline_and_undo_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path().join("domain")).unwrap());
        let append = Arc::new(CkbadgerStore::open_append_only(dir.path().join("append")).unwrap());
        let writer = BatchWriter::new(store.clone(), append.clone());
        crate::db::writer::journal_test_support::journaled_headers(&store, 20..=23);
        // The type-id reference is the derived hash of the cells' own type
        // script (TYPE_ID, `type`, these args), as the parser computes it.
        let reference = crate::parser::ScriptParser::compute_script_hash_raw(
            &ckbadger_store::keys::TYPE_ID_CODE_HASH,
            1,
            &[0x33; 32],
        );
        let old_hash = vec![0x81; 32];
        store
            .put_script_version(
                &old_hash,
                &ScriptVersionInfo {
                    version_hash: old_hash.clone(),
                    family_id: Some("cells-account".into()),
                    name: Some("Cells Account".into()),
                    canonical_reference_hash: Some(reference.clone()),
                    registered_references: vec![(reference.clone(), 1)],
                    canonical_hash_type: Some(1),
                    type_id_deployments: vec![(reference.clone(), 10)],
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_reference_to_version_direct(1, &reference, &old_hash)
            .unwrap();
        let mut seed = StoreBatch::new(&store);
        seed.put_script_reference_info(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                lock_live_cells_count: 7,
                lock_cells_count: 9,
                type_live_cells_count: 72,
                type_cells_count: 245,
                ..Default::default()
            },
        );
        seed.commit().unwrap();
        let data = b"\x7fELFupgrade".to_vec();
        let new_hash = crate::parser::ScriptParser::compute_data_hash(&data);
        let cell = crate::parser::cell::ParsedCell {
            capacity: 10000,
            lock_code_hash: vec![0x11; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            lock_script_hash: vec![0x22; 32],
            type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH.to_vec()),
            type_hash_type: Some(1),
            type_args: Some(vec![0x33; 32]),
            type_script_hash: Some(reference.clone()),
            data_hash: new_hash,
            data_size: data.len() as i32,
            data,
        };
        let tx = crate::sync::types::TxData {
            hash: [0x44; 32],
            block_number: 20,
            tx_index: 1,
            inputs_count: 0,
            outputs_count: 1,
            is_cellbase: false,
            inputs: vec![],
            cells: vec![cell],
            witnesses: vec![],
            total_input_capacity: 0,
            total_output_capacity: 10000,
            fee: 0,
            tx_size: 0,
            cycles: None,
            timestamp: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            semantic_tags: 0,
        };
        ckbadger_store::commit_journaled(&store, |batch| {
            writer
                .materialize_script_versions_and_families_with_chain(
                    &[],
                    std::slice::from_ref(&tx),
                    &HashMap::new(),
                    &HashMap::new(),
                    &crate::sync::types::derive_input_script_hashes(
                        std::slice::from_ref(&tx),
                        &HashMap::new(),
                        &HashMap::new(),
                    ),
                    batch,
                )
                .unwrap();
        })
        .unwrap();
        let version = store.get_script_version(&new_hash).unwrap().unwrap();
        assert_eq!(version.family_id.as_deref(), Some("cells-account"));
        assert_eq!(version.type_id_deployments, vec![(reference.clone(), 20)]);
        assert_eq!(version.type_live_cells_count, 72);
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .versions_count,
            2
        );
        assert!(store
            .list_script_version_hashes_by_family("cells-account")
            .unwrap()
            .contains(&new_hash.to_vec()));
        let input_cell = ckbadger_store::PositionedCellInfo::new(
            ckbadger_store::LiveCellInfo {
                capacity: 10000,
                lock_code_hash: [0x11; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: tx.cells[0]
                    .type_code_hash
                    .as_deref()
                    .map(|hash| hash.try_into().unwrap()),
                type_hash_type: Some(1),
                type_args: Some(vec![0x33; 32]),
                data_size: tx.cells[0].data_size,
                udt_amount: None,
                data_hash: Some(new_hash),
            },
            20,
        );
        let payload_key = keys::encode_outpoint(&tx.hash, 0);
        let payload_before = input_cell.cell.clone();
        let mut payload_batch = StoreBatch::new(&append);
        payload_batch
            .put_cell_payload(&payload_key, &payload_before)
            .unwrap();
        payload_batch.commit().unwrap();
        let mut input_cells = HashMap::from([((tx.hash.to_vec(), 0), input_cell.clone())]);
        let mut retired = tx;
        retired.inputs = vec![crate::parser::transaction::ParsedInput {
            previous_tx_hash: retired.hash,
            previous_output_index: 0,
            since: 0,
        }];
        retired.inputs_count = 1;
        retired.hash = [0x45; 32];
        retired.block_number = 21;
        retired.cells[0].data = vec![0; 31_560];
        retired.cells[0].data_hash =
            crate::parser::ScriptParser::compute_data_hash(&retired.cells[0].data);
        retired.cells[0].data_size = 31_560;
        // Consuming a different payload must never retire the active binding.
        let mut inactive = input_cells.clone();
        inactive
            .get_mut(&(vec![0x44; 32], 0))
            .unwrap()
            .cell
            .data_hash = Some([0xee; 32]);
        ckbadger_store::commit_journaled(&store, |inactive_batch| {
            writer
                .materialize_script_versions_and_families_with_chain(
                    &[],
                    std::slice::from_ref(&retired),
                    &inactive,
                    &HashMap::new(),
                    &crate::sync::types::derive_input_script_hashes(
                        std::slice::from_ref(&retired),
                        &inactive,
                        &HashMap::new(),
                    ),
                    inactive_batch,
                )
                .unwrap();
        })
        .unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            Some(new_hash.to_vec())
        );
        ckbadger_store::commit_journaled(&store, |batch| {
            writer
                .materialize_script_versions_and_families_with_chain(
                    &[],
                    std::slice::from_ref(&retired),
                    &input_cells,
                    &HashMap::new(),
                    &crate::sync::types::derive_input_script_hashes(
                        std::slice::from_ref(&retired),
                        &input_cells,
                        &HashMap::new(),
                    ),
                    batch,
                )
                .unwrap();
        })
        .unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            None
        );
        assert!(store.get_script_version(&new_hash).unwrap().is_some());
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            None
        );
        let retired_info = store.get_script_version(&new_hash).unwrap().unwrap();
        assert_eq!(retired_info.lock_live_cells_count, 0);
        assert_eq!(retired_info.type_live_cells_count, 0);
        assert_eq!(
            retired_info.type_id_deployments,
            vec![(reference.clone(), 20)]
        );
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .versions_count,
            2
        );
        let family = store.get_script_family("cells-account").unwrap().unwrap();
        assert_eq!(
            family.live_cells_count, 79,
            "retirement cannot erase still-live family users"
        );
        assert_eq!(
            family.cells_count, 254,
            "retirement cannot erase cumulative family users"
        );
        let non_elf_hash = retired.cells[0].data_hash;
        let mut non_elf_input = input_cell.clone();
        non_elf_input.cell.data_hash = Some(non_elf_hash);
        non_elf_input.cell.data_size = 31_560;
        input_cells.insert((retired.hash.to_vec(), 0), non_elf_input);
        let previous_hash = retired.hash;
        retired.hash = [0x46; 32];
        retired.block_number = 22;
        retired.inputs[0].previous_tx_hash = previous_hash;
        retired.cells[0].data = b"\x7fELFreactivated".to_vec();
        retired.cells[0].data_size = retired.cells[0].data.len() as i32;
        let reactivated_hash =
            crate::parser::ScriptParser::compute_data_hash(&retired.cells[0].data);
        retired.cells[0].data_hash = reactivated_hash;
        ckbadger_store::commit_journaled(&store, |batch| {
            writer
                .materialize_script_versions_and_families_with_chain(
                    &[],
                    std::slice::from_ref(&retired),
                    &input_cells,
                    &HashMap::new(),
                    &crate::sync::types::derive_input_script_hashes(
                        std::slice::from_ref(&retired),
                        &input_cells,
                        &HashMap::new(),
                    ),
                    batch,
                )
                .unwrap();
        })
        .unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            Some(reactivated_hash.to_vec())
        );
        let reactivated = store
            .get_script_version(&reactivated_hash)
            .unwrap()
            .unwrap();
        assert_eq!(reactivated.family_id.as_deref(), Some("cells-account"));
        assert_eq!(
            reactivated.type_id_deployments,
            vec![(reference.clone(), 22)]
        );
        assert_eq!(
            (
                reactivated.lock_live_cells_count,
                reactivated.type_live_cells_count
            ),
            (7, 72)
        );
        assert!(store.get_script_version(&non_elf_hash).unwrap().is_none());
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .versions_count,
            3
        );
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .live_cells_count,
            79
        );
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .cells_count,
            254
        );
        let mut active_input = input_cell;
        active_input.cell.data_hash = Some(reactivated_hash);
        // Exercise the same-batch prefetched input map too.
        let batch_cells = HashMap::from([((retired.hash.to_vec(), 0), active_input)]);
        let previous_hash = retired.hash;
        retired.hash = [0x47; 32];
        retired.block_number = 23;
        retired.inputs[0].previous_tx_hash = previous_hash;
        retired.cells.clear();
        retired.outputs_count = 0;
        ckbadger_store::commit_journaled(&store, |batch| {
            writer
                .materialize_script_versions_and_families_with_chain(
                    &[],
                    std::slice::from_ref(&retired),
                    &HashMap::new(),
                    &batch_cells,
                    &crate::sync::types::derive_input_script_hashes(
                        std::slice::from_ref(&retired),
                        &HashMap::new(),
                        &batch_cells,
                    ),
                    batch,
                )
                .unwrap();
        })
        .unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            None
        );
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .versions_count,
            3
        );
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .live_cells_count,
            79
        );
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .cells_count,
            254
        );
        store.rollback_to_block(22).unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            Some(reactivated_hash.to_vec())
        );
        assert_eq!(
            store
                .get_script_version(&reactivated_hash)
                .unwrap()
                .unwrap()
                .type_live_cells_count,
            72
        );
        store.rollback_to_block(21).unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            None
        );
        assert!(store
            .get_script_version(&reactivated_hash)
            .unwrap()
            .is_none());
        assert!(!store
            .list_script_version_hashes_by_family("cells-account")
            .unwrap()
            .contains(&reactivated_hash.to_vec()));
        assert_eq!(
            store
                .get_script_family("cells-account")
                .unwrap()
                .unwrap()
                .versions_count,
            2
        );
        store.rollback_to_block(20).unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            Some(new_hash.to_vec())
        );
        store.rollback_to_block(19).unwrap();
        assert!(store.get_script_version(&new_hash).unwrap().is_none());
        assert!(!store
            .list_script_version_hashes_by_family("cells-account")
            .unwrap()
            .contains(&new_hash.to_vec()));
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            Some(old_hash)
        );
        assert_eq!(
            append
                .iterator_cf(append.cf_cells(), rocksdb::IteratorMode::Start)
                .count(),
            1
        );
        assert_eq!(
            append.get_cell_by_outpoint_key(&payload_key).unwrap(),
            Some(payload_before)
        );
    }

    #[test]
    fn live_type_id_changes_in_one_batch_undo_each_canonical_binding() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path().join("domain")).unwrap());
        let append = Arc::new(CkbadgerStore::open_append_only(dir.path().join("append")).unwrap());
        let writer = BatchWriter::new(store.clone(), append.clone());
        crate::db::writer::journal_test_support::journaled_headers(&store, 21..=24);
        // The type-id reference is the derived hash of the cells' own type
        // script (TYPE_ID, `type`, these args), as the parser computes it.
        let reference = crate::parser::ScriptParser::compute_script_hash_raw(
            &ckbadger_store::keys::TYPE_ID_CODE_HASH,
            1,
            &[0x33; 32],
        );
        let old_hash = [0x81; 32];
        let new_data = b"\x7fELFnew".to_vec();
        let new_hash = crate::parser::ScriptParser::compute_data_hash(&new_data);
        let mut seed = StoreBatch::new(&store);
        seed.put_script_version(
            &old_hash,
            &ScriptVersionInfo {
                version_hash: old_hash.to_vec(),
                canonical_reference_hash: Some(reference.clone()),
                canonical_hash_type: Some(1),
                family_id: Some("family".into()),
                name: Some("Family".into()),
                registered_references: vec![(reference.clone(), 1)],
                type_id_deployments: vec![(reference.clone(), 10)],
                ..Default::default()
            },
        );
        seed.put_script_reference_to_version(1, &reference, &old_hash);
        seed.put_script_reference_info(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                lock_cells_count: 3,
                lock_live_cells_count: 2,
                type_cells_count: 5,
                type_live_cells_count: 4,
                ..Default::default()
            },
        );
        seed.commit().unwrap();
        // The seeded state's version / family rollups, as the store holds
        // them before the batch (the forward writer journals the batch's
        // changes on top of them).
        writer.commit_rollup_of_committed_state_for_test().unwrap();
        let mut previous = ckbadger_store::LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [0x12; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
            type_hash_type: Some(1),
            type_args: Some(vec![0x33; 32]),
            data_size: 10,
            udt_amount: None,
            data_hash: Some(old_hash),
        };
        let mut inputs = HashMap::new();
        let mut txs = Vec::new();
        for block in 21u8..=24 {
            inputs.insert(
                (vec![block - 1; 32], 0),
                ckbadger_store::PositionedCellInfo::new(previous.clone(), i64::from(block - 1)),
            );
            let data = if block % 2 == 0 {
                new_data.clone()
            } else {
                vec![0; 128]
            };
            let hash = crate::parser::ScriptParser::compute_data_hash(&data);
            let cell = crate::parser::cell::ParsedCell {
                capacity: 10000,
                lock_script_hash: previous.lock_script_hash().to_vec(),
                lock_code_hash: previous.lock_code_hash.to_vec(),
                lock_hash_type: 1,
                lock_args: vec![],
                type_script_hash: Some(reference.clone()),
                type_code_hash: previous.type_code_hash.map(|hash| hash.to_vec()),
                type_hash_type: Some(1),
                type_args: previous.type_args.clone(),
                data_hash: hash,
                data_size: data.len() as i32,
                data,
            };
            previous.data_hash = Some(hash);
            previous.data_size = cell.data_size;
            txs.push(crate::sync::types::TxData {
                hash: [block; 32],
                block_number: i64::from(block),
                tx_index: 1,
                inputs_count: 1,
                outputs_count: 1,
                is_cellbase: false,
                inputs: vec![crate::parser::transaction::ParsedInput {
                    previous_tx_hash: [block - 1; 32],
                    previous_output_index: 0,
                    since: 0,
                }],
                cells: vec![cell],
                witnesses: vec![],
                total_input_capacity: 10000,
                total_output_capacity: 10000,
                fee: 0,
                tx_size: 0,
                cycles: None,
                timestamp: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
                semantic_tags: 0,
            });
        }
        ckbadger_store::commit_journaled(&store, |batch| {
            writer
                .materialize_script_versions_and_families_with_chain(
                    &[],
                    &txs,
                    &HashMap::new(),
                    &inputs,
                    &crate::sync::types::derive_input_script_hashes(&txs, &HashMap::new(), &inputs),
                    batch,
                )
                .unwrap();
        })
        .unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            Some(new_hash.to_vec())
        );
        assert_eq!(
            store
                .get_script_version(&new_hash)
                .unwrap()
                .unwrap()
                .type_id_deployments,
            vec![(reference.clone(), 22), (reference.clone(), 24)]
        );
        for (fork, expected) in [
            (23, None),
            (22, Some(new_hash.to_vec())),
            (21, None),
            (20, Some(old_hash.to_vec())),
        ] {
            store.rollback_to_block(fork).unwrap();
            assert_eq!(
                store
                    .get_script_reference_version_hash(1, &reference)
                    .unwrap(),
                expected,
                "fork={fork}"
            );
            let family = store.get_script_family("family").unwrap().unwrap();
            assert_eq!(
                family.live_cells_count, 6,
                "retired/active family users at fork={fork}"
            );
            assert_eq!(
                family.cells_count, 8,
                "one reference form must count once at fork={fork}"
            );
            let new = store.get_script_version(&new_hash).unwrap();
            if fork >= 22 {
                let info = new.unwrap();
                assert_eq!(info.type_id_deployments, vec![(reference.clone(), 22)]);
                assert_eq!(info.family_id.as_deref(), Some("family"));
                assert_eq!(info.type_live_cells_count, if fork == 22 { 4 } else { 0 });
            } else {
                assert!(new.is_none());
                assert!(!store
                    .list_script_version_hashes_by_family("family")
                    .unwrap()
                    .contains(&new_hash.to_vec()));
            }
            assert_eq!(
                store
                    .get_script_version(&old_hash)
                    .unwrap()
                    .unwrap()
                    .type_id_deployments,
                vec![(reference.clone(), 10)]
            );
        }
        assert_eq!(
            append
                .iterator_cf(append.cf_cells(), rocksdb::IteratorMode::Start)
                .count(),
            0
        );
    }

    #[test]
    fn registered_type_reference_cannot_resolve_to_an_unbound_binary() {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        let reference = vec![0x71; 32];
        store
            .put_script_version(
                &[0x81; 32],
                &ScriptVersionInfo {
                    version_hash: vec![0x81; 32],
                    family_id: Some("cells-account".into()),
                    canonical_reference_hash: Some(reference.clone()),
                    registered_references: vec![(reference.clone(), 1)],
                    canonical_hash_type: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        let info = ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            type_live_cells_count: 72,
            type_cells_count: 245,
            ..Default::default()
        };
        let result = build_script_reference_rollup_state_with_lineage(
            &store,
            vec![((reference.clone(), 1), Some(vec![0x91; 32]))],
            &GenericTypeCodes::new(),
            HashMap::from([((reference, 1), info)]),
            &[],
            0,
        );
        assert!(
            result.is_err(),
            "a registered type-id must not lose its family when the code cell upgrades"
        );
    }

    #[test]
    fn test_materialize_script_versions_and_families_rolls_up_reference_records_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let family_id = "default-lock";
        let version_hash = vec![0x41; 32];
        let type_reference_hash = vec![0x51; 32];
        let data_reference_hash = version_hash.clone();

        store
            .put_script_family_direct(
                family_id,
                &ckbadger_store::ScriptFamilyInfo {
                    family_id: family_id.to_string(),
                    name: "Default Lock".to_string(),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version(
                &version_hash,
                &ckbadger_store::ScriptVersionInfo {
                    version_hash: version_hash.clone(),
                    family_id: Some(family_id.to_string()),
                    canonical_reference_hash: Some(type_reference_hash.clone()),
                    registered_references: vec![(type_reference_hash.clone(), 1)],
                    canonical_hash_type: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_reference_info_direct(
                1,
                &type_reference_hash,
                &ScriptReferenceInfo {
                    reference_hash: type_reference_hash.clone(),
                    hash_type: 1,
                    lock_cells_count: 1,
                    lock_live_cells_count: 1,
                    lock_capacity_sum: 100,
                    lock_owned_capacity_sum: 100,
                    lock_used_capacity_sum: 61,
                    lock_owned_knowledge_sum: 61,
                    type_cells_count: 2,
                    type_live_cells_count: 1,
                    type_capacity_sum: 200,
                    type_owned_capacity_sum: 90,
                    type_used_capacity_sum: 122,
                    type_owned_knowledge_sum: 55,
                },
            )
            .unwrap();
        store
            .put_script_reference_info_direct(
                0,
                &data_reference_hash,
                &ScriptReferenceInfo {
                    reference_hash: data_reference_hash.clone(),
                    hash_type: 0,
                    lock_cells_count: 3,
                    lock_live_cells_count: 2,
                    lock_capacity_sum: 300,
                    lock_owned_capacity_sum: 180,
                    lock_used_capacity_sum: 183,
                    lock_owned_knowledge_sum: 110,
                    type_cells_count: 4,
                    type_live_cells_count: 3,
                    type_capacity_sum: 400,
                    type_owned_capacity_sum: 270,
                    type_used_capacity_sum: 244,
                    type_owned_knowledge_sum: 166,
                },
            )
            .unwrap();
        store
            .put_script_reference_to_version_direct(1, &type_reference_hash, &version_hash)
            .unwrap();
        store
            .put_script_reference_to_version_direct(0, &data_reference_hash, &version_hash)
            .unwrap();

        let mut batch = StoreBatch::new(&store);
        writer
            .materialize_script_versions_and_families_with_chain(
                &[],
                &[],
                &HashMap::new(),
                &HashMap::new(),
                &crate::sync::types::InputScriptHashes::new(),
                &mut batch,
            )
            .unwrap();
        batch.commit().unwrap();

        let version = store.get_script_version(&version_hash).unwrap().unwrap();
        assert_eq!(version.lock_cells_count, 4);
        assert_eq!(version.lock_live_cells_count, 3);
        assert_eq!(version.lock_capacity_sum, 400);
        assert_eq!(version.lock_owned_capacity_sum, 280);
        assert_eq!(version.lock_used_capacity_sum, 244);
        assert_eq!(version.lock_owned_knowledge_sum, 171);
        assert_eq!(version.type_cells_count, 6);
        assert_eq!(version.type_live_cells_count, 4);
        assert_eq!(version.type_capacity_sum, 600);
        assert_eq!(version.type_owned_capacity_sum, 360);
        assert_eq!(version.type_used_capacity_sum, 366);
        assert_eq!(version.type_owned_knowledge_sum, 221);

        let family = store.get_script_family(family_id).unwrap().unwrap();
        assert_eq!(family.versions_count, 1);
        assert_eq!(family.cells_count, 10);
        assert_eq!(family.live_cells_count, 7);
        assert_eq!(family.owned_capacity_sum, 640);
        assert_eq!(family.owned_knowledge_sum, 392);
    }

    #[test]
    fn family_deprecation_follows_labeled_versions_not_unregistered_observations() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let family_id = "pw-lock";
        let labeled = vec![0xa1; 32];
        let unlabeled = vec![0xa2; 32];
        let labeled_ref = vec![0xb1; 32];
        let unlabeled_ref = vec![0xb2; 32];

        store
            .put_script_family_direct(
                family_id,
                &ckbadger_store::ScriptFamilyInfo {
                    family_id: family_id.to_string(),
                    name: "PW Lock".to_string(),
                    deprecated: true,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version(
                &labeled,
                &ckbadger_store::ScriptVersionInfo {
                    version_hash: labeled.clone(),
                    family_id: Some(family_id.to_string()),
                    name: Some("PW Lock".to_string()),
                    deprecated: true,
                    registered_references: vec![(labeled_ref.clone(), 1)],
                    canonical_reference_hash: Some(labeled_ref.clone()),
                    canonical_hash_type: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_reference_to_version_direct(1, &labeled_ref, &labeled)
            .unwrap();
        store
            .put_script_reference_to_version_direct(1, &unlabeled_ref, &unlabeled)
            .unwrap();

        // Discover `unlabeled` via Type ID lineage from `labeled_ref`, which
        // copies `name: Some("PW Lock")` and `family_id: Some("pw-lock")` while
        // leaving `registered_references` empty and `deprecated: false`.
        let observed = [TypeIdCodeChange {
            reference_hash: labeled_ref.clone(),
            version_hash: Some(unlabeled.clone()),
            block_number: 10,
        }];
        let mut ref_info_map = HashMap::new();
        ref_info_map.insert(
            (labeled_ref.clone(), 1),
            ScriptReferenceInfo {
                reference_hash: labeled_ref.clone(),
                hash_type: 1,
                lock_cells_count: 1,
                lock_live_cells_count: 1,
                lock_capacity_sum: 100,
                lock_owned_capacity_sum: 100,
                ..Default::default()
            },
        );
        let rollup = build_script_reference_rollup_state_with_lineage(
            &store,
            vec![((labeled_ref.clone(), 1), Some(labeled.clone()))],
            &GenericTypeCodes::new(),
            ref_info_map,
            &observed,
            0,
        )
        .unwrap();
        let unlabeled_info = rollup.versions.get(&unlabeled).unwrap();
        assert_eq!(unlabeled_info.name.as_deref(), Some("PW Lock"));
        assert!(unlabeled_info.registered_references.is_empty());
        assert!(!unlabeled_info.deprecated);

        // Persist the lineage-discovered version and run the full materializer.
        store
            .put_script_version(&unlabeled, unlabeled_info)
            .unwrap();
        let mut batch = StoreBatch::new(&store);
        writer
            .materialize_script_versions_and_families_with_chain(
                &[],
                &[],
                &HashMap::new(),
                &HashMap::new(),
                &crate::sync::types::InputScriptHashes::new(),
                &mut batch,
            )
            .unwrap();
        batch.commit().unwrap();

        let family = store.get_script_family(family_id).unwrap().unwrap();
        assert!(
            family.deprecated,
            "unregistered observations must not clear a labeled-deprecated family"
        );
        assert_eq!(family.versions_count, 2);
    }

    /// P3.4: the rollup is recomputed every batch, but only rows whose bytes
    /// changed may be written.
    ///
    /// Before this, every live block rewrote the whole rollup: 1,903 reference
    /// mappings + 1,556 versions + 56 families (~700 KB) on testnet, which by
    /// itself filled the `script_versions` write buffer every ~5.6 blocks and
    /// drove the atomic-flush storm.
    #[test]
    fn materialize_writes_only_changed_rollup_rows() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());

        let family_id = "default-lock";
        let version_hash = vec![0x41; 32];
        let type_reference_hash = vec![0x51; 32];
        let data_reference_hash = version_hash.clone();

        store
            .put_script_family_direct(
                family_id,
                &ckbadger_store::ScriptFamilyInfo {
                    family_id: family_id.to_string(),
                    name: "Default Lock".to_string(),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version(
                &version_hash,
                &ckbadger_store::ScriptVersionInfo {
                    version_hash: version_hash.clone(),
                    family_id: Some(family_id.to_string()),
                    canonical_reference_hash: Some(type_reference_hash.clone()),
                    registered_references: vec![(type_reference_hash.clone(), 1)],
                    canonical_hash_type: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_reference_info_direct(
                1,
                &type_reference_hash,
                &ScriptReferenceInfo {
                    reference_hash: type_reference_hash.clone(),
                    hash_type: 1,
                    type_cells_count: 2,
                    type_live_cells_count: 1,
                    type_capacity_sum: 200,
                    type_owned_capacity_sum: 90,
                    type_used_capacity_sum: 122,
                    type_owned_knowledge_sum: 55,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_reference_info_direct(
                0,
                &data_reference_hash,
                &ScriptReferenceInfo {
                    reference_hash: data_reference_hash.clone(),
                    hash_type: 0,
                    lock_cells_count: 3,
                    lock_live_cells_count: 2,
                    lock_capacity_sum: 300,
                    lock_owned_capacity_sum: 180,
                    lock_used_capacity_sum: 183,
                    lock_owned_knowledge_sum: 110,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_reference_to_version_direct(1, &type_reference_hash, &version_hash)
            .unwrap();
        store
            .put_script_reference_to_version_direct(0, &data_reference_hash, &version_hash)
            .unwrap();

        // Baseline: the committed rollup now matches the reference info.
        writer.commit_rollup_of_committed_state_for_test().unwrap();

        // Nothing changed -> nothing staged. No early return on empty input:
        // the rollup is still recomputed, it just finds no differences.
        store.reset_read_call_counters();
        let mut unchanged_batch = StoreBatch::new(&store);
        writer
            .materialize_script_versions_and_families_with_chain(
                &[],
                &[],
                &HashMap::new(),
                &HashMap::new(),
                &crate::sync::types::InputScriptHashes::new(),
                &mut unchanged_batch,
            )
            .unwrap();
        assert_eq!(
            unchanged_batch.len(),
            0,
            "an unchanged rollup must stage zero writes"
        );
        // Read budget: exactly ONE `script_reference_to_version` point read per
        // type-hash reference, to resolve the Type ID binding the rollup is
        // computed from; a data-hash reference is its own binary and costs no
        // read (`reference_binary`). The fixture has one reference of each
        // form, so one point read and nothing else — reading each mapping a
        // second time to "diff" it against the value it was just read from is
        // ~1,903 extra reads per block on testnet, inside the commit window.
        // The CF listings (`list_script_reference_infos`,
        // `list_script_versions`, `list_script_families`) are iterator scans and
        // do not count here.
        let (get_cf_calls, multi_get_cf_calls) = store.read_call_counts();
        assert_eq!(
            (get_cf_calls, multi_get_cf_calls),
            (1, 0),
            "the rollup must resolve each type-hash reference's binding exactly once"
        );

        let baseline_version = store.get_script_version(&version_hash).unwrap().unwrap();
        assert_eq!(baseline_version.type_capacity_sum, 200);
        let baseline_family = store.get_script_family(family_id).unwrap().unwrap();
        // A known data-hash reference retains family provenance even when no
        // executable cell currently resolves its version mapping.
        assert_eq!(baseline_family.owned_capacity_sum, 270);

        // One reference changes -> only the version and family rows it feeds.
        // The reference->version mappings are unchanged and must not be
        // rewritten.
        let mut changed = store
            .get_script_reference_info(1, &type_reference_hash)
            .unwrap()
            .unwrap();
        changed.type_capacity_sum += 100;
        changed.type_owned_capacity_sum += 100;
        changed.type_owned_knowledge_sum += 40;
        let mut updated_references = HashMap::new();
        updated_references.insert((type_reference_hash.clone(), 1u8), changed);

        let mut changed_batch = StoreBatch::new(&store);
        writer
            .materialize_script_versions_and_families_with_chain(
                &[(1, updated_references)],
                &[],
                &HashMap::new(),
                &HashMap::new(),
                &crate::sync::types::InputScriptHashes::new(),
                &mut changed_batch,
            )
            .unwrap();
        assert_eq!(
            changed_batch.len(),
            2,
            "only the affected version and family rows may be staged"
        );
        changed_batch.commit().unwrap();

        let version = store.get_script_version(&version_hash).unwrap().unwrap();
        assert_eq!(version.type_capacity_sum, 300);
        assert_eq!(version.type_owned_capacity_sum, 190);
        assert_eq!(version.type_owned_knowledge_sum, 95);
        let family = store.get_script_family(family_id).unwrap().unwrap();
        assert_eq!(family.owned_capacity_sum, 370);
        assert_eq!(family.owned_knowledge_sum, 205);
    }

    /// The lead's ruling (lane rd/api-lock-names): the indexer counts a
    /// generic (non Type ID) type reference in a family by the binaries its
    /// live code cells hold, by the one rule the API names it by
    /// (`ScriptFamilyMembershipIndex::family_of_form`): one binary or several
    /// versions of one family, counted in that family; a binary outside the
    /// registry beside a registered one, or no live code cell, in none. It
    /// counted a generic type reference in no family at all (it binds type
    /// references only through Type ID lineage), while the API counted one
    /// with a single live binary.
    #[test]
    fn rollup_counts_a_generic_type_reference_by_the_binaries_its_live_code_cells_hold() {
        let family_live_cells = |binaries: &[[u8; 32]]| -> i64 {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
            let writer = BatchWriter::new(store.clone(), store.clone());
            let code = [0x13u8; 32];
            let args = vec![0x5eu8; 4];
            let reference = crate::parser::ScriptParser::compute_script_hash_raw(&code, 1, &args);
            let mut batch = StoreBatch::new(&store);
            batch.put_script_family(
                "pair",
                &ScriptFamilyInfo {
                    family_id: "pair".into(),
                    name: "Pair Family".into(),
                    ..Default::default()
                },
            );
            for version in [[0x61u8; 32], [0x62; 32]] {
                batch.put_script_version(
                    &version,
                    &ScriptVersionInfo {
                        version_hash: version.to_vec(),
                        name: Some("Pair Family".into()),
                        family_id: Some("pair".into()),
                        registered_references: vec![(version.to_vec(), 0)],
                        ..Default::default()
                    },
                );
                batch.put_script_version_by_family("pair", &version);
            }
            for (index, binary) in binaries.iter().enumerate() {
                let tx = [0xd0 + index as u8; 32];
                batch.put_cell(
                    &tx,
                    0,
                    &ckbadger_store::LiveCellInfo {
                        capacity: 100,
                        lock_code_hash: [0x12; 32],
                        lock_hash_type: 1,
                        lock_args: vec![],
                        type_code_hash: Some(code),
                        type_hash_type: Some(1),
                        type_args: Some(args.clone()),
                        data_size: 64,
                        udt_amount: None,
                        data_hash: Some(*binary),
                    },
                    11,
                );
                batch.put_cell_by_type(&reference, 11, &tx, 0);
                // the code-cell index files code only
                batch.put_cell_by_data_hash(
                    binary,
                    11,
                    &tx,
                    0,
                    ckbadger_store::CodeCellPlace {
                        tx_index: 0,
                        timestamp_ms: 0,
                    },
                );
                // and the live code cell by its type script, which the rollup
                // reads (resync fix round S3)
                batch.put_live_code_cell(
                    &reference,
                    &tx,
                    0,
                    &ckbadger_store::LiveCodeCellValue {
                        binary: *binary,
                        native_type_id: false,
                        lock: ckbadger_store::CodeCellLock {
                            code_hash: [0x12; 32],
                            hash_type: 1,
                            args: vec![],
                        },
                    },
                );
            }
            batch.put_script_reference_info(
                1,
                &reference,
                &ScriptReferenceInfo {
                    reference_hash: reference.clone(),
                    hash_type: 1,
                    lock_cells_count: 4,
                    lock_live_cells_count: 3,
                    ..Default::default()
                },
            );
            batch.commit().unwrap();
            writer.commit_rollup_of_committed_state_for_test().unwrap();
            store
                .get_script_family("pair")
                .unwrap()
                .unwrap()
                .live_cells_count
        };
        assert_eq!(
            family_live_cells(&[[0x61; 32], [0x62; 32]]),
            3,
            "two versions of one family: counted in it"
        );
        assert_eq!(
            family_live_cells(&[[0x61; 32]]),
            3,
            "one binary: its family"
        );
        assert_eq!(
            family_live_cells(&[[0x61; 32], [0x6f; 32]]),
            0,
            "a binary outside the registry beside a registered one: no family"
        );
        assert_eq!(family_live_cells(&[]), 0, "no live code cell: no family");
    }

    #[test]
    fn rollup_uses_canonical_mapping_without_scanning_typed_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_test_unified(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        // The type-id reference is the derived hash of the code cell's own
        // type script (TYPE_ID, `type`, empty args).
        let reference = crate::parser::ScriptParser::compute_script_hash_raw(
            &ckbadger_store::keys::TYPE_ID_CODE_HASH,
            1,
            &[],
        );
        let version = vec![0x81; 32];
        let non_elf = [0x91; 32];
        let mut batch = StoreBatch::new(&store);
        batch.put_script_reference_info(
            1,
            &reference,
            &ScriptReferenceInfo {
                reference_hash: reference.clone(),
                hash_type: 1,
                lock_cells_count: 2,
                lock_live_cells_count: 1,
                type_cells_count: 3,
                type_live_cells_count: 2,
                ..Default::default()
            },
        );
        batch.put_script_version(
            &version,
            &ScriptVersionInfo {
                version_hash: version.clone(),
                canonical_reference_hash: Some(reference.clone()),
                canonical_hash_type: Some(1),
                type_id_deployments: vec![(reference.clone(), 10)],
                ..Default::default()
            },
        );
        batch.put_cell(
            &[0x45; 32],
            0,
            &ckbadger_store::LiveCellInfo {
                capacity: 100,
                lock_code_hash: [0x12; 32],
                lock_hash_type: 1,
                lock_args: vec![],
                type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
                type_hash_type: Some(1),
                type_args: Some(vec![]),
                data_size: 31_560,
                udt_amount: None,
                data_hash: Some(non_elf),
            },
            11,
        );
        batch.put_cell_by_type(&reference, 11, &[0x45; 32], 0);
        batch.commit().unwrap();
        let payload_before = store
            .get_cell_by_outpoint_key(&keys::encode_outpoint(&[0x45; 32], 0))
            .unwrap();
        writer.commit_rollup_of_committed_state_for_test().unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            None
        );
        assert!(store.get_script_version(&non_elf).unwrap().is_none());
        let history = store.get_script_version(&version).unwrap().unwrap();
        assert_eq!(history.type_id_deployments, vec![(reference.clone(), 10)]);
        assert_eq!(history.lock_live_cells_count, 0);
        assert_eq!(history.type_live_cells_count, 0);
        assert_eq!(
            store
                .get_cell_by_outpoint_key(&keys::encode_outpoint(&[0x45; 32], 0))
                .unwrap(),
            payload_before
        );

        // An undo-restored canonical binding remains authoritative even when
        // there is no matching current payload in this isolated rollup fixture.
        store
            .put_script_reference_to_version_direct(1, &reference, &version)
            .unwrap();
        writer.commit_rollup_of_committed_state_for_test().unwrap();
        assert_eq!(
            store
                .get_script_reference_version_hash(1, &reference)
                .unwrap(),
            Some(version.clone())
        );
        let restored = store.get_script_version(&version).unwrap().unwrap();
        assert_eq!(restored.lock_live_cells_count, 1);
        assert_eq!(restored.type_live_cells_count, 2);
    }

    #[test]
    fn test_read_address_balances_errors_on_deserialize_failure() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let lock_hash = vec![0xEF; 32];

        store
            .put_cf(store.cf_addr_balance(), &lock_hash, &[0xFF, 0x00])
            .unwrap();

        let refs = vec![&lock_hash];
        let err = writer.read_address_balances(&refs).unwrap_err();
        assert!(err
            .to_string()
            .contains("failed to deserialize address balance"));
        // D-4c: the batch prefetch types an undecodable row as
        // rebuild-required, naming the lock.
        assert!(crate::lifecycle::is_rebuild_required(&err), "{err:#}");
        assert!(
            err.to_string().contains(&hex::encode(&lock_hash)),
            "{err:#}"
        );
    }

    fn assert_rebuild_required(err: &anyhow::Error, what: &str) {
        assert!(
            crate::lifecycle::is_rebuild_required(err),
            "{what}: {err:#}"
        );
        assert!(err.to_string().contains(what), "{what}: {err:#}");
    }

    fn assert_plain(err: &anyhow::Error, what: &str) {
        assert!(
            !crate::lifecycle::is_rebuild_required(err),
            "{what}: {err:#}"
        );
        assert!(err.to_string().contains(what), "{what}: {err:#}");
    }

    /// D-4c: a script / script reference metric going below zero is
    /// rebuild-required; an overflow stays a plain error (as in finding 13).
    #[test]
    fn script_metric_underflows_are_rebuild_required() {
        let hash = [0x5c; 32];
        assert_rebuild_required(
            &checked_next_script_reference_metric_i64(&hash, 1, "lock cells_count", 0, -1)
                .unwrap_err(),
            "script reference lock cells_count underflow",
        );
        assert_rebuild_required(
            &checked_next_script_reference_metric_i128(&hash, 0, "type capacity_sum", 0, -1)
                .unwrap_err(),
            "script reference type capacity_sum underflow",
        );
        assert_plain(
            &checked_next_script_reference_metric_i64(&hash, 1, "lock cells_count", i64::MAX, 1)
                .unwrap_err(),
            "overflow",
        );
        assert_plain(
            &checked_next_script_reference_metric_i128(&hash, 0, "lock capacity_sum", i128::MAX, 1)
                .unwrap_err(),
            "overflow",
        );
    }

    fn address_delta(
        balance: i128,
        used: i128,
        live: i32,
        total: i32,
        txs: i64,
        cellbase: i64,
    ) -> crate::sync::types::AddressBalanceDelta {
        crate::sync::types::AddressBalanceDelta {
            balance_delta: balance,
            live_delta: live,
            total_delta: total,
            tx_delta: txs,
            cellbase_tx_delta: cellbase,
            used_delta: used,
            first_seen_block: 9,
            first_seen_tx_idx: 1,
            last_activity_block: 9,
            last_activity_tx_idx: 1,
        }
    }

    /// D-4c: an address delta the stored balance row cannot explain (any
    /// field going below zero, cellbase transactions outside 0..=txs, a
    /// negative delta for an address without a row) is rebuild-required; an
    /// overflow stays a plain error.
    #[test]
    fn address_balance_underflows_are_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let lock = vec![0x4a; 32];
        let row = AddressBalance {
            balance: 100,
            used_capacity: 61,
            live_cells_count: 1,
            total_cells_count: 1,
            txs_count: 1,
            cellbase_txs_count: 0,
            ..Default::default()
        };
        let apply = |existing: Option<AddressBalance>,
                     delta: crate::sync::types::AddressBalanceDelta| {
            let existing = HashMap::from([(lock.clone(), existing)]);
            let changes = HashMap::from([(lock.clone(), delta)]);
            let mut batch = StoreBatch::new(&store);
            writer
                .apply_address_balance_deltas(&existing, &changes, &mut batch)
                .unwrap_err()
        };
        for (delta, what) in [
            (
                address_delta(-101, 0, 0, 0, 0, 0),
                "address balance underflow",
            ),
            (
                address_delta(0, -62, 0, 0, 0, 0),
                "address used capacity underflow",
            ),
            (
                address_delta(0, 0, -2, 0, 0, 0),
                "address live_cells_count underflow",
            ),
            (
                address_delta(0, 0, 0, -2, 0, 0),
                "address total_cells_count underflow",
            ),
            (
                address_delta(0, 0, 0, 0, -2, 0),
                "address txs_count underflow",
            ),
            (
                address_delta(0, 0, 0, 0, 0, -1),
                "address cellbase_txs_count outside 0..=txs_count",
            ),
            (
                address_delta(0, 0, 0, 0, 0, 2),
                "address cellbase_txs_count outside 0..=txs_count",
            ),
        ] {
            assert_rebuild_required(&apply(Some(row.clone()), delta), what);
        }
        assert_rebuild_required(
            &apply(None, address_delta(-1, 0, 0, 0, 0, 0)),
            "address delta underflow for unseen address",
        );
        let full = AddressBalance {
            balance: i128::MAX,
            ..row.clone()
        };
        assert_plain(
            &apply(Some(full), address_delta(1, 0, 0, 0, 0, 0)),
            "address balance overflow",
        );
    }

    /// D-4c: a script reference usage delta its stored row cannot explain (a
    /// negative delta for an unseen reference, an aggregate outside its
    /// range) is rebuild-required.
    #[test]
    fn script_reference_usage_underflows_are_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let reference = vec![0x5e; 32];
        let row = ScriptReferenceInfo {
            reference_hash: reference.clone(),
            hash_type: 1,
            lock_capacity_sum: 100,
            lock_owned_capacity_sum: 100,
            type_capacity_sum: 100,
            type_owned_capacity_sum: 100,
            ..Default::default()
        };
        let apply = |existing: Option<ScriptReferenceInfo>,
                     is_type: bool,
                     delta: (i64, i64, i128, i128, i128, i128)| {
            let existing = HashMap::from([((reference.clone(), 1u8), existing)]);
            let changes = HashMap::from([((reference.clone(), 1u8, is_type), delta)]);
            let mut batch = StoreBatch::new(&store);
            writer
                .apply_script_reference_usage_deltas(&existing, &changes, &mut batch)
                .unwrap_err()
        };
        assert_rebuild_required(
            &apply(None, false, (0, -1, 0, 0, 0, 0)),
            "script reference delta underflow for unseen reference",
        );
        for (is_type, delta, what) in [
            (
                false,
                (0, 0, 0, 0, 101, 0),
                "script reference lock used capacity exceeds total",
            ),
            (
                false,
                (0, 0, 0, 0, 0, 101),
                "script reference lock owned knowledge exceeds owned capacity",
            ),
            (
                true,
                (0, 0, 0, 0, 101, 0),
                "script reference type used capacity exceeds total",
            ),
            (
                true,
                (0, 0, 0, 0, 0, 101),
                "script reference type owned knowledge exceeds owned capacity",
            ),
        ] {
            assert_rebuild_required(&apply(Some(row.clone()), is_type, delta), what);
        }
    }

    /// D-4c: the batch prefetch types an undecodable `script_reference_info`
    /// row as rebuild-required, naming the reference.
    #[test]
    fn a_corrupt_script_reference_info_row_is_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let reference = vec![0x5f; 32];
        store
            .put_cf(
                store.cf_script_reference_info(),
                &keys::encode_script_reference_key(1, &reference),
                &[0xFF, 0x00],
            )
            .unwrap();
        let err = writer
            .read_script_reference_info(&[(reference.clone(), 1)])
            .unwrap_err();
        assert_rebuild_required(&err, "failed to deserialize script reference info");
        assert!(
            err.to_string().contains(&hex::encode(&reference)),
            "{err:#}"
        );
    }

    /// Coordinator ruling on D-4c (`addresses.rs:1625` at fd9a5e09): a stored
    /// Type ID binding and a stored Type ID input cell without a data hash
    /// contradict each other, a row set no sync leaves: rebuild-required (a
    /// retry cannot repair stored state).
    #[test]
    fn an_active_type_id_input_without_data_hash_is_rebuild_required() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(CkbadgerStore::open_domain(dir.path()).unwrap());
        let writer = BatchWriter::new(store.clone(), store.clone());
        let args = [0x61; 32];
        let reference = crate::parser::ScriptParser::compute_script_hash_raw(
            &keys::TYPE_ID_CODE_HASH,
            1,
            &args,
        );
        let mut seed = StoreBatch::new(&store);
        seed.put_script_reference_to_version(1, &reference, &[0x62; 32]);
        seed.commit().unwrap();
        let input = ckbadger_store::LiveCellInfo {
            capacity: 10000,
            lock_code_hash: [0x12; 32],
            lock_hash_type: 1,
            lock_args: vec![],
            type_code_hash: Some(keys::TYPE_ID_CODE_HASH),
            type_hash_type: Some(1),
            type_args: Some(args.to_vec()),
            data_size: 0,
            udt_amount: None,
            data_hash: None,
        };
        let inputs = HashMap::from([(
            (vec![0x63; 32], 0i16),
            ckbadger_store::PositionedCellInfo::new(input, 30),
        )]);
        let txs = vec![crate::sync::types::TxData {
            hash: [0x64; 32],
            block_number: 31,
            tx_index: 1,
            inputs_count: 1,
            outputs_count: 0,
            is_cellbase: false,
            inputs: vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash: [0x63; 32],
                previous_output_index: 0,
                since: 0,
            }],
            cells: vec![],
            witnesses: vec![],
            total_input_capacity: 10000,
            total_output_capacity: 0,
            fee: 0,
            tx_size: 0,
            cycles: None,
            timestamp: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            semantic_tags: 0,
        }];
        let mut batch = StoreBatch::new(&store);
        let err = writer
            .materialize_script_versions_and_families_with_chain(
                &[],
                &txs,
                &HashMap::new(),
                &inputs,
                &crate::sync::types::derive_input_script_hashes(&txs, &HashMap::new(), &inputs),
                &mut batch,
            )
            .unwrap_err();
        assert_rebuild_required(&err, "active type-id input lacks data hash");
        assert!(
            err.to_string().contains(&hex::encode(&reference)),
            "{err:#}"
        );
    }

    /// Registry 14: a store whose unregistered Type ID copy (args 0x34…) runs family a's binary
    /// (0x81…, registered by a's own Type ID 0x51…) and holds 4 type cells (2 live), and whose
    /// family "first" declares the copy retired at `retired_at`; the committed rollup seeded.
    /// Headers for blocks 20 to 23, journaled.
    struct DeclaredCopy {
        _dir: tempfile::TempDir,
        store: Arc<CkbadgerStore>,
        writer: BatchWriter,
        copy: Vec<u8>,
        binary: Vec<u8>,
        usage: ScriptReferenceInfo,
    }

    impl DeclaredCopy {
        fn new(retired_at: i64) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(CkbadgerStore::open_domain(dir.path().join("domain")).unwrap());
            let append =
                Arc::new(CkbadgerStore::open_append_only(dir.path().join("append")).unwrap());
            let writer = BatchWriter::new(store.clone(), append);
            crate::db::writer::journal_test_support::journaled_headers(&store, 20..=23);
            let copy = crate::parser::ScriptParser::compute_script_hash_raw(
                &ckbadger_store::keys::TYPE_ID_CODE_HASH,
                1,
                &[0x34; 32],
            );
            let anchor = vec![0x51; 32];
            let binary = vec![0x81; 32];
            store
                .put_script_version(
                    &binary,
                    &ScriptVersionInfo {
                        version_hash: binary.clone(),
                        family_id: Some("a".into()),
                        name: Some("A".into()),
                        registered_references: vec![(anchor.clone(), 1)],
                        canonical_reference_hash: Some(anchor.clone()),
                        canonical_hash_type: Some(1),
                        type_id_deployments: vec![(anchor, 5), (copy.clone(), 10)],
                        ..Default::default()
                    },
                )
                .unwrap();
            store
                .put_script_version_by_family_direct("a", &binary)
                .unwrap();
            for (family, declared) in [
                ("a", None),
                (
                    "first",
                    Some(ckbadger_store::types::RetiredTypeId {
                        reference_hash: copy.clone(),
                        retired_at_block: retired_at,
                    }),
                ),
            ] {
                store
                    .put_script_family_direct(
                        family,
                        &ScriptFamilyInfo {
                            family_id: family.into(),
                            name: family.to_uppercase(),
                            retired_type_id: declared,
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            store
                .put_script_reference_to_version_direct(1, &copy, &binary)
                .unwrap();
            let usage = ScriptReferenceInfo {
                reference_hash: copy.clone(),
                hash_type: 1,
                type_cells_count: 4,
                type_live_cells_count: 2,
                type_capacity_sum: 400,
                type_owned_capacity_sum: 200,
                type_used_capacity_sum: 160,
                type_owned_knowledge_sum: 80,
                ..Default::default()
            };
            store
                .put_script_reference_info_direct(1, &copy, &usage)
                .unwrap();
            writer.commit_rollup_of_committed_state_for_test().unwrap();
            Self {
                _dir: dir,
                store,
                writer,
                copy,
                binary,
                usage,
            }
        }

        /// A family's (cells, live cells, owned capacity).
        fn counts(&self, family: &str) -> (i64, i64, i128) {
            let row = self.store.get_script_family(family).unwrap().unwrap();
            (
                row.cells_count,
                row.live_cells_count,
                row.owned_capacity_sum,
            )
        }

        /// One journaled batch of the live rollup over `txs`, the copy's reference rows written
        /// at `updated` blocks; the rollup's result and the commit's.
        fn batch(
            &self,
            updated: &[i64],
            txs: &[crate::sync::types::TxData],
            input_cells: &HashMap<(Vec<u8>, i16), ckbadger_store::PositionedCellInfo>,
        ) -> Result<()> {
            let updated: Vec<_> = updated
                .iter()
                .map(|block| {
                    (
                        *block,
                        HashMap::from([((self.copy.clone(), 1), self.usage.clone())]),
                    )
                })
                .collect();
            let mut rollup = None;
            ckbadger_store::commit_journaled(&self.store, |batch| {
                rollup = Some(
                    self.writer
                        .materialize_script_versions_and_families_with_chain(
                            &updated,
                            txs,
                            input_cells,
                            &HashMap::new(),
                            &crate::sync::types::derive_input_script_hashes(
                                txs,
                                input_cells,
                                &HashMap::new(),
                            ),
                            batch,
                        ),
                );
            })?;
            rollup.expect("the rollup ran")
        }

        /// A transaction at `block` that consumes the copy's code cell (0x44…:0, a's binary) and
        /// creates no cell, with its input cell.
        fn retiring(
            &self,
            block: i64,
        ) -> (
            crate::sync::types::TxData,
            HashMap<(Vec<u8>, i16), ckbadger_store::PositionedCellInfo>,
        ) {
            let code_cell = ckbadger_store::PositionedCellInfo::new(
                ckbadger_store::LiveCellInfo {
                    capacity: 10000,
                    lock_code_hash: [0x11; 32],
                    lock_hash_type: 1,
                    lock_args: vec![],
                    type_code_hash: Some(ckbadger_store::keys::TYPE_ID_CODE_HASH),
                    type_hash_type: Some(1),
                    type_args: Some(vec![0x34; 32]),
                    data_size: 32,
                    udt_amount: None,
                    data_hash: Some(self.binary.clone().try_into().unwrap()),
                },
                10,
            );
            let mut tx = empty_tx(block);
            tx.inputs = vec![crate::parser::transaction::ParsedInput {
                previous_tx_hash: [0x44; 32],
                previous_output_index: 0,
                since: 0,
            }];
            tx.inputs_count = 1;
            tx.total_input_capacity = 10000;
            tx.fee = 10000;
            (tx, HashMap::from([((vec![0x44; 32], 0), code_cell)]))
        }
    }

    /// A transaction at `block` that touches no script: no input, no output.
    fn empty_tx(block: i64) -> crate::sync::types::TxData {
        crate::sync::types::TxData {
            hash: [block as u8; 32],
            block_number: block,
            tx_index: 1,
            inputs_count: 0,
            outputs_count: 0,
            is_cellbase: false,
            inputs: vec![],
            cells: vec![],
            witnesses: vec![],
            total_input_capacity: 0,
            total_output_capacity: 0,
            fee: 0,
            tx_size: 0,
            cycles: None,
            timestamp: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            semantic_tags: 0,
        }
    }

    /// Registry 14 (R13): the live rollup reads a declared retired Type ID reference at each
    /// step's block. Below the declared block the copy counts in the family of the binary it
    /// runs; the block whose transaction consumes its code cell with no successor, the block
    /// the registry declares, moves its cells to the declaring family in that block's scope,
    /// the binary staying a's; rolling that block back restores them. A declaration one block
    /// early stops the rollup at that block (the copy still runs code there), naming the
    /// reference, the block and the binary.
    #[test]
    fn the_live_rollup_moves_a_declared_retired_type_ids_cells_at_its_block() {
        let fixture = DeclaredCopy::new(21);
        assert_eq!(fixture.counts("a"), (4, 2, 200), "the copy runs a's binary");
        assert_eq!(fixture.counts("first"), (0, 0, 0));
        fixture.batch(&[20], &[], &HashMap::new()).unwrap();
        assert_eq!(
            fixture.counts("a"),
            (4, 2, 200),
            "below the declared block: the old rule"
        );
        let (retiring, input_cells) = fixture.retiring(21);
        fixture.batch(&[], &[retiring], &input_cells).unwrap();
        assert_eq!(
            fixture
                .store
                .get_script_reference_version_hash(1, &fixture.copy)
                .unwrap(),
            None,
            "the copy runs nothing"
        );
        assert_eq!(
            fixture.counts("first"),
            (4, 2, 200),
            "at its block, the declared family"
        );
        assert_eq!(fixture.counts("a"), (0, 0, 0));
        let binary = fixture
            .store
            .get_script_version(&fixture.binary)
            .unwrap()
            .unwrap();
        assert_eq!(
            binary.family_id.as_deref(),
            Some("a"),
            "the binary stays a's"
        );
        fixture.store.rollback_to_block(20).unwrap();
        assert_eq!(
            fixture.counts("a"),
            (4, 2, 200),
            "rolled back below the block"
        );
        assert_eq!(fixture.counts("first"), (0, 0, 0));
        assert_eq!(
            fixture
                .store
                .get_script_reference_version_hash(1, &fixture.copy)
                .unwrap(),
            Some(fixture.binary.clone())
        );

        let early = DeclaredCopy::new(20);
        let error = format!(
            "{:#}",
            early.batch(&[20], &[], &HashMap::new()).unwrap_err()
        );
        assert!(
            error.contains("runs code at or past its retirement block")
                && error.contains(&hex::encode(&early.copy))
                && error.contains("retired_at=20")
                && error.contains("at_block=20")
                && error.contains(&hex::encode(&early.binary)),
            "{error}"
        );
    }

    /// Registry 14 (R15): a block declared too late (the code cell consumed at 21, the
    /// registry saying 23) leaves the old rule in force between the true block and the
    /// declared one (the retired copy in no family) and no wrong row at or past it: the
    /// declared block is a step of the rollup though nothing else moves there, and its rows
    /// are that block's (a rollback below it restores the old rule's).
    #[test]
    fn a_block_declared_too_late_is_a_rollup_step_of_its_own() {
        let fixture = DeclaredCopy::new(23);
        let (retiring, input_cells) = fixture.retiring(21);
        fixture.batch(&[], &[retiring], &input_cells).unwrap();
        assert_eq!(
            fixture.counts("a"),
            (0, 0, 0),
            "retired, an unregistered copy: no family"
        );
        assert_eq!(
            fixture.counts("first"),
            (0, 0, 0),
            "below the declared block: the old rule"
        );
        fixture
            .batch(&[], &[empty_tx(22), empty_tx(23)], &HashMap::new())
            .unwrap();
        assert_eq!(
            fixture.counts("first"),
            (4, 2, 200),
            "at the declared block"
        );
        assert_eq!(fixture.counts("a"), (0, 0, 0));
        fixture.store.rollback_to_block(22).unwrap();
        assert_eq!(
            fixture.counts("first"),
            (0, 0, 0),
            "rolled back below the block"
        );
    }

    /// Fix round, S5 (read A, finding 7): the forced step's own refusal. A declaration at a
    /// block where nothing else moves, while the copy still runs code there: the declared block
    /// is a step of its own, and it refuses, naming the reference, the block and the binary. (A
    /// rollup without the forced step would take no step at block 22 and say nothing.)
    #[test]
    fn the_forced_step_at_a_declared_block_refuses_a_copy_that_still_runs_code() {
        let fixture = DeclaredCopy::new(22);
        fixture
            .batch(&[], &[empty_tx(21)], &HashMap::new())
            .unwrap();
        let error = format!(
            "{:#}",
            fixture
                .batch(&[], &[empty_tx(22)], &HashMap::new())
                .unwrap_err()
        );
        assert!(
            error.contains("runs code at or past its retirement block")
                && error.contains(&hex::encode(&fixture.copy))
                && error.contains("at_block=22")
                && error.contains(&hex::encode(&fixture.binary)),
            "{error}"
        );
    }
}
