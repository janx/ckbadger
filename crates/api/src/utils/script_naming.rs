//! The one rule of a script's name (lane rd/api-lock-names, the fix round's
//! ruling): **a script is named by the code it runs.**
//!
//! A script is its pair (code hash, hash type). Its name comes from exactly
//! one source, decided by the pair:
//!
//! - a pseudo deployment (Zero Lock, Type ID), which has no code cell, is
//!   named by its own label row (`script_info`, which label import writes for
//!   the pseudo deployments only);
//! - every other pair is named by the family of the code it runs:
//!   [`reference_form_family`], THE membership rule the family usage, the
//!   script list and the most-utilized chart count by, so counting and naming
//!   agree by construction. By `type`, the deployment whose Type ID hash (or
//!   observed binding) it is; by `data` / `data1` / `data2`, the binary whose
//!   data hash it is;
//! - a pair that runs no registered family's code has no name. There is no
//!   read by the code hash alone and no name borrowed across hash kinds: a
//!   Type ID hash by `data` names a cell whose data hashes to a type hash,
//!   which no code does, so it runs nothing and has no name.
//!
//! A named pair that is not the reference the registry registers for its code
//! (another data hash type; the data hash of a version registered by its Type
//! ID) carries its hash type in [`ScriptName::by`], and the page writes it
//! beside the name ("xUDT · by data2").
//!
//! Cost: a [`ScriptNamer`] loads the registry once (every `script_versions`
//! row, every family, the pseudo labels) on its first name, then per distinct
//! pair runs the membership rule (by `type`: the live code cells under that
//! type hash, then the observed binding; by `data*`: the persisted binding)
//! and caches the answer for the rest of its request.

use std::collections::{HashMap, HashSet};

use ckbadger_store::{
    types::{ScriptFamilyInfo, ScriptInfo, ScriptVersionInfo},
    CkbadgerStore, ReferenceCode, ScriptFamilyMembershipIndex,
};

use super::script_resolution::{
    hash_type_to_string, historical_family_member_candidate, is_known_script_name,
    observed_type_id_references_from_versions, reference_form_member_version_with_lineage,
    script_hash_type,
};

/// The family of one reference form, and the binaries it was decided from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceFormFamily<'m> {
    pub family_id: Option<&'m str>,
    /// The binary the form runs now, where it runs exactly one.
    pub current_version_hash: Option<Vec<u8>>,
    /// The binary its family was read from: the current one, or the form's
    /// observed binding where it runs none now (a retired type reference);
    /// none where it runs several.
    pub family_version_hash: Option<Vec<u8>>,
    /// A generic type reference whose live code cells hold several binaries
    /// (the lead's ruling): a family only where all are one family's versions.
    pub runs_several: bool,
}

/// THE family of one reference form (code hash, hash type): the rule the
/// family usage, the script list, the most-utilized chart and every name
/// read. `is_allowed_version` admits a data form's own hash as its binary;
/// `observed_type_id` says the reference is an observed native Type ID.
pub fn reference_form_family<'m>(
    store: &CkbadgerStore,
    membership: &'m ScriptFamilyMembershipIndex,
    is_allowed_version: &dyn Fn(&[u8]) -> bool,
    observed_type_id: bool,
    reference_hash: &[u8],
    hash_type: u8,
) -> anyhow::Result<ReferenceFormFamily<'m>> {
    let code = reference_form_member_version_with_lineage(
        store,
        hash_type,
        reference_hash,
        is_allowed_version,
        Some(observed_type_id),
    )?;
    // A form that runs nothing now keeps its chain-observed binding's family
    // (a retired reference: the code it ran).
    let binding = match &code {
        ReferenceCode::None => {
            historical_family_member_candidate(store, hash_type, reference_hash, None)?
        }
        ReferenceCode::One(_) | ReferenceCode::Several(_) => None,
    };
    let family_id =
        membership.family_of_form(reference_hash, hash_type, &code, binding.as_deref())?;
    let current_version_hash = code.current().map(<[u8]>::to_vec);
    Ok(ReferenceFormFamily {
        family_id,
        family_version_hash: current_version_hash.clone().or(binding),
        current_version_hash,
        runs_several: matches!(code, ReferenceCode::Several(_)),
    })
}

/// A script's name, as every site writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptName {
    pub name: String,
    /// The pair's hash type where the pair is not the reference the registry
    /// registers for this code: the same code by another reference, written
    /// beside the name. `None` for a registered reference and a pseudo
    /// deployment.
    pub by: Option<&'static str>,
    /// The family the name is; `None` for a pseudo deployment.
    pub family_id: Option<String>,
    pub deprecated: bool,
    pub description: Option<String>,
    pub category: Option<String>,
}

