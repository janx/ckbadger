use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Serialize)]
struct TokenMetadata {
    name: String,
    symbol: String,
    decimals: i16,
    standard: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    mainnet: Option<TokenDeployment>,
    #[serde(default)]
    testnet: Option<TokenDeployment>,
}

#[derive(Deserialize, Serialize)]
struct TokenDeployment {
    code_hash: String,
    hash_type: String,
    args: String,
}

#[derive(Deserialize, Serialize)]
struct ScriptMetadata {
    #[serde(default)]
    metadata_slug: Option<String>,
    name: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    website: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    mainnet: Option<ScriptNetworkMetadata>,
    #[serde(default)]
    testnet: Option<ScriptNetworkMetadata>,
    /// How a lock's args read (`[lock_args]`, R-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lock_args: Option<LockArgsMetadata>,
    /// The CoBuild action schema a type script's actions use (`[cobuild]`, R-7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cobuild: Option<CobuildMetadata>,
}

/// `[lock_args]`: exactly one of `codec` (a layout the API decoder implements
/// from its spec, e.g. flag-driven optional fields) or `fields` (a fixed
/// sequence of byte fields; the args must be exactly their total length).
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LockArgsMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    codec: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fields: Vec<LockArgsFieldMetadata>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LockArgsFieldMetadata {
    name: String,
    bytes: usize,
    /// The field's only valid value, `0x`-hex of exactly `bytes` bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    equals: Option<String>,
}

/// `[cobuild]`: a type script's CoBuild `Action.data` is the molecule union
/// `schema`; the script emits exactly the listed items.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CobuildMetadata {
    schema: String,
    actions: Vec<CobuildActionMetadata>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CobuildActionMetadata {
    /// Union item id.
    id: u32,
    name: String,
    /// Field count of the item's molecule table.
    fields: usize,
}

