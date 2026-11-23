//! Token metadata provenance (IV-26): the rules that say a token's
//! `name` / `symbol` / `decimals` — what its own Unique Cell says, and a
//! curated label joined over it — and whether the two disagree.
//!
//! A stored token row is the chain's (resync fix round 2, B): the live writer
//! and the bulk snapshot writer both call [`TokenInfo::merge_chain_metadata`]
//! (through `udt::apply_onchain_token_info`) and nothing else. The API joins
//! a token's curated label when it reads the token, by
//! [`TokenInfo::attach_label`] (its one `token_identity` function), and reads
//! [`TokenInfo::checked_metadata_source`],
//! [`TokenInfo::chain_metadata_conflict`] and [`TokenInfo::claimed_symbols`]
//! on what that gives.
use crate::types::{ChainTokenMetadata, OnchainInfoBinding, TokenInfo, TokenMetadataSource};

impl TokenInfo {
    /// THE label rule: a curated label joined to the token's row gives its
    /// name, symbol and decimals ([`Self::apply_label`], the label wins where
    /// it states a field), its icon and its description; the chain's own
    /// values stay beside them (`chain_metadata`). The API applies it when it
    /// reads a token (resync fix round 2, B); no stored row holds a label. The
    /// standard stays the row's: a chain fact, what the pair of the token's
    /// type script runs, which a label never states (resync fix round 3, item
    /// 4, the lead's ruling).
    pub fn attach_label(&mut self, label: &crate::types::TokenLabel) {
        self.apply_label(label.name.clone(), label.symbol.clone(), label.decimals);
        self.icon_url = label.icon_url.clone();
        self.description = label.description.clone();
    }

    /// A curated label writes `name`, `symbol` and `decimals`; the stored
    /// fields are now the label's. The bound chain values are kept.
    pub fn apply_label(&mut self, name: String, symbol: String, decimals: i32) {
        self.name = Some(name);
        self.symbol = Some(symbol);
        self.decimals = Some(decimals);
        self.metadata_source = Some(TokenMetadataSource::Label);
    }

    /// THE fold of a token's on-chain metadata, both sync paths: take one
    /// more binding of the token, in chain order, into its stored row, and
    /// return how the row disagreed with it before (`stored -> chain`), if
    /// it did.
    ///
    /// A token's on-chain metadata is the values of ONE binding, whole: the
    /// last extension binding in chain order, and where there is none the
    /// first co-occurrence (of the bindings that count, which is each
    /// caller's to hand in: the live writer the one
    /// `OnchainTokenInfoTimeline::winner_through` picks, the bulk token
    /// owner its one binding where it is from the token's first block on,
    /// `TokenOwner::emit_snapshot_rows`). So:
    ///
    /// * `XudtExtension`: the xUDT's own args name the Unique Cell. The
    ///   binding takes the place of whatever the row held: `name`, `symbol`
    ///   and `decimals` are the binding's (a name or symbol its Unique Cell
    ///   leaves empty is `None`), the source is chain, `chain_metadata` is
    ///   the binding.
    /// * `IssuanceCooccurrence`: a heuristic. It is taken, whole in the same
    ///   way, only by a row that has no binding yet; a row that has one
    ///   keeps it.
    ///
    /// No field of one binding fills what another left empty, and nothing
    /// here depends on what the row held beyond "has it a binding", so the
    /// row a chain gives is the same however the live path cuts it into
    /// batches, and the same as the bulk sync's, which merges the chain's one
    /// binding into a fresh row. (It was a merge field by field: an extension
    /// binding replaced only the fields it stated and a co-occurrence filled
    /// the empty ones, so a row could hold the name of one binding beside the
    /// symbol of another, by where a live batch was cut.)
    ///
    /// The invariant this leans on: a STORED row holds the chain's values and
    /// nothing else. Its only writers are the two sync paths (the live token
    /// writer and the bulk snapshot), each from the row a token's first cell
    /// gives (no name, symbol or decimals) through this function; no writer
    /// reads a label (it is joined when the row is read,
    /// [`Self::attach_label`]). So a stored row with a name, a symbol or
    /// decimals has `chain_metadata`, they are that binding's, and "has no
    /// binding yet" is `chain_metadata.is_none()`.
    pub fn merge_chain_metadata(&mut self, chain: &ChainTokenMetadata) -> Option<String> {
        let divergence = self.metadata_divergence(
            chain.name.as_deref(),
            chain.symbol.as_deref(),
            Some(i32::from(chain.decimals)),
        );
        let taken = match chain.binding {
            OnchainInfoBinding::XudtExtension => true,
            OnchainInfoBinding::IssuanceCooccurrence => self.chain_metadata.is_none(),
        };
        if taken {
            self.name = chain.name.clone();
            self.symbol = chain.symbol.clone();
            self.decimals = Some(i32::from(chain.decimals));
            self.metadata_source = Some(TokenMetadataSource::Chain);
            self.chain_metadata = Some(chain.clone());
        }
        divergence
    }