impl ScriptName {
    /// The hash type to write beside the name, as the wire carries it.
    pub fn by(&self) -> Option<String> {
        self.by.map(str::to_string)
    }
}

/// The registry as the naming rule reads it.
pub struct ScriptRegistry {
    versions: HashMap<Vec<u8>, ScriptVersionInfo>,
    membership: ScriptFamilyMembershipIndex,
    observed_type_ids: HashSet<Vec<u8>>,
    families: HashMap<String, ScriptFamilyInfo>,
    /// Every registered reference form, `(hash type, reference)`.
    registered: HashSet<(u8, Vec<u8>)>,
    /// The pseudo deployments' labels, by pair.
    pseudo: HashMap<(Vec<u8>, u8), ScriptInfo>,
}

/// THE family membership the API reads by, one construction for every site:
/// the registry's versions and families (a family's declared retired Type ID
/// reference, registry 14) at the store's synced block, all from the
/// request's pinned view. The family rows stand at that block: the live
/// rollup writes the rows that changed in the batch that writes the tip (a
/// row it does not rewrite was written at an earlier block and stands at this
/// one); a bulk run writes its rows at finalize, before its tip, and until
/// the tip is written the synced block lags the rows.
pub fn script_membership<'f>(
    store: &CkbadgerStore,
    versions: &[(Vec<u8>, ScriptVersionInfo)],
    families: impl IntoIterator<Item = &'f ScriptFamilyInfo>,
) -> anyhow::Result<ScriptFamilyMembershipIndex> {
    let (synced, _) = store.get_sync_tip()?;
    ScriptFamilyMembershipIndex::new(versions.iter().map(|(_, info)| info), families, synced)
}

impl ScriptRegistry {
    pub fn load(store: &CkbadgerStore) -> anyhow::Result<Self> {
        let versions = store.list_script_versions()?;
        let families: HashMap<String, ScriptFamilyInfo> =
            store.list_script_families()?.into_iter().collect();
        let membership = script_membership(store, &versions, families.values())?;
        let observed_type_ids = observed_type_id_references_from_versions(&versions);
        let registered = versions
            .iter()
            .flat_map(|(_, info)| {
                info.registered_references
                    .iter()
                    .map(|(reference, hash_type)| (*hash_type, reference.clone()))
            })
            .collect();
        Ok(Self {
            versions: versions.into_iter().collect(),
            membership,
            observed_type_ids,
            families,
            registered,
            pseudo: store.list_script_infos()?.into_iter().collect(),
        })
    }

    /// The family membership index the registry was built with.
    pub fn membership(&self) -> &ScriptFamilyMembershipIndex {
        &self.membership
    }

    /// Whether `hash` is a binary of a registered family.
    pub fn is_family_version(&self, hash: &[u8]) -> bool {
        self.versions
            .get(hash)
            .is_some_and(|version| version.family_id.is_some())
    }

    /// Whether the registry registers the pair as a version's reference.
    pub fn is_registered(&self, reference: &[u8], hash_type: u8) -> bool {
        self.registered.contains(&(hash_type, reference.to_vec()))
    }

    /// Whether `reference` is an observed native Type ID.
    pub fn is_observed_type_id(&self, reference: &[u8]) -> bool {
        self.observed_type_ids.contains(reference)
    }