fn is_hex_of_len(value: &str, bytes: usize) -> bool {
    value
        .strip_prefix("0x")
        .is_some_and(|hex| hex.len() == bytes * 2 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Fail the build on a reference that is not a 32-byte hash (re-sync round E,
/// round 7, Q4): every version's `canonical_ref_hash` and `version_hash`, and
/// a pseudo deployment's `code_hash`, of each network the file lists, as
/// `0x`-hex of 32 bytes; the file, the network and the field named. The
/// registry keys a reference by `[u8; 32]` and says this check is made here.
///
/// Stricter than the label import's own read, in two shapes no bundled file
/// has (accepted as it is, round 8, T3 / the read's L4): hex with no `0x`
/// prefix, which the import's `decode_hex` reads, and an all-zero
/// `version_hash` of a length other than 32 bytes, which the import's
/// `version_attachment` reads as "no version". Either fails the build here,
/// naming the file, the network and the field. A workdir override is not
/// read by the build; the import checks its references.
fn validate_references(path: &Path, script: &ScriptMetadata) {
    let at = path.display();
    for (network, listed) in [("mainnet", &script.mainnet), ("testnet", &script.testnet)] {
        let Some(listed) = listed else {
            continue;
        };
        let mut references: Vec<(&str, &str)> = Vec::new();
        for version in &listed.versions {
            references.push(("canonical_ref_hash", &version.canonical_ref_hash));
            references.push(("version_hash", &version.version_hash));
        }
        if let Some(pseudo) = &listed.pseudo {
            references.push(("pseudo code_hash", &pseudo.code_hash));
        }
        if let Some(retired) = &listed.retired {
            // Registry 14: a declared retired Type ID reference is by `type`
            // and names the block that consumed its code cell.
            if retired.hash_type.0 != "type" {
                panic!(
                    "{at}: {network} `retired` hash_type = {}: a declared retired Type ID \
                     reference is by `type`",
                    retired.hash_type.0
                );
            }
            if retired.retired_at == 0 {
                panic!("{at}: {network} `retired` retired_at = 0: name the block that consumed its code cell");
            }
            references.push(("retired code_hash", &retired.code_hash));
            // The Type ID's args (32 bytes); that `code_hash` is their hash is
            // checked by label import where the file is read (the build has no
            // hashing dependency), and a test holds every bundled file.
            references.push(("retired args", &retired.args));
        }
        for (field, value) in references {
            if !is_hex_of_len(value, 32) {
                panic!("{at}: {network} `{field}` = {value} is not 0x-hex of 32 bytes");
            }
        }
    }
}

/// Fail the build on a `[lock_args]` / `[cobuild]` table the decoders could
/// not read exactly.
fn validate_layouts(path: &Path, script: &ScriptMetadata) {
    let at = path.display();
    if let Some(layout) = &script.lock_args {
        match (&layout.codec, layout.fields.is_empty()) {
            (Some(codec), true) if !codec.trim().is_empty() => {}
            (None, false) => {
                let mut names = HashSet::new();
                for field in &layout.fields {
                    if field.name.trim().is_empty() || !names.insert(field.name.as_str()) {
                        panic!("{at}: [lock_args] field names must be non-empty and unique");
                    }
                    if field.bytes == 0 {
                        panic!("{at}: [lock_args] field `{}` has 0 bytes", field.name);
                    }
                    if let Some(equals) = &field.equals {
                        if !is_hex_of_len(equals, field.bytes) {
                            panic!(
                                "{at}: [lock_args] field `{}` equals `{equals}`, not 0x-hex of {} bytes",
                                field.name, field.bytes
                            );
                        }
                    }
                }
            }
            _ => panic!("{at}: [lock_args] needs exactly one of a non-empty `codec` or `fields`"),
        }
    }
    if let Some(cobuild) = &script.cobuild {
        if cobuild.schema.trim().is_empty() || cobuild.actions.is_empty() {
            panic!("{at}: [cobuild] needs a schema and at least one action");
        }
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for action in &cobuild.actions {
            if !ids.insert(action.id)
                || action.name.trim().is_empty()
                || !names.insert(action.name.as_str())
            {
                panic!("{at}: [cobuild] action ids and names must be unique and non-empty");
            }
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(try_from = "ScriptNetworkMetadataRaw")]
struct ScriptNetworkMetadata {
    versions: Vec<ScriptDeployment>,
    pseudo: Option<PseudoScriptDeployment>,
    /// A retired Type ID reference declared as a script of its own (registry
    /// 14, `[<network>.retired]`).
    retired: Option<RetiredTypeIdDeployment>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ScriptNetworkMetadataRaw {
    #[serde(default)]
    versions: Vec<ScriptDeployment>,
    #[serde(default)]
    pseudo: Option<PseudoScriptDeployment>,
    #[serde(default)]
    retired: Option<RetiredTypeIdDeployment>,
}

impl TryFrom<ScriptNetworkMetadataRaw> for ScriptNetworkMetadata {
    type Error = String;

    fn try_from(raw: ScriptNetworkMetadataRaw) -> Result<Self, Self::Error> {
        let shapes = usize::from(!raw.versions.is_empty())
            + usize::from(raw.pseudo.is_some())
            + usize::from(raw.retired.is_some());
        if shapes != 1 {
            return Err(format!(
                "network metadata must define exactly one of `versions`, `pseudo` or `retired`, \
                 it defines {shapes}"
            ));
        }
        Ok(Self {
            versions: raw.versions,
            pseudo: raw.pseudo,
            retired: raw.retired,
        })
    }
}

/// `[<network>.retired]`: the declared retired Type ID reference's pair and the
/// block that consumed its code cell (checked in [`validate_references`]).
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RetiredTypeIdDeployment {
    code_hash: String,
    hash_type: ValidatedHashType,
    args: String,
    retired_at: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PseudoScriptDeployment {
    code_hash: String,
    hash_type: ValidatedHashType,
}

#[derive(Deserialize, Serialize)]
#[serde(try_from = "ScriptDeploymentRaw")]
struct ScriptDeployment {
    version_hash: String,
    canonical_ref_hash: String,
    canonical_hash_type: ValidatedHashType,
    #[serde(default)]
    deprecated: bool,
    /// Whether the contract, run by this version's binary under a data hash
    /// type, validates a cell of its own script as it does one under the
    /// reference (re-sync round E, rule 2): `validated`, `not_validated` or
    /// `unread`. The registry requires it of every version of a script it
    /// reads (`parser::registry::registered_pairs_by_network`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binary_pairs: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ScriptDeploymentRaw {
    version_hash: String,
    canonical_ref_hash: String,
    canonical_hash_type: String,
    #[serde(default)]
    deprecated: bool,
    #[serde(default)]
    binary_pairs: Option<String>,
}

/// The values of a version's `binary_pairs`.
const BINARY_PAIRS: [&str; 3] = ["validated", "not_validated", "unread"];

impl TryFrom<ScriptDeploymentRaw> for ScriptDeployment {
    type Error = String;

    fn try_from(raw: ScriptDeploymentRaw) -> Result<Self, Self::Error> {
        Ok(Self {
            version_hash: raw.version_hash,
            canonical_ref_hash: raw.canonical_ref_hash,
            canonical_hash_type: ValidatedHashType::new(
                raw.canonical_hash_type,
                "canonical_hash_type",
            )?,
            deprecated: raw.deprecated,
            binary_pairs: match raw.binary_pairs {
                Some(value) if !BINARY_PAIRS.contains(&value.as_str()) => {
                    return Err(format!(
                        "invalid binary_pairs `{value}`: one of {BINARY_PAIRS:?}"
                    ))
                }
                value => value,
            },
        })
    }
}

#[derive(Serialize)]
struct ValidatedHashType(String);

impl ValidatedHashType {
    fn new(value: String, field: &str) -> Result<Self, String> {
        match value.as_str() {
            "data" | "type" | "data1" | "data2" => Ok(Self(value)),
            _ => Err(format!("invalid {field}: `{value}`")),
        }
    }
}

impl<'de> Deserialize<'de> for ValidatedHashType {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        ValidatedHashType::new(value, "hash_type").map_err(serde::de::Error::custom)
    }
}

/// One `docs/metadata/protocols.toml` entry: a protocol id the indexer emits
/// in activity protocol actions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtocolMetadata {
    name: String,
    scripts: Vec<String>,
}

/// The slugs a `fn …(slug: &str)` of the registry's source names in its
/// match arms (`"slug" =>`), read inside that function's body alone (from its
/// signature to its own closing brace, the first line after it that begins
/// with `}` at column 0, whatever follows the brace; round 7, Q3: it read on
/// into the next function, so a `slug_to_protocol` with no `match slug {` was
/// read by `slug_to_standard_lock`'s match and its 25 slugs dropped unseen;
/// round 8, T3: a closing line `} // …` was not an end, and the read ran on
/// in the same way). Fails closed (round 6, M5): the function not found, a
/// body with no end or no `match slug {`, a match with no slug arm or no
/// default arm, or an arm that is neither `"slug" =>` nor `_ =>` (an
/// or-pattern, a guard, a constant, a table) fails the build, naming the
/// function and the line.
fn slugs_in_fn(source: &str, signature: &str) -> Vec<String> {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("registry.rs has no `{signature}`"));
    // The signature's line, 1-based.
    let first_line = source[..start].lines().count() + 1;
    let lines: Vec<&str> = source[start..].lines().collect();
    let body_end = lines
        .iter()
        .position(|line| line.starts_with('}'))
        .unwrap_or_else(|| {
            panic!(
                "registry.rs:{first_line}: `{signature}` has no end (a line that begins with `}}`) \
                 the build can read"
            )
        });
    let open = lines[..body_end]
        .iter()
        .position(|line| line.trim_end().ends_with("match slug {"))
        .unwrap_or_else(|| {
            panic!(
                "registry.rs:{first_line}: `{signature}` has no `match slug {{` the build can read"
            )
        });
    let mut slugs = Vec::new();
    let mut default_arm = false;
    let mut depth = 1i32;
    for (offset, line) in lines.iter().enumerate().skip(open + 1) {
        let at_depth = depth;
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        if depth <= 0 {
            break;
        }
        let text = line.trim();
        if at_depth != 1 || text.is_empty() || text.starts_with("//") {
            continue;
        }
        let number = first_line + offset;
        let unread = || {
            panic!(
                "registry.rs:{number}: an arm of `{signature}` the build cannot read: `{text}` \
                 (an arm is `\"slug\" =>` or the default `_ =>`)"
            )
        };
        if let Some(rest) = text.strip_prefix("_") {
            if !rest.trim_start().starts_with("=>") {
                unread();
            }
            default_arm = true;
            continue;
        }
        let Some(quoted) = text.strip_prefix('"') else {
            unread()
        };
        let Some(close) = quoted.find('"') else {
            unread()
        };
        let slug = &quoted[..close];
        if slug.is_empty()
            || !slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            || !quoted[close + 1..].trim_start().starts_with("=>")
        {
            unread();
        }
        slugs.push(slug.to_string());
    }
    if slugs.is_empty() || !default_arm {
        panic!(
            "registry.rs:{first_line}: `{signature}`'s match has {} slug arm(s) and {} default arm: \
             the build reads one or more `\"slug\" =>` arms and the default `_ =>`",
            slugs.len(),
            if default_arm { "a" } else { "no" }
        );
    }
    slugs
}

/// Re-sync round E, round 5, K4: every version of a script the registry
/// reads states its `binary_pairs` (the registry's protocols, standard locks
/// and Unique Cell, by the slugs `registry.rs` matches; every `udt`-category
/// entry; every entry with a lock-args or CoBuild layout), and every version
/// of one binary, wherever it is listed, states the same value. The registry
/// refuses a missing value too (`registered_pairs_by_network`), at its first
/// reading; here the bundled metadata is refused where it is built.
fn validate_binary_pairs(registry_rs: &Path, scripts: &[ScriptMetadata]) {
    println!("cargo:rerun-if-changed={}", registry_rs.display());
    let source = fs::read_to_string(registry_rs)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", registry_rs.display()));
    let mut registered: HashSet<String> = slugs_in_fn(&source, "fn slug_to_protocol(")
        .into_iter()
        .chain(slugs_in_fn(&source, "fn slug_to_standard_lock("))
        .collect();
    let unique = source
        .split("const UNIQUE_CELL_SLUG: &str = \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("registry.rs names UNIQUE_CELL_SLUG");
    registered.insert(unique.to_string());
    let mut by_binary: BTreeMap<String, (String, String)> = BTreeMap::new();
    for script in scripts {
        let slug = script.metadata_slug.as_deref().expect("slug set above");
        let read = registered.contains(slug)
            || script.category.as_deref() == Some("udt")
            || script.lock_args.is_some()
            || script.cobuild.is_some();
        for (network, deployments) in [("mainnet", &script.mainnet), ("testnet", &script.testnet)] {
            let Some(deployments) = deployments else {
                continue;
            };
            for version in &deployments.versions {
                let Some(value) = &version.binary_pairs else {
                    if read {
                        panic!(
                            "docs/metadata/scripts/{slug}.toml: {network} version {} states no \
                             `binary_pairs`, which every version of a script the registry reads \
                             states (validated, not_validated or unread)",
                            version.version_hash
                        );
                    }
                    continue;
                };
                let at = format!("{slug} ({network})");
                if let Some((other, other_at)) = by_binary.insert(
                    version.version_hash.to_ascii_lowercase(),
                    (value.clone(), at.clone()),
                ) {
                    if other != *value {
                        panic!(
                            "binary {}: {other_at} states binary_pairs `{other}`, {at} states \
                             `{value}`: one binary, one value",
                            version.version_hash
                        );
                    }
                }
            }
        }
    }
}

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let out_dir = env::var("OUT_DIR").unwrap();

    let repo_root = PathBuf::from(&manifest_dir).join("../.."); // crates/indexer -> repo root
    let metadata_dir = repo_root.join("docs/metadata");

    // Rerun triggers
    println!("cargo:rerun-if-changed={}", metadata_dir.display());

    // --- UDT labels ---
    let tokens_dir = metadata_dir.join("tokens");
    let mut token_entries: Vec<TokenMetadata> = Vec::new();
    if tokens_dir.exists() {
        for entry in fs::read_dir(&tokens_dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            let content = fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e));
            let token = toml::from_str::<TokenMetadata>(&content)
                .unwrap_or_else(|e| panic!("failed to parse {}: {}", path.display(), e));
            token_entries.push(token);
        }
    }
    let udt_json = serde_json::to_string(&token_entries).expect("failed to serialize UDT labels");
    fs::write(
        Path::new(&out_dir).join("bundled_udt_labels.json"),
        udt_json,
    )
    .expect("failed to write bundled_udt_labels.json");

    // --- Script labels ---
    let scripts_dir = metadata_dir.join("scripts");
    let mut script_entries: Vec<ScriptMetadata> = Vec::new();
    if scripts_dir.exists() {
        for entry in fs::read_dir(&scripts_dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            let content = fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e));
            let mut script = toml::from_str::<ScriptMetadata>(&content)
                .unwrap_or_else(|e| panic!("failed to parse {}: {}", path.display(), e));
            validate_layouts(&path, &script);
            validate_references(&path, &script);
            script.metadata_slug = Some(
                path.file_stem()
                    .unwrap_or_else(|| panic!("missing file stem for {}", path.display()))
                    .to_string_lossy()
                    .into_owned(),
            );
            script_entries.push(script);
        }
    }
    validate_binary_pairs(
        &PathBuf::from(&manifest_dir).join("src/parser/registry.rs"),
        &script_entries,
    );
    let script_json =
        serde_json::to_string(&script_entries).expect("failed to serialize script labels");
    fs::write(
        Path::new(&out_dir).join("bundled_script_labels.json"),
        script_json,
    )
    .expect("failed to write bundled_script_labels.json");

    // --- Protocol display names ---
    // Each protocol must name a display name and the registry scripts it is
    // detected from; a script slug that does not exist fails the build.
    let protocols_path = metadata_dir.join("protocols.toml");
    println!("cargo:rerun-if-changed={}", protocols_path.display());
    let protocols_content = fs::read_to_string(&protocols_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {}", protocols_path.display(), e));
    let protocols: BTreeMap<String, ProtocolMetadata> = toml::from_str(&protocols_content)
        .unwrap_or_else(|e| panic!("failed to parse {}: {}", protocols_path.display(), e));
    let script_slugs: HashSet<&str> = script_entries
        .iter()
        .filter_map(|script| script.metadata_slug.as_deref())
        .collect();
    let mut protocol_names: BTreeMap<String, String> = BTreeMap::new();
    for (id, protocol) in protocols {
        if id.trim().is_empty() || protocol.name.trim().is_empty() {
            panic!("protocols.toml: protocol `{id}` needs a non-empty id and name");
        }
        if protocol.scripts.is_empty() {
            panic!("protocols.toml: protocol `{id}` lists no registry scripts");
        }
        for slug in &protocol.scripts {
            if !script_slugs.contains(slug.as_str()) {
                panic!("protocols.toml: protocol `{id}` lists unknown script `{slug}`");
            }
        }
        protocol_names.insert(id, protocol.name);
    }
    fs::write(
        Path::new(&out_dir).join("bundled_protocol_names.json"),
        serde_json::to_string(&protocol_names).expect("failed to serialize protocol names"),
    )
    .expect("failed to write bundled_protocol_names.json");

    // The xUDT-compatible deployments' pairs are the registry's
    // (`parser::registry::XUDT_COMPATIBLE_PAIRS`, THE pair rule at runtime):
    // nothing is bundled for them here (resync fix round, logic NOTE N3).
}