    /// The fields where the stored row contradicts what another source
    /// asserts (`None` arguments assert nothing; a field the store does not
    /// hold yet is a gap, not a contradiction). The one comparison used by
    /// label import (label vs. store), both sync write paths (chain vs.
    /// store) and the API's `conflict`.
    pub fn metadata_divergence(
        &self,
        asserted_name: Option<&str>,
        asserted_symbol: Option<&str>,
        asserted_decimals: Option<i32>,
    ) -> Option<String> {
        let mut parts = Vec::new();
        if let (Some(name), Some(asserted)) = (self.name.as_deref(), asserted_name) {
            if name != asserted {
                parts.push(format!("name {name:?} -> {asserted:?}"));
            }
        }
        if let (Some(symbol), Some(asserted)) = (self.symbol.as_deref(), asserted_symbol) {
            if symbol != asserted {
                parts.push(format!("symbol {symbol:?} -> {asserted:?}"));
            }
        }
        if let (Some(decimals), Some(asserted)) = (self.decimals, asserted_decimals) {
            if decimals != asserted {
                parts.push(format!("decimals {decimals} -> {asserted}"));
            }
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// Whether the stored fields disagree with the bound Unique Cell.
    pub fn chain_metadata_conflict(&self) -> bool {
        self.chain_metadata.as_ref().is_some_and(|chain| {
            self.metadata_divergence(
                chain.name.as_deref(),
                chain.symbol.as_deref(),
                Some(i32::from(chain.decimals)),
            )
            .is_some()
        })
    }

    /// The stored source, checked against the stored fields: a row with a
    /// name, symbol or decimals has a source, and a row with none has none.
    /// A disagreement is a corrupt row (an error naming it), never a guess.
    pub fn checked_metadata_source(&self) -> anyhow::Result<Option<TokenMetadataSource>> {
        let has_fields = self.name.is_some() || self.symbol.is_some() || self.decimals.is_some();
        match (self.metadata_source, has_fields) {
            (Some(source), true) => Ok(Some(source)),
            (None, false) => Ok(None),
            (None, true) => anyhow::bail!(
                "token row (type args 0x{}) has name/symbol/decimals but no metadata source",
                hex::encode(&self.type_args)
            ),
            (Some(source), false) => anyhow::bail!(
                "token row (type args 0x{}) has metadata source {source:?} but no name, symbol \
                 or decimals",
                hex::encode(&self.type_args)
            ),
        }
    }

    /// Every symbol the token answers to: the stored one and its Unique
    /// Cell's, without repeats (stored first).
    pub fn claimed_symbols(&self) -> Vec<&str> {
        let mut symbols: Vec<&str> = self.symbol.as_deref().into_iter().collect();
        if let Some(chain) = self
            .chain_metadata
            .as_ref()
            .and_then(|chain| chain.symbol.as_deref())
        {
            if !symbols.contains(&chain) {
                symbols.push(chain);
            }
        }
        symbols
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unnamed_row() -> TokenInfo {
        TokenInfo {
            type_code_hash: vec![0x50; 32],
            hash_type: 2,
            type_args: vec![0x24; 32],
            standard: "xudt".to_string(),
            name: None,
            symbol: None,
            decimals: None,
            max_supply: None,
            first_seen_block: 0,
            icon_url: None,
            description: None,
            transfers_count: 0,
            metadata_source: None,
            chain_metadata: None,
        }
    }

    fn labelled_rgbpp_jump() -> TokenInfo {
        let mut row = unnamed_row();
        row.apply_label("RGB++_Jump".to_string(), "RGB++_Jump".to_string(), 18);
        row
    }

    fn chain(
        name: Option<&str>,
        symbol: Option<&str>,
        decimals: u8,
        binding: OnchainInfoBinding,
    ) -> ChainTokenMetadata {
        ChainTokenMetadata {
            name: name.map(str::to_string),
            symbol: symbol.map(str::to_string),
            decimals,
            binding,
        }
    }

    /// The RGB++_Jump shape: a curated label renames a token whose own Unique
    /// Cell (bound by issuance co-occurrence) calls itself "RGB++". The row
    /// is the chain's; the label, joined when the row is read, gives the
    /// fields, the source says so, the chain's values are kept beside it,
    /// and the disagreement is a conflict.
    ///
    /// (Re-pinned in lane "token metadata one rule", sentence 1. It merged
    /// the co-occurrence into a row a label had written first and pinned
    /// the old merge field by field: a co-occurrence filled gaps only, so
    /// the label kept its fields. A stored row never holds a label (resync
    /// fix round 2, B) and a co-occurrence is now taken whole by a row that
    /// has no binding, so that order is no row a store holds. The label is
    /// joined after the binding, as the API joins it; every assertion on
    /// the joined row stands, and the divergence the merge returned is read
    /// from the joined row. Round 2, T2: named
    /// `cooccurrence_keeps_the_label_and_records_the_chain_values` until
    /// then, the name of the old test: the co-occurrence meets no label
    /// here.)
    #[test]
    fn a_label_joined_after_a_cooccurrence_gives_the_fields_and_keeps_the_chain_values() {
        let mut row = unnamed_row();
        let observed = chain(
            Some("RGB++"),
            Some("RGB++"),
            18,
            OnchainInfoBinding::IssuanceCooccurrence,
        );
        assert_eq!(
            row.merge_chain_metadata(&observed),
            None,
            "a row without a name contradicts nothing"
        );
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Chain));
        row.apply_label("RGB++_Jump".to_string(), "RGB++_Jump".to_string(), 18);
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Label));
        assert_eq!(
            row.metadata_divergence(Some("RGB++"), Some("RGB++"), Some(18))
                .as_deref(),
            Some(r#"name "RGB++_Jump" -> "RGB++", symbol "RGB++_Jump" -> "RGB++""#)
        );
        assert_eq!(
            (row.name.as_deref(), row.symbol.as_deref(), row.decimals),
            (Some("RGB++_Jump"), Some("RGB++_Jump"), Some(18))
        );
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Label));
        assert_eq!(row.chain_metadata, Some(observed));
        assert!(row.chain_metadata_conflict());
        assert_eq!(row.claimed_symbols(), ["RGB++_Jump", "RGB++"]);
        assert_eq!(
            row.checked_metadata_source().unwrap(),
            Some(TokenMetadataSource::Label)
        );
    }

    /// A cryptographic (extension) binding gives the stored row the chain's
    /// fields, the source chain; a label is joined after it when the token is
    /// read, and wins where it states a field, the chain's values beside it.
    /// (Re-pinned in resync fix round 3, item 3: a stored row never holds a
    /// label, so the extension never meets a label-written field; it pinned
    /// the branch that kept one the chain left empty, unreachable since round
    /// 2's B and removed.)
    #[test]
    fn extension_binding_gives_the_row_the_chains_fields_and_a_label_joined_after_wins() {
        let mut row = unnamed_row();
        let full = chain(Some("On"), Some("ON"), 8, OnchainInfoBinding::XudtExtension);
        assert_eq!(row.merge_chain_metadata(&full), None);
        assert_eq!(
            (row.name.as_deref(), row.symbol.as_deref(), row.decimals),
            (Some("On"), Some("ON"), Some(8))
        );
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Chain));
        assert!(!row.chain_metadata_conflict());
        assert_eq!(row.claimed_symbols(), ["ON"]);

        let mut row = unnamed_row();
        let nameless = chain(None, Some("ON"), 8, OnchainInfoBinding::XudtExtension);
        row.merge_chain_metadata(&nameless);
        assert_eq!(row.name.as_deref(), None);
        assert_eq!(row.symbol.as_deref(), Some("ON"));
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Chain));

        row.apply_label("RGB++_Jump".to_string(), "RGB++_Jump".to_string(), 8);
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Label));
        assert_eq!(row.chain_metadata, Some(nameless));
        assert!(
            row.chain_metadata_conflict(),
            "the label's symbol is not the chain's"
        );
        assert_eq!(row.claimed_symbols(), ["RGB++_Jump", "ON"]);
    }

    /// With no label, the Unique Cell fills the row under either binding and
    /// the source is chain; a later co-occurrence never displaces the bound
    /// values (a row that has a binding keeps it), while a later extension
    /// binding does.
    #[test]
    fn unlabelled_tokens_take_the_chain_values_by_binding_strength() {
        let mut row = unnamed_row();
        assert_eq!(row.checked_metadata_source().unwrap(), None);
        let first = chain(
            Some("First"),
            Some("F"),
            6,
            OnchainInfoBinding::IssuanceCooccurrence,
        );
        assert_eq!(row.merge_chain_metadata(&first), None);
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Chain));
        assert_eq!(row.chain_metadata.as_ref(), Some(&first));

        let second = chain(
            Some("Second"),
            Some("S"),
            6,
            OnchainInfoBinding::IssuanceCooccurrence,
        );
        row.merge_chain_metadata(&second);
        assert_eq!(row.symbol.as_deref(), Some("F"));
        assert_eq!(row.chain_metadata.as_ref(), Some(&first));
        assert!(!row.chain_metadata_conflict());

        let extension = chain(Some("Ext"), Some("E"), 2, OnchainInfoBinding::XudtExtension);
        row.merge_chain_metadata(&extension);
        assert_eq!(row.symbol.as_deref(), Some("E"));
        assert_eq!(row.chain_metadata.as_ref(), Some(&extension));
        // A later co-occurrence never displaces an extension binding.
        row.merge_chain_metadata(&second);
        assert_eq!(row.chain_metadata.as_ref(), Some(&extension));
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Chain));
    }

    /// What a row says of its token's on-chain metadata: name, symbol,
    /// decimals, the source and the binding it keeps.
    type ChainFields = (
        Option<String>,
        Option<String>,
        Option<i32>,
        Option<TokenMetadataSource>,
        Option<ChainTokenMetadata>,
    );

    /// The fields a row holds of a binding it took whole.
    fn whole(chain: &ChainTokenMetadata) -> ChainFields {
        (
            chain.name.clone(),
            chain.symbol.clone(),
            Some(i32::from(chain.decimals)),
            Some(TokenMetadataSource::Chain),
            Some(chain.clone()),
        )
    }

    fn held(row: &TokenInfo) -> ChainFields {
        (
            row.name.clone(),
            row.symbol.clone(),
            row.decimals,
            row.metadata_source,
            row.chain_metadata.clone(),
        )
    }

    /// Lane "token metadata one rule", sentence 1: a row holds ONE binding,
    /// whole. Bindings are merged in chain order, one at a time, so the row
    /// is the same however the chain is cut into batches: an extension
    /// binding takes the place of whatever the row held; a co-occurrence is
    /// taken only by a row that has no binding yet. No field of one binding
    /// fills what another left empty. Four chains (the lane's tests 3a to
    /// 3d) and one more:
    /// - an extension binding with a name, then one with an empty name: the
    ///   later one, no name;
    /// - an extension binding with an empty name, then a co-occurrence with
    ///   a name: the extension's, no name;
    /// - two co-occurrences, the first with an empty name: the first, no
    ///   name;
    /// - a co-occurrence, then an extension binding with an empty name: the
    ///   extension's, no name;
    /// - an extension binding, then a co-occurrence, then an extension
    ///   binding with an empty symbol: the last extension's.
    #[test]
    fn a_row_holds_one_binding_whole_however_many_the_chain_makes() {
        use OnchainInfoBinding::{
            IssuanceCooccurrence as Cooccurrence, XudtExtension as Extension,
        };
        let cases: [(&str, Vec<ChainTokenMetadata>, usize); 5] = [
            (
                "an extension binding with a name, then one with an empty name",
                vec![
                    chain(Some("First Name"), Some("FST"), 8, Extension),
                    chain(None, Some("SND"), 6, Extension),
                ],
                1,
            ),
            (
                "an extension binding with an empty name, then a co-occurrence with a name",
                vec![
                    chain(None, Some("EXT"), 8, Extension),
                    chain(Some("Cooc Name"), Some("COOC"), 6, Cooccurrence),
                ],
                0,
            ),
            (
                "two co-occurrences with different infos",
                vec![
                    chain(None, Some("ONE"), 8, Cooccurrence),
                    chain(Some("Two Name"), Some("TWO"), 6, Cooccurrence),
                ],
                0,
            ),
            (
                "a co-occurrence, then an extension binding",
                vec![
                    chain(Some("Cooc Name"), Some("COOC"), 8, Cooccurrence),
                    chain(None, Some("EXT"), 6, Extension),
                ],
                1,
            ),
            (
                "an extension binding, a co-occurrence, an extension binding",
                vec![
                    chain(Some("First Name"), Some("FST"), 8, Extension),
                    chain(Some("Cooc Name"), Some("COOC"), 6, Cooccurrence),
                    chain(Some("Last Name"), None, 2, Extension),
                ],
                2,
            ),
        ];
        let mut wrong = Vec::new();
        for (name, bindings, kept) in &cases {
            let mut row = unnamed_row();
            for binding in bindings {
                row.merge_chain_metadata(binding);
                // a stored row is its binding's and the chain's, at every step
                assert!(!row.chain_metadata_conflict(), "{name}: {row:?}");
                assert_eq!(
                    row.checked_metadata_source().unwrap(),
                    Some(TokenMetadataSource::Chain),
                    "{name}"
                );
            }
            if held(&row) != whole(&bindings[*kept]) {
                wrong.push(format!(
                    "{name}: the row holds {:?}, not binding {kept} whole, {:?}",
                    held(&row),
                    whole(&bindings[*kept])
                ));
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// Label import after a chain observation: the label writes the fields
    /// and the source, the bound chain values stay.
    #[test]
    fn a_label_applied_after_the_chain_keeps_the_chain_values() {
        let mut row = unnamed_row();
        let observed = chain(
            Some("RGB++"),
            Some("RGB++"),
            18,
            OnchainInfoBinding::IssuanceCooccurrence,
        );
        row.merge_chain_metadata(&observed);
        row.apply_label("RGB++_Jump".to_string(), "RGB++_Jump".to_string(), 18);
        assert_eq!(row.metadata_source, Some(TokenMetadataSource::Label));
        assert_eq!(row.chain_metadata, Some(observed));
        assert!(row.chain_metadata_conflict());
    }

    /// A stored row whose fields and source disagree is corrupt: an error
    /// naming what is wrong, never a guessed source.
    #[test]
    fn a_source_that_disagrees_with_the_fields_is_an_error() {
        let mut fields_without_source = unnamed_row();
        fields_without_source.symbol = Some("X".to_string());
        let error = fields_without_source
            .checked_metadata_source()
            .unwrap_err()
            .to_string();
        assert!(error.contains("no metadata source"), "{error}");

        let mut source_without_fields = unnamed_row();
        source_without_fields.metadata_source = Some(TokenMetadataSource::Chain);
        let error = source_without_fields
            .checked_metadata_source()
            .unwrap_err()
            .to_string();
        assert!(error.contains("no name, symbol or decimals"), "{error}");
    }

    /// Provenance lives on the token row in the domain store; the
    /// append-only store has no token CF and refuses the row.
    #[test]
    fn token_provenance_is_domain_state_never_append_only() {
        use crate::store::{APPEND_CFS, CF_TOKENS, DOMAIN_CFS};
        assert!(DOMAIN_CFS.contains(&CF_TOKENS));
        assert!(!APPEND_CFS.contains(&CF_TOKENS));
        assert!(!crate::store::is_append_only_cf_name(CF_TOKENS));
        let dir = tempfile::TempDir::new().unwrap();
        let append = crate::CkbadgerStore::open_append_only(dir.path()).unwrap();
        assert!(!append.has_cf(CF_TOKENS));
        // The append-only store refuses a domain CF outright (it panics
        // naming the CF), so the row can never land there.
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            append.put_token_direct(&[0xec; 32], &labelled_rgbpp_jump())
        }));
        assert!(matches!(refused, Err(_) | Ok(Err(_))), "{refused:?}");
    }

    /// The new fields survive the store's codec.
    #[test]
    fn token_info_with_provenance_round_trips_through_the_store() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = crate::CkbadgerStore::open_domain(dir.path()).unwrap();
        let mut row = labelled_rgbpp_jump();
        row.merge_chain_metadata(&chain(
            Some("RGB++"),
            Some("RGB++"),
            18,
            OnchainInfoBinding::IssuanceCooccurrence,
        ));
        store.put_token_direct(&[0xec; 32], &row).unwrap();
        assert_eq!(store.get_token(&[0xec; 32]).unwrap(), Some(row));
    }
}