    /// The family of a reference form ([`reference_form_family`]).
    pub fn family<'r>(
        &'r self,
        store: &CkbadgerStore,
        reference_hash: &[u8],
        hash_type: u8,
    ) -> anyhow::Result<ReferenceFormFamily<'r>> {
        reference_form_family(
            store,
            &self.membership,
            &|hash| self.is_family_version(hash),
            self.is_observed_type_id(reference_hash),
            reference_hash,
            hash_type,
        )
    }

    /// THE name of a pair (the module's rule): a pseudo deployment's label,
    /// or the family of the code it runs, or none.
    pub fn name(
        &self,
        store: &CkbadgerStore,
        code_hash: &[u8],
        hash_type: u8,
    ) -> anyhow::Result<Option<ScriptName>> {
        let hash_type_label = hash_type_to_string(hash_type).ok_or_else(|| {
            anyhow::anyhow!(
                "script 0x{} has hash type {hash_type}, not a CKB hash type",
                hex::encode(code_hash)
            )
        })?;
        let pseudo = self.pseudo.get(&(code_hash.to_vec(), hash_type));
        let form = self.family(store, code_hash, hash_type)?;
        match (pseudo, form.family_id) {
            // Label import writes a label row for a pseudo deployment only,
            // and a pseudo deployment has no code: a pair that is both is a
            // registry fault, named.
            (Some(label), Some(family_id)) => anyhow::bail!(
                "script 0x{} by {hash_type_label} is the pseudo deployment {:?} and runs the \
                 code of family {family_id}",
                hex::encode(code_hash),
                label.name
            ),
            (Some(label), None) => Ok(Some(label.name.trim())
                .filter(|name| is_known_script_name(Some(name)))
                .map(|name| ScriptName {
                    name: name.to_string(),
                    by: None,
                    family_id: None,
                    deprecated: label.deprecated,
                    description: label.description.clone(),
                    category: label.category.clone(),
                })),
            (None, Some(family_id)) => {
                let family = self.families.get(family_id).ok_or_else(|| {
                    anyhow::anyhow!(
                        "script 0x{} by {hash_type_label} runs the code of family {family_id}, \
                         which has no family row",
                        hex::encode(code_hash)
                    )
                })?;
                // The version it runs says whether that version is deprecated;
                // a form known only by its family's observed Type ID lineage
                // runs no version now, and takes the family's flag.
                let deprecated = match form
                    .family_version_hash
                    .as_ref()
                    .and_then(|hash| self.versions.get(hash))
                {
                    Some(version) => version.deprecated,
                    None => family.deprecated,
                };
                // The registry's own reference for this script: a version's
                // registered reference, or the retired Type ID it declares as
                // this script (registry 14); nothing is written beside its name.
                let registered = self.registered.contains(&(hash_type, code_hash.to_vec()))
                    || (hash_type == 1
                        && self.membership.declared_family(code_hash) == Some(family_id));
                Ok(Some(ScriptName {
                    name: family_name(family).to_string(),
                    by: (!registered).then_some(hash_type_label),
                    family_id: Some(family_id.to_string()),
                    deprecated,
                    description: family.description.clone(),
                    category: family.category.clone(),
                }))
            }
            (None, None) => Ok(None),
        }
    }
}

/// The names of one request's scripts: the registry loaded once on the first
/// name, each pair named once ([`ScriptRegistry::name`]).
pub struct ScriptNamer<'a> {
    store: &'a CkbadgerStore,
    registry: Option<ScriptRegistry>,
    names: HashMap<(Vec<u8>, u8), Option<ScriptName>>,
}

impl<'a> ScriptNamer<'a> {
    pub fn new(store: &'a CkbadgerStore) -> Self {
        Self {
            store,
            registry: None,
            names: HashMap::new(),
        }
    }

    /// The name of the pair (`code_hash`, `hash_type`).
    pub fn name(&mut self, code_hash: &[u8], hash_type: u8) -> anyhow::Result<Option<ScriptName>> {
        let key = (code_hash.to_vec(), hash_type);
        if let Some(name) = self.names.get(&key) {
            return Ok(name.clone());
        }
        if self.registry.is_none() {
            self.registry = Some(ScriptRegistry::load(self.store)?);
        }
        let registry = self
            .registry
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the script registry was not loaded"))?;
        let name = registry.name(self.store, code_hash, hash_type)?;
        self.names.insert(key, name.clone());
        Ok(name)
    }

    /// The name of a pair whose hash type is as stored (`i16`), checked to
    /// be one CKB defines.
    pub fn name_stored(
        &mut self,
        code_hash: &[u8],
        hash_type: i16,
    ) -> anyhow::Result<Option<ScriptName>> {
        let hash_type = script_hash_type(code_hash, hash_type)?;
        self.name(code_hash, hash_type)
    }

    /// A script version's words ([`version_words`]), its family read from the
    /// registry this namer loads once a request.
    pub fn version_words(
        &mut self,
        version_hash: &[u8],
        version: &ScriptVersionInfo,
    ) -> anyhow::Result<Option<VersionWords>> {
        if self.registry.is_none() {
            self.registry = Some(ScriptRegistry::load(self.store)?);
        }
        let registry = self
            .registry
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the script registry was not loaded"))?;
        let family = version
            .family_id
            .as_deref()
            .and_then(|family_id| registry.families.get(family_id));
        version_words(version_hash, version, family)
    }

    /// The family of a binary a pair runs, where it is not the pair's
    /// family ([`other_family`]): only a `type` pair is a Type ID; read from
    /// the registry this namer loads once a request.
    pub fn other_family(
        &mut self,
        version_hash: &[u8],
        version: &ScriptVersionInfo,
        reference: &[u8],
        hash_type: u8,
    ) -> anyhow::Result<Option<crate::response::OtherFamilyResponse>> {
        if hash_type != 1 {
            return Ok(None);
        }
        if self.registry.is_none() {
            self.registry = Some(ScriptRegistry::load(self.store)?);
        }
        let registry = self
            .registry
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the script registry was not loaded"))?;
        other_family(
            version_hash,
            version,
            reference,
            &registry.membership,
            &registry.families,
        )
    }
}

/// THE name of a family, as every reader prints it (lane I6B fix round, R9):
/// the family row's `name` as label import wrote it, unchanged. It is the key
/// of `script_family_by_name`, by which `/scripts/{name}` finds the family, so
/// a name printed in any other form (trimmed, cased) would name a page that is
/// not found. Pair naming ([`ScriptRegistry::name`]) trimmed it and a
/// version's words ([`version_words`]) did not; both now call this.
pub fn family_name(family: &ScriptFamilyInfo) -> &str {
    &family.name
}

/// A script version's words: its name, description, website and category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionWords {
    pub name: String,
    pub description: Option<String>,
    pub website: Option<String>,
    pub category: Option<String>,
}

/// THE words of a script version (lane I6B): its FAMILY's, read from the
/// family row `family` (the row of `version.family_id`, which the caller
/// read). A version row's own `name`, `description`, `website` and `category`
/// are copies and are never read: the registry gives a version no words of
/// its own (no version entry has a `name`), label import copies its family's
/// into a registered version, the block writer copies its template's into a
/// Type ID lineage version at birth, and a rename in the registry reaches the
/// family row (`docs/STORE_SCHEMA.md`). A version row with no family is a
/// binary the registry does not name: it has no words (`None`). One that holds
/// a name all the same is a state no writer makes, refused with its hash; so
/// is a family row that is missing or is another family's.
pub fn version_words(
    version_hash: &[u8],
    version: &ScriptVersionInfo,
    family: Option<&ScriptFamilyInfo>,
) -> anyhow::Result<Option<VersionWords>> {
    let hash = || format!("0x{}", hex::encode(version_hash));
    match (version.family_id.as_deref(), family) {
        (None, None) => {
            anyhow::ensure!(
                version.name.is_none(),
                "script version {} has no family but holds the name {:?}: no writer names a \
                 version without its family",
                hash(),
                version.name
            );
            Ok(None)
        }
        (None, Some(family)) => anyhow::bail!(
            "script version {} has no family, but the family row {} was read for it",
            hash(),
            family.family_id
        ),
        (Some(family_id), None) => anyhow::bail!(
            "script version {} is of family {family_id}, which has no family row",
            hash()
        ),
        (Some(family_id), Some(family)) => {
            anyhow::ensure!(
                family.family_id == family_id,
                "script version {} is of family {family_id}, but the family row {} was read \
                 for it",
                hash(),
                family.family_id
            );
            Ok(Some(VersionWords {
                name: family_name(family).to_string(),
                description: family.description.clone(),
                website: family.website.clone(),
                category: family.category.clone(),
            }))
        }
    }
}

/// The hash type bytes in VM order: `type` (resolved by Type ID), then the
/// data-hash forms by the CKB-VM version they run on (`data1`, `data2`,
/// `data`). The order of `/hardforks`' lanes and of a version's registered
/// hash types ([`registered_hash_types`]).
pub const HASH_TYPE_LANES: [u8; 4] = [1, 2, 4, 0];

/// The hash types the registry registers a version under: the forms of its
/// `registered_references` (label import is their one writer; chain
/// observations never add one), each hash type once, in [`HASH_TYPE_LANES`]
/// order. Empty for a binary the registry does not name: one the chain
/// delivered under a registered Type ID (the indexer's Type ID lineage gives it
/// a version row, its family, the deployment block and the reference's
/// binding, and no registration: `apply_type_id_lineage`), and one of no family.
///
/// A form whose byte is no CKB hash type is a row no writer makes (label
/// import writes the registry's hash type labels' bytes): refused, naming the
/// version, so that "registered" ([`is_registered_version`]) and these hash
/// types cannot disagree.
pub fn registered_hash_types(
    version_hash: &[u8],
    version: &ScriptVersionInfo,
) -> anyhow::Result<Vec<&'static str>> {
    for (reference, form) in &version.registered_references {
        anyhow::ensure!(
            HASH_TYPE_LANES.contains(form),
            "script version 0x{} registers the reference 0x{} by the byte {form}, which is no \
             CKB hash type",
            hex::encode(version_hash),
            hex::encode(reference)
        );
    }
    HASH_TYPE_LANES
        .iter()
        .filter(|lane| {
            version
                .registered_references
                .iter()
                .any(|(_, form)| form == *lane)
        })
        .map(|lane| {
            hash_type_to_string(*lane)
                .ok_or_else(|| anyhow::anyhow!("hash type lane {lane} has no label"))
        })
        .collect()
}

/// THE decision whether the registry names a script version (protocol drift
/// round, lane W): it is registered under at least one hash type
/// ([`registered_hash_types`], whose list `/hardforks` states as a marker's
/// `hashTypes`, so the two read one rule). A version the chain delivered under
/// a registered Type ID and the registry does not list is not: it carries its
/// family's name and is counted with its family, but no one has read the
/// registry's entry for it, and the explorer's reading of the protocol's cells
/// was written against the binaries the registry lists.
pub fn is_registered_version(
    version_hash: &[u8],
    version: &ScriptVersionInfo,
) -> anyhow::Result<bool> {
    Ok(!registered_hash_types(version_hash, version)?.is_empty())
}

/// THE decision whether the registry names a script version for the reading
/// of the family of a reference that runs or ran it (protocol drift round,
/// lane X): the version is registered ([`is_registered_version`]) and is a
/// version of that family. `reference_family` is the reference's family by
/// the family rule (`ScriptFamilyMembershipIndex`): a registered Type ID's
/// registration, whatever it runs; an unregistered reference's, the family of
/// what it runs (so the version's own). A registered Type ID of family F
/// running a binary the registry lists only under family G is not registered
/// for F: the code F's cells run is not the code F's reading was written
/// against. `/protocol-reads` (and through it verify F11), a family's
/// versions, a code cell's Type ID lineage and the lookup all read it.
pub fn is_registered_for_reference(
    version_hash: &[u8],
    version: &ScriptVersionInfo,
    reference_family: Option<&str>,
) -> anyhow::Result<bool> {
    Ok(is_registered_version(version_hash, version)?
        && version.family_id.is_some()
        && version.family_id.as_deref() == reference_family)
}

/// One deployment of a binary under a registered Type ID of a family that is
/// not the binary's (protocol drift round, lane X): a fact the chain states
/// and both rows record (the version row's `type_id_deployments`, the
/// reference's registration). The family rule keeps the binary its family
/// and the reference its registration's; this names where they part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentAcrossFamilies {
    pub version_hash: Vec<u8>,
    /// The binary's family (the registry's, or the first registered Type
    /// ID's to deploy it).
    pub version_family: Option<String>,
    pub type_script_hash: Vec<u8>,
    /// The registered Type ID's family (its registration's).
    pub type_id_family: String,
    pub block_number: i64,
}

/// THE rule of a binary and a Type ID of two families (lane X): where
/// `reference` is a registered Type ID (observed) whose family is not the
/// family of the binary `version`, that Type ID's family and the binary's
/// (`None` for a binary of no family); else `None`. Every answer that tells
/// the two apart reads it: [`deployments_across_families`] (a family's
/// `binariesOfOtherFamilies`, a version's `deployedUnderOtherFamilies`) and
/// [`other_family`] (an answer's `otherFamily`).
pub fn family_across<'a>(
    version: &'a ScriptVersionInfo,
    reference: &[u8],
    membership: &'a ScriptFamilyMembershipIndex,
) -> Option<(&'a str, Option<&'a str>)> {
    let type_id_family = membership.registered_type_id_family(reference)?;
    let version_family = version.family_id.as_deref();
    (version_family != Some(type_id_family)).then_some((type_id_family, version_family))
}

/// THE list of [`DeploymentAcrossFamilies`] of `versions` (every version
/// row), in their order and each row's deployments' (chain) order: a family
/// page reads it both ways, the binaries its registered Type IDs ran that are
/// other families', and, for each of its versions, the other families'
/// registered Type IDs that deployed it.
pub fn deployments_across_families(
    versions: &[(Vec<u8>, ScriptVersionInfo)],
    membership: &ScriptFamilyMembershipIndex,
) -> Vec<DeploymentAcrossFamilies> {
    versions
        .iter()
        .flat_map(|(version_hash, version)| {
            version
                .type_id_deployments
                .iter()
                .filter_map(move |(reference, block)| {
                    let (type_id_family, version_family) =
                        family_across(version, reference, membership)?;
                    Some(DeploymentAcrossFamilies {
                        version_hash: version_hash.clone(),
                        version_family: version_family.map(str::to_string),
                        type_script_hash: reference.clone(),
                        type_id_family: type_id_family.to_string(),
                        block_number: *block,
                    })
                })
        })
        .collect()
}

/// An answer's `otherFamily` for the binary `version` (`version_hash`) run by
/// `reference` (protocol drift round, lane U, sixth dispatch): the binary's
/// family and its name where [`family_across`] holds (the reference is a
/// registered Type ID of another family than the binary's), `None`
/// otherwise. So an answer whose `registered` is `false` says whether the
/// binary is another family's (this) or one the registry lists nowhere
/// (`None`). A binary of no family is no family's, other or not (`None`: the
/// registry lists no binary without giving it a family, and the Type ID
/// lineage gives every binary a registered Type ID deploys one, so such a
/// binary is listed nowhere). A family with no row is the store
/// contradicting itself: refused, naming it.
pub fn other_family(
    version_hash: &[u8],
    version: &ScriptVersionInfo,
    reference: &[u8],
    membership: &ScriptFamilyMembershipIndex,
    families: &HashMap<String, ScriptFamilyInfo>,
) -> anyhow::Result<Option<crate::response::OtherFamilyResponse>> {
    let Some((_, Some(family_id))) = family_across(version, reference, membership) else {
        return Ok(None);
    };
    let family = families.get(family_id).ok_or_else(|| {
        anyhow::anyhow!(
            "binary 0x{} is family {family_id}'s, which has no family row",
            hex::encode(version_hash)
        )
    })?;
    Ok(Some(crate::response::OtherFamilyResponse {
        family_id: family_id.to_string(),
        family_name: Some(family_name(family).to_string()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ckbadger_store::types::{ScriptFamilyInfo, ScriptInfo, ScriptVersionInfo};

    /// A family `fam` ("Fam") whose binary `binary` is registered by its Type
    /// ID `type_id` (a binding the indexer records when it sees the code
    /// cell) and by its data hash under `data1`; and the pseudo label
    /// "Zero Lock" at (0x00…00, data).
    fn seeded(type_id: [u8; 32], binary: [u8; 32]) -> (tempfile::TempDir, CkbadgerStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = CkbadgerStore::open_test_unified(dir.path()).unwrap();
        store
            .put_script_family_direct(
                "fam",
                &ScriptFamilyInfo {
                    family_id: "fam".into(),
                    name: "Fam".into(),
                    description: Some("the family".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version(
                &binary,
                &ScriptVersionInfo {
                    version_hash: binary.to_vec(),
                    registered_references: vec![(type_id.to_vec(), 1), (binary.to_vec(), 2)],
                    name: Some("Fam".into()),
                    family_id: Some("fam".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .put_script_version_by_family_direct("fam", &binary)
            .unwrap();
        store
            .put_script_reference_to_version_direct(1, &type_id, &binary)
            .unwrap();
        store
            .put_script_info_direct(
                &[0u8; 32],
                0,
                &ScriptInfo {
                    name: "Zero Lock".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        (dir, store)
    }

    /// The fix round's ruling: a script is named by the code it runs. Its
    /// registered references are named and say nothing more; the same binary
    /// by another data hash type is named and carries its hash type; a Type
    /// ID hash by `data` runs no code and has no name, nor does the binary's
    /// data hash by `type`, nor an unknown pair; a pseudo deployment is named
    /// by its own label row.
    #[test]
    fn a_script_is_named_by_the_code_it_runs() {
        let type_id = [0x9b; 32];
        let binary = [0x70; 32];
        let (_dir, store) = seeded(type_id, binary);
        let mut names = ScriptNamer::new(&store);
        let named = |name: &str, by: Option<&'static str>| ScriptName {
            name: name.to_string(),
            by,
            family_id: Some("fam".to_string()),
            deprecated: false,
            description: Some("the family".to_string()),
            category: None,
        };
        assert_eq!(names.name(&type_id, 1).unwrap(), Some(named("Fam", None)));
        assert_eq!(names.name(&binary, 2).unwrap(), Some(named("Fam", None)));
        assert_eq!(
            names.name(&binary, 0).unwrap(),
            Some(named("Fam", Some("data")))
        );
        assert_eq!(
            names.name(&binary, 4).unwrap(),
            Some(named("Fam", Some("data2")))
        );
        for hash_type in [0u8, 2, 4] {
            assert_eq!(
                names.name(&type_id, hash_type).unwrap(),
                None,
                "a Type ID hash by {hash_type} runs no code"
            );
        }
        assert_eq!(names.name(&binary, 1).unwrap(), None);
        assert_eq!(names.name(&[0x03; 32], 1).unwrap(), None);
        assert_eq!(
            names
                .name(&[0u8; 32], 0)
                .unwrap()
                .map(|name| (name.name, name.by)),
            Some(("Zero Lock".to_string(), None))
        );
        assert_eq!(names.name(&[0u8; 32], 1).unwrap(), None);
        assert!(names.name_stored(&binary, 3).is_err());
    }

    /// Lane I6B fix round, R9: a family is named one way, its row's name as
    /// stored, by pair naming and by a version's words alike, and the printed
    /// name finds the family (`/scripts/{name}` reads `script_family_by_name`
    /// with it). Pair naming trimmed the name, a version's words did not: the
    /// edge spaces here, a name only a registry that writes one makes, show
    /// the one rule.
    #[test]
    fn a_family_is_named_by_its_row_alike_by_pairs_and_by_versions() {
        let type_id = [0x9b; 32];
        let binary = [0x70; 32];
        let (_dir, store) = seeded(type_id, binary);
        store
            .put_script_family_direct(
                "fam",
                &ScriptFamilyInfo {
                    family_id: "fam".into(),
                    name: " Fam ".into(),
                    description: Some("the family".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store.put_script_family_name_direct(" Fam ", "fam").unwrap();
        let version = store.get_script_version(&binary).unwrap().unwrap();
        let mut names = ScriptNamer::new(&store);
        let by_pair = names.name(&type_id, 1).unwrap().unwrap().name;
        let by_version = names
            .version_words(&binary, &version)
            .unwrap()
            .unwrap()
            .name;
        assert_eq!(by_pair, " Fam ", "pair naming prints the row's name");
        assert_eq!(by_version, by_pair, "a version's words print the same name");
        assert_eq!(
            store
                .get_script_family_id_by_name(&by_pair)
                .unwrap()
                .as_deref(),
            Some("fam"),
            "the printed name finds the family"
        );
    }

    /// One request names each pair once: a second name of the same pair is
    /// not read again.
    #[test]
    fn a_named_pair_is_not_read_again() {
        let (_dir, store) = seeded([0x9b; 32], [0x70; 32]);
        let mut names = ScriptNamer::new(&store);
        names.name(&[0x9b; 32], 1).unwrap();
        store.reset_read_call_counters();
        names.name(&[0x9b; 32], 1).unwrap();
        assert_eq!(store.read_call_counts(), (0, 0), "a named pair is cached");
    }

    /// A label row on a pair that runs a family's code is a registry fault
    /// (label import writes pseudo deployments only), named, never a choice
    /// between two names.
    #[test]
    fn a_label_row_on_a_pair_that_runs_code_is_refused() {
        let (_dir, store) = seeded([0x9b; 32], [0x70; 32]);
        store
            .put_script_info_direct(
                &[0x9b; 32],
                1,
                &ScriptInfo {
                    name: "Default Lock".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let error = ScriptNamer::new(&store)
            .name(&[0x9b; 32], 1)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("is the pseudo deployment") && error.contains("family fam"),
            "{error}"
        );
    }

    /// Registry 14 (R16): a retired Type ID the registry declares as a script of its own is
    /// named, at a synced block at or past its declared block, by its declaring family, with
    /// nothing beside the name (it is the registry's own reference for that script); its data
    /// forms are not named by it; below the block it is named by the code it ran, by `type`.
    #[test]
    fn a_declared_retired_type_id_is_named_by_its_family_from_its_block() {
        let type_id = [0x9b; 32];
        let binary = [0x70; 32];
        let copy = [0xe3; 32];
        for (synced, expected) in [
            (30, Some(("First", None, "first"))),
            (29, Some(("Fam", Some("type"), "fam"))),
        ] {
            let (_dir, store) = seeded(type_id, binary);
            let mut version = store.get_script_version(&binary).unwrap().unwrap();
            version.type_id_deployments = vec![(type_id.to_vec(), 5), (copy.to_vec(), 12)];
            store.put_script_version(&binary, &version).unwrap();
            store
                .put_script_family_direct(
                    "first",
                    &ScriptFamilyInfo {
                        family_id: "first".into(),
                        name: "First".into(),
                        retired_type_id: Some(ckbadger_store::types::RetiredTypeId {
                            reference_hash: copy.to_vec(),
                            retired_at_block: 30,
                        }),
                        ..Default::default()
                    },
                )
                .unwrap();
            if synced < 30 {
                // below the block the copy still runs the code it ran
                store
                    .put_script_reference_to_version_direct(1, &copy, &binary)
                    .unwrap();
            }
            store.update_sync_tip(synced, &[0x5a; 32], 0).unwrap();
            let mut names = ScriptNamer::new(&store);
            assert_eq!(
                names.name(&copy, 1).unwrap().map(|name| (
                    name.name,
                    name.by,
                    name.family_id.unwrap()
                )),
                expected.map(|(name, by, family)| (name.to_string(), by, family.to_string())),
                "synced at {synced}"
            );
            for hash_type in [0u8, 2, 4] {
                assert_eq!(names.name(&copy, hash_type).unwrap(), None);
            }
        }
    }

    /// Protocol drift round, lane W: whether the registry names a version and
    /// the hash types it registers it under are one rule. A version the chain
    /// delivered under a registered Type ID (the lineage's row: its family, its
    /// deployment, no registration) has no hash type and is not registered; a
    /// registered one lists each form's hash type once, in lane order; a form
    /// whose byte is no CKB hash type is refused rather than dropped (dropped,
    /// the list would be empty while the version holds a form).
    #[test]
    fn registered_is_exactly_a_version_with_a_registered_hash_type() {
        let reference = [0xd9; 32];
        let binary = [0xe4; 32];
        let observed = ScriptVersionInfo {
            version_hash: binary.to_vec(),
            family_id: Some("dotcell-account".into()),
            type_id_deployments: vec![(reference.to_vec(), 23_201_400)],
            canonical_reference_hash: Some(reference.to_vec()),
            canonical_hash_type: Some(1),
            ..Default::default()
        };
        assert!(registered_hash_types(&binary, &observed)
            .unwrap()
            .is_empty());
        assert!(!is_registered_version(&binary, &observed).unwrap());

        let registered = ScriptVersionInfo {
            registered_references: vec![
                (binary.to_vec(), 0),
                (binary.to_vec(), 2),
                (reference.to_vec(), 1),
                (binary.to_vec(), 4),
            ],
            ..observed.clone()
        };
        assert_eq!(
            registered_hash_types(&binary, &registered).unwrap(),
            vec!["type", "data1", "data2", "data"]
        );
        assert!(is_registered_version(&binary, &registered).unwrap());

        let malformed = ScriptVersionInfo {
            registered_references: vec![(reference.to_vec(), 3)],
            ..observed
        };
        let error = is_registered_version(&binary, &malformed)
            .unwrap_err()
            .to_string();
        assert!(error.contains("by the byte 3"), "{error}");
        assert!(error.contains(&hex::encode(binary)), "{error}");
        assert!(registered_hash_types(&binary, &malformed).is_err());
    }

    /// Lane X: a version is registered for a reference's family only when it
    /// is registered and is that family's; the testnet shape (USDI Asset's
    /// registered Type ID running the xUDT binary the registry lists under
    /// xUDT) is one deployment across families, listed once, from the rows.
    #[test]
    fn registered_for_a_reference_is_registered_for_its_family_and_crossings_are_listed() {
        let xudt_type_id = [0x25; 32];
        let usdi_type_id = [0xcc; 32];
        let xudt_binary = [0x50; 32];
        let usdi_binary = [0x28; 32];
        let xudt = ScriptVersionInfo {
            version_hash: xudt_binary.to_vec(),
            family_id: Some("xudt".into()),
            registered_references: vec![(xudt_type_id.to_vec(), 1)],
            type_id_deployments: vec![
                (xudt_type_id.to_vec(), 10_000_000),
                (usdi_type_id.to_vec(), 15_069_956),
            ],
            ..Default::default()
        };
        let usdi = ScriptVersionInfo {
            version_hash: usdi_binary.to_vec(),
            family_id: Some("usdi-asset".into()),
            registered_references: vec![(usdi_type_id.to_vec(), 1)],
            type_id_deployments: vec![(usdi_type_id.to_vec(), 15_880_637)],
            ..Default::default()
        };
        assert!(is_registered_for_reference(&xudt_binary, &xudt, Some("xudt")).unwrap());
        assert!(!is_registered_for_reference(&xudt_binary, &xudt, Some("usdi-asset")).unwrap());
        assert!(!is_registered_for_reference(&xudt_binary, &xudt, None).unwrap());
        assert!(is_registered_for_reference(&usdi_binary, &usdi, Some("usdi-asset")).unwrap());
        let unlisted = ScriptVersionInfo {
            registered_references: vec![],
            ..usdi.clone()
        };
        assert!(
            !is_registered_for_reference(&usdi_binary, &unlisted, Some("usdi-asset")).unwrap(),
            "an unlisted binary is registered for no family"
        );
        let versions = vec![
            (usdi_binary.to_vec(), usdi.clone()),
            (xudt_binary.to_vec(), xudt.clone()),
        ];
        let membership =
            ScriptFamilyMembershipIndex::new([&usdi, &xudt], std::iter::empty(), 20_000_000)
                .unwrap();
        assert_eq!(
            deployments_across_families(&versions, &membership),
            vec![DeploymentAcrossFamilies {
                version_hash: xudt_binary.to_vec(),
                version_family: Some("xudt".into()),
                type_script_hash: usdi_type_id.to_vec(),
                type_id_family: "usdi-asset".into(),
                block_number: 15_069_956,
            }]
        );
    }
}
