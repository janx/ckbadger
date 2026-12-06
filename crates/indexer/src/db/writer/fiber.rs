//! Fiber channel writer (live sync): applies each transaction's Fiber shape to
//! `CF_FIBER_CHANNELS`, `CF_FIBER_CHANNEL_BY_COMMITMENT` and
//! `CF_ADDR_FIBER_CHANNELS` (domain store).
//!
//! The channel state machine is [`super::fiber_tx::apply_fiber_tx`], the one
//! the bulk reducer runs too; this module only adapts the store batch to it.
//! The transaction's shape comes from its own cells (the same `TxView` the
//! activity builder reads), never from the activity actions: actions describe
//! the shape, tracking is the writer's.

use anyhow::Result;

use ckbadger_store::batch::StoreBatch;
use ckbadger_store::types::FiberChannel;

use super::activities::TxView;
use super::fiber_tx::{apply_fiber_tx, FiberChannelStore, FiberOutPoint, FiberTxShape};
use crate::parser::registry::Network;

/// Apply one live transaction's Fiber transitions to `batch`, read through
/// the batch's own writes (several transactions of one live batch build on
/// each other). A transaction with no Fiber-lock cell costs one scan of its
/// lock code hashes.
pub(crate) fn apply_fiber_tx_view(
    batch: &mut StoreBatch<'_>,
    network: Network,
    tx: &TxView<'_>,
) -> Result<()> {
    let Some(shape) = FiberTxShape::from_tx_view(network, tx)? else {
        return Ok(());
    };
    apply_fiber_tx(
        &mut BatchChannels(batch),
        tx.block_number,
        tx.timestamp,
        &shape,
    )
}

/// The live store batch as the applier's channel store.
struct BatchChannels<'b, 's>(&'b mut StoreBatch<'s>);

impl FiberChannelStore for BatchChannels<'_, '_> {
    fn channel(&mut self, channel_id: &[u8]) -> Result<Option<FiberChannel>> {
        self.0.get_fiber_channel(channel_id)
    }

    fn put_channel(&mut self, channel_id: &[u8], channel: FiberChannel) {
        self.0.put_fiber_channel(channel_id, &channel);
    }

    fn commitment_channel(&mut self, commitment: &FiberOutPoint) -> Result<Option<Vec<u8>>> {
        self.0
            .get_fiber_channel_id_by_commitment(&commitment.tx_hash, commitment.index)
    }

    fn put_commitment_channel(&mut self, commitment: &FiberOutPoint, channel_id: &[u8]) {
        self.0
            .put_fiber_channel_by_commitment(&commitment.tx_hash, commitment.index, channel_id);
    }

    fn index_participants(&mut self, channel_id: &[u8], participants: &[Vec<u8>]) {
        for participant in participants {
            self.0.put_addr_fiber_channel(participant, channel_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::writer::activities::{InputCellView, OutputCellView};
    use crate::parser::fiber::{
        COMMITMENT_LOCK_CODE_HASH_MAINNET, FUNDING_LOCK_CODE_HASH_MAINNET,
        FUNDING_LOCK_CODE_HASH_TESTNET,
    };
    use crate::rpc::parse_hex_to_bytes;
    use ckbadger_store::keys;
    use ckbadger_store::types::FiberChannelState;
    use ckbadger_store::CkbadgerStore;
    use tempfile::TempDir;

    // ── Owned transactions, viewed as the live activity pass sees them ──

    /// One cell. A party's cell names its lock script hash directly (as the
    /// detector fixtures do); a Fiber cell's is computed from its lock.
    #[derive(Clone)]
    struct Cell {
        out_point: ([u8; 32], u32),
        capacity: i64,
        lock_code_hash: Vec<u8>,
        lock_args: Vec<u8>,
        lock_script_hash: Vec<u8>,
        /// `(code hash, type script hash)`.
        type_script: Option<(Vec<u8>, Vec<u8>)>,
        data: Vec<u8>,
    }

    fn party(lock_hash: &[u8], capacity: i64) -> Cell {
        Cell {
            out_point: ([0x77; 32], 0),
            capacity,
            lock_code_hash: vec![0x11; 32],
            lock_args: vec![0x22; 20],
            lock_script_hash: lock_hash.to_vec(),
            type_script: None,
            data: Vec::new(),
        }
    }

    fn fiber(code_hash: &str, args: &[u8], capacity: i64) -> Cell {
        let code_hash = parse_hex_to_bytes(code_hash);
        let lock_script_hash =
            crate::parser::script::ScriptParser::compute_script_hash_raw(&code_hash, 1, args);
        Cell {
            out_point: ([0; 32], 0),
            capacity,
            lock_code_hash: code_hash,
            lock_args: args.to_vec(),
            lock_script_hash,
            type_script: None,
            data: Vec::new(),
        }
    }

    fn funding(args: &[u8], capacity: i64) -> Cell {
        fiber(FUNDING_LOCK_CODE_HASH_MAINNET, args, capacity)
    }

    fn commitment(args: &[u8], capacity: i64) -> Cell {
        fiber(COMMITMENT_LOCK_CODE_HASH_MAINNET, args, capacity)
    }

    /// The cell an earlier transaction created at `tx:index`, as an input.
    fn spent(mut cell: Cell, tx: [u8; 32], index: u32) -> Cell {
        cell.out_point = (tx, index);
        cell
    }

    struct Tx {
        hash: [u8; 32],
        block_number: i64,
        timestamp: i64,
        inputs: Vec<Cell>,
        outputs: Vec<Cell>,
    }

    fn tx(hash: [u8; 32], block_number: i64, inputs: Vec<Cell>, outputs: Vec<Cell>) -> Tx {
        Tx {
            hash,
            block_number,
            timestamp: 1_700_000_000 + block_number,
            inputs,
            outputs,
        }
    }

    impl Tx {
        fn view(&self) -> TxView<'_> {
            TxView {
                unread_item_type_scripts: Vec::new(),
                rereads: Vec::new(),
                tx_hash: &self.hash,
                block_hash: &[0xBB; 32],
                tx_index: 1,
                block_number: self.block_number,
                timestamp: self.timestamp,
                is_cellbase: false,
                dotbit_action: None,
                inputs: self
                    .inputs
                    .iter()
                    .map(|c| InputCellView {
                        previous_tx_hash: &c.out_point.0,
                        previous_output_index: c.out_point.1,
                        lock_script_hash: &c.lock_script_hash,
                        lock_code_hash: &c.lock_code_hash,
                        lock_hash_type: 1,
                        lock_args: &c.lock_args,
                        capacity: c.capacity,
                        occupied_capacity: 61_00000000,
                        type_code_hash: c.type_script.as_ref().map(|(code, _)| code.as_slice()),
                        type_hash_type: c.type_script.as_ref().map(|_| 1),
                        type_script_hash: c.type_script.as_ref().map(|(_, hash)| hash.as_slice()),
                        type_args: None,
                        udt_amount: None,
                        item_id: None,
                        dotcell: None,
                        data_size: c.data.len() as i32,
                        data: &c.data,
                        is_dao_withdraw_request: false,
                        dao_compensation: None,
                    })
                    .collect(),
                outputs: self
                    .outputs
                    .iter()
                    .map(|c| OutputCellView {
                        capacity: c.capacity,
                        lock_code_hash: &c.lock_code_hash,
                        lock_hash_type: 1,
                        lock_args: &c.lock_args,
                        lock_script_hash: &c.lock_script_hash,
                        type_code_hash: c.type_script.as_ref().map(|(code, _)| code.as_slice()),
                        type_hash_type: c.type_script.as_ref().map(|_| 1),
                        type_args: None,
                        type_script_hash: c.type_script.as_ref().map(|(_, hash)| hash.as_slice()),
                        data_hash: &[],
                        data_size: c.data.len() as i32,
                        data: &c.data,
                        item: None,
                    })
                    .collect(),
            }
        }
    }

    /// Each transaction in its own committed batch, on mainnet.
    fn apply_each(store: &CkbadgerStore, txs: &[Tx]) -> Result<()> {
        for tx in txs {
            let mut batch = StoreBatch::new(store);
            apply_fiber_tx_view(&mut batch, Network::Mainnet, &tx.view())?;
            batch.commit()?;
        }
        Ok(())
    }

    /// All transactions in ONE uncommitted batch, on mainnet.
    fn apply_in_one_batch(store: &CkbadgerStore, txs: &[Tx]) -> Result<()> {
        let mut batch = StoreBatch::new(store);
        for tx in txs {
            apply_fiber_tx_view(&mut batch, Network::Mainnet, &tx.view())?;
        }
        batch.commit()
    }

    /// The open of channel `funding_tx:0`: `party` funds it.
    fn open(funding_tx: [u8; 32], block_number: i64, party_hash: &[u8], args: &[u8]) -> Tx {
        tx(
            funding_tx,
            block_number,
            vec![party(party_hash, 1000_00000000)],
            vec![funding(args, 500_00000000), party(party_hash, 499_00000000)],
        )
    }

    /// 57-byte commitment args (head + settlement hash + flag 0x01).
    fn commitment_args57(delay: u64, version: u64, settlement: u8) -> Vec<u8> {
        let mut args = vec![0xDD; 20];
        args.extend_from_slice(&delay.to_le_bytes());
        args.extend_from_slice(&version.to_be_bytes());
        args.extend_from_slice(&[settlement; 20]);
        args.push(0x01);
        args
    }

    /// 36-byte (daric) commitment args.
    fn commitment_args36(delay: u64, version: u64) -> Vec<u8> {
        let mut args = vec![0xDD; 20];
        args.extend_from_slice(&delay.to_le_bytes());
        args.extend_from_slice(&version.to_be_bytes());
        args
    }

    fn open_store() -> (TempDir, CkbadgerStore) {
        let dir = TempDir::new().unwrap();
        let store = CkbadgerStore::open_domain(dir.path()).unwrap();
        (dir, store)
    }

    fn tracked_by(store: &CkbadgerStore, tx: [u8; 32], index: u32) -> Option<Vec<u8>> {
        store
            .get_fiber_channel_id_by_commitment(&tx, index)
            .unwrap()
    }

    #[test]
    fn test_channel_open_creates_channel() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        apply_each(
            &store,
            &[open(
                funding_tx_hash,
                5000,
                &participant,
                &funding_lock_args,
            )],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::Open);
        assert_eq!(channel.capacity, 500_00000000);
        assert_eq!(channel.funding_tx_hash, funding_tx_hash.to_vec());
        assert_eq!(channel.funding_output_index, 0);
        assert_eq!(channel.open_block, 5000);
        assert_eq!(channel.funding_lock_args, funding_lock_args.to_vec());
        assert!(channel.participants.contains(&participant.to_vec()));

        // Verify addr_fiber_channel index
        let addr_channels = store.list_addr_fiber_channels(&participant, 10).unwrap();
        assert_eq!(addr_channels.len(), 1);
        assert_eq!(addr_channels[0].0, channel_id);
    }

    #[test]
    fn test_channel_close_updates_state() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        apply_each(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &funding_lock_args),
                tx(
                    [0x41; 32],
                    5001,
                    vec![spent(
                        funding(&funding_lock_args, 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![party(&participant, 499_99999000)],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(channel.close_tx_hash, Some(vec![0x41; 32]));
        assert_eq!(channel.close_block, Some(5001));
    }

    #[test]
    fn test_channel_open_and_close_in_same_uncommitted_batch() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        apply_in_one_batch(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &funding_lock_args),
                tx(
                    [0x41; 32],
                    5016,
                    vec![spent(
                        funding(&funding_lock_args, 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![party(&participant, 499_99999000)],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(channel.open_block, 5000);
        assert_eq!(channel.close_block, Some(5016));
        assert_eq!(channel.close_tx_hash, Some(vec![0x41; 32]));
    }

    /// The whole force-close lifecycle in one batch, read through the batch.
    /// Plan D1: a spent commitment cell keeps its index row (old: the
    /// rotation deleted the args-hash row of v1).
    #[test]
    fn test_force_close_revocation_and_settlement_in_same_uncommitted_batch() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];
        let commitment_args_v1 = commitment_args57(100, 1, 0xE1);
        let commitment_args_v2 = commitment_args57(100, 2, 0xE2);

        apply_in_one_batch(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &funding_lock_args),
                tx(
                    [0x42; 32],
                    5001,
                    vec![spent(
                        funding(&funding_lock_args, 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![commitment(&commitment_args_v1, 499_99999000)],
                ),
                tx(
                    [0x44; 32],
                    5002,
                    vec![
                        spent(commitment(&commitment_args_v1, 499_99999000), [0x42; 32], 0),
                        party(&participant, 10_00000000),
                    ],
                    vec![commitment(&commitment_args_v2, 499_99999000)],
                ),
                tx(
                    [0x46; 32],
                    5003,
                    vec![spent(
                        commitment(&commitment_args_v2, 499_99999000),
                        [0x44; 32],
                        0,
                    )],
                    vec![party(&participant, 499_99998000)],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::Settled);
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x44; 32]));
        assert_eq!(channel.settlement_tx_hash, Some(vec![0x46; 32]));

        for commitment_tx in [[0x42; 32], [0x44; 32]] {
            assert_eq!(
                tracked_by(&store, commitment_tx, 0),
                Some(channel_id.clone())
            );
        }
    }

    #[test]
    fn test_reused_funding_args_closes_channel_by_outpoint() {
        let (_dir, store) = open_store();
        let first_funding_tx_hash = [0x10; 32];
        let second_funding_tx_hash = [0x11; 32];
        let reused_funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];

        apply_each(
            &store,
            &[
                open(
                    first_funding_tx_hash,
                    5000,
                    &participant,
                    &reused_funding_lock_args,
                ),
                open(
                    second_funding_tx_hash,
                    5001,
                    &participant,
                    &reused_funding_lock_args,
                ),
                tx(
                    [0x41; 32],
                    5002,
                    vec![spent(
                        funding(&reused_funding_lock_args, 500_00000000),
                        first_funding_tx_hash,
                        0,
                    )],
                    vec![party(&participant, 499_99999000)],
                ),
            ],
        )
        .unwrap();

        let first_channel_id = keys::encode_fiber_channel_id(&first_funding_tx_hash, 0);
        let second_channel_id = keys::encode_fiber_channel_id(&second_funding_tx_hash, 0);
        assert_eq!(
            store
                .get_fiber_channel(&first_channel_id)
                .unwrap()
                .unwrap()
                .state,
            FiberChannelState::CooperativelyClosed
        );
        assert_eq!(
            store
                .get_fiber_channel(&second_channel_id)
                .unwrap()
                .unwrap()
                .state,
            FiberChannelState::Open
        );
    }

    /// The commitment index is keyed by the commitment cell's out point (old:
    /// `blake2b(args)`).
    #[test]
    fn test_force_close_updates_state_and_adds_commitment() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];
        let commitment_args = commitment_args57(100, 1, 0xEE);

        apply_each(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &funding_lock_args),
                tx(
                    [0x42; 32],
                    5002,
                    vec![spent(
                        funding(&funding_lock_args, 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![commitment(&commitment_args, 499_99999000)],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.close_tx_hash, Some(vec![0x42; 32]));
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x42; 32]));

        // Verify commitment index
        assert_eq!(tracked_by(&store, [0x42; 32], 0), Some(channel_id));
    }

    /// The writer reads each cell's role itself (the parser's role function),
    /// so a funding cell spent into a commitment-lock output whose 40-byte
    /// args fit no deployed layout is a cooperative close tracking nothing.
    /// Replaces `test_force_close_with_args_the_arbiter_rejects_is_a_detector_bug`
    /// (old: the writer re-read the detector's metadata and failed "fits no
    /// commitment-lock layout"; there is no metadata to disagree with now).
    #[test]
    fn test_funding_spent_into_args_no_commitment_lock_accepts_is_a_cooperative_close() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let participant = [0xAA; 32];
        let mut commitment_args = commitment_args36(100, 1);
        commitment_args.extend_from_slice(&[0xEE; 4]);
        assert_eq!(commitment_args.len(), 40);

        apply_each(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &[0xCC; 20]),
                tx(
                    [0x42; 32],
                    5002,
                    vec![spent(
                        funding(&[0xCC; 20], 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![commitment(&commitment_args, 499_99999000)],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::CooperativelyClosed);
        assert_eq!(channel.commitment_tx_hash, None);
        assert_eq!(tracked_by(&store, [0x42; 32], 0), None);
    }

    #[test]
    fn test_settlement_updates_state() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];
        let commitment_args = commitment_args57(100, 1, 0xEE);

        apply_each(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &funding_lock_args),
                tx(
                    [0x42; 32],
                    5002,
                    vec![spent(
                        funding(&funding_lock_args, 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![commitment(&commitment_args, 499_99999000)],
                ),
                tx(
                    [0x43; 32],
                    5003,
                    vec![spent(
                        commitment(&commitment_args, 499_99999000),
                        [0x42; 32],
                        0,
                    )],
                    vec![party(&participant, 499_99998000)],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::Settled);
        assert_eq!(channel.settlement_tx_hash, Some(vec![0x43; 32]));
        assert_eq!(channel.settlement_block, Some(5003));
    }

    // ═══════════════════════════════════════════════════════════════════
    // Real captured chain vectors (fetched from local mainnet/testnet CKB
    // nodes on 2026-08-03; hermetic constants, no network in tests).
    // ═══════════════════════════════════════════════════════════════════

    /// Bug 1 red test (audit B2): the funding output's UDT identity must be
    /// persisted on the channel row. Vector: testnet USDI-funded open tx
    /// 0x4d49307f… (block 20565583), funding output USDI type script hash
    /// 0x07ac97b5…, amount 1_000_000_050.
    #[test]
    fn test_channel_open_persists_udt_fields_from_metadata() {
        let (_dir, store) = open_store();

        let funding_tx_hash: [u8; 32] = parse_hex_to_bytes(
            "0x4d49307f8d0572947e53bfbf35b06ce9c56a4affa43eef1a3ded311b67e28e4c",
        )
        .try_into()
        .unwrap();
        let usdi_type_hash = "0x07ac97b5ff3df4b49f59a59f4d80d33d22c1263a57467c512c93b9c29b7a0de3";
        // The open tx's two (non-Fiber) owners, sorted.
        let participant_a = parse_hex_to_bytes(
            "0x82d8b56da3115bcf8e7f4ebb05415e271967d14a2326d285d32bff3290f5b34f",
        );
        let participant_b = parse_hex_to_bytes(
            "0xe121dad700de2ac100e79d7bdbc505e4b63760aed7718c4170f0a46a2afb13cb",
        );

        let mut funding_cell = fiber(
            FUNDING_LOCK_CODE_HASH_TESTNET,
            &parse_hex_to_bytes("0x00510ea5249c2b102ab35607ee04418ae47cb83b"),
            36_000_000_000,
        );
        funding_cell.type_script = Some((
            parse_hex_to_bytes(
                "0xcc9dc33ef234e14bc788c43a4848556a5fb16401a04662fc55db9bb201987037",
            ),
            parse_hex_to_bytes(usdi_type_hash),
        ));
        funding_cell.data = parse_hex_to_bytes("0x32ca9a3b000000000000000000000000");
        let open_tx = tx(
            funding_tx_hash,
            20565583,
            vec![
                party(&participant_b, 9_981_999_999_031),
                party(&participant_a, 10_000_000_000_000),
            ],
            vec![funding_cell, party(&participant_b, 9_963_999_998_062)],
        );
        let mut batch = StoreBatch::new(&store);
        apply_fiber_tx_view(&mut batch, Network::Testnet, &open_tx.view()).unwrap();
        batch.commit().unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.capacity, 36_000_000_000);
        assert_eq!(
            channel.udt_type_hash,
            Some(parse_hex_to_bytes(usdi_type_hash))
        );
        assert_eq!(channel.udt_amount, Some(1_000_000_050u128));
        // Participants are the transaction's non-Fiber owners, sorted.
        assert_eq!(
            channel.participants,
            vec![participant_a.clone(), participant_b.clone()]
        );
        // Both participants must be indexed for address lookup.
        assert_eq!(
            store
                .list_addr_fiber_channels(&participant_a, 10)
                .unwrap()
                .len(),
            1
        );
    }

    /// A funding output without a type script is a pure-CKB channel.
    #[test]
    fn test_channel_open_without_udt_metadata_persists_none() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        apply_each(
            &store,
            &[open(funding_tx_hash, 5000, &[0xAA; 32], &[0xCC; 20])],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.udt_type_hash, None);
        assert_eq!(channel.udt_amount, None);
    }

    /// Bug 3 red test (audit B3): the live force close must persist
    /// delay_epoch and commitment_output_index exactly as the bulk reducer
    /// does. Vector: mainnet force close 0x2bce4f4c… (block 15676315) of
    /// channel 0x18e21924…:0. The bulk-built DB row for this channel carries
    /// delayEpoch 11529216145580097542 (0xA000010000000006, from the 36-byte
    /// commitment args) and the commitment output at index 0.
    #[test]
    fn test_force_close_persists_delay_epoch_and_commitment_output_index() {
        let (_dir, store) = open_store();
        let funding_tx_hash: [u8; 32] = parse_hex_to_bytes(
            "0x18e21924d3590e865473aa6e16be7a1d45c2b990d5519c03b82d371467783789",
        )
        .try_into()
        .unwrap();
        let funding_args = parse_hex_to_bytes("0xac47cad13bef8a2b025abb8726b72bc59d6ffdef");
        let commitment_args = parse_hex_to_bytes(
            "0xac47cad13bef8a2b025abb8726b72bc59d6ffdef06000000000100a00000000000000000",
        );
        let fc_tx_hash: [u8; 32] = parse_hex_to_bytes(
            "0x2bce4f4cdd42a23386325ae204bbebfb94dba267dedbe80569e1553c2fedcc7f",
        )
        .try_into()
        .unwrap();
        let party_a = parse_hex_to_bytes(
            "0x5a76ef0a255f2703c47c697332bc0e8fefdc02ef58a7f874143ba7d79bd31548",
        );
        let party_b = parse_hex_to_bytes(
            "0x724f15b7e78b82b068f69d442a0993b549ef59d2f7a035066a6cc54847396bf6",
        );

        apply_each(
            &store,
            &[
                tx(
                    funding_tx_hash,
                    15676252,
                    vec![
                        party(&party_a, 139_999_998_164),
                        party(&party_b, 143_799_999_649),
                    ],
                    vec![
                        funding(&funding_args, 106_200_000_000),
                        party(&party_a, 39_999_997_543),
                        party(&party_b, 137_599_999_298),
                    ],
                ),
                tx(
                    fc_tx_hash,
                    15676315,
                    vec![spent(
                        funding(&funding_args, 106_200_000_000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![commitment(&commitment_args, 106_199_999_545)],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.close_tx_hash, Some(fc_tx_hash.to_vec()));
        // Bulk parity: same values the bulk reducer wrote for this channel.
        assert_eq!(channel.delay_epoch, Some(11529216145580097542u64));
        assert_eq!(channel.commitment_output_index, Some(0));
        assert_eq!(channel.commitment_tx_hash, Some(fc_tx_hash.to_vec()));
    }

    /// Bug 3: a rotation must move delay_epoch and commitment_output_index to
    /// the NEW commitment output, as bulk does.
    #[test]
    fn test_commitment_revocation_persists_delay_epoch_and_output_index() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];
        let commitment_args_v1 = commitment_args36(100, 1);
        let commitment_args_v2 = commitment_args36(250, 2);

        apply_each(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &funding_lock_args),
                tx(
                    [0x42; 32],
                    5002,
                    vec![spent(
                        funding(&funding_lock_args, 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![commitment(&commitment_args_v1, 499_99999000)],
                ),
                tx(
                    [0x44; 32],
                    5004,
                    vec![
                        spent(commitment(&commitment_args_v1, 499_99999000), [0x42; 32], 0),
                        party(&participant, 10_00000000),
                    ],
                    vec![
                        party(&participant, 9_00000000),
                        commitment(&commitment_args_v2, 499_99999000),
                    ],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        // Rotated to the NEW commitment output's delay epoch and index.
        assert_eq!(channel.delay_epoch, Some(250));
        assert_eq!(channel.commitment_output_index, Some(1));
    }

    /// A funding cell whose channel has no row is an invariant violation —
    /// every funding output opened one — so the live path fails fast, like
    /// the bulk reducer, with the out point and block in context.
    #[test]
    fn test_channel_close_unknown_channel_fails_fast() {
        let (_dir, store) = open_store();
        let error = apply_each(
            &store,
            &[tx(
                [0x41; 32],
                5001,
                vec![spent(funding(&[0xCC; 20], 500_00000000), [0x10; 32], 0)],
                vec![party(&[0xAA; 32], 499_99999000)],
            )],
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("1010101010"),
            "error must name the funding outpoint: {message}"
        );
        assert!(
            message.contains("5001"),
            "error must carry the block number: {message}"
        );
    }

    #[test]
    fn test_force_close_unknown_channel_fails_fast() {
        let (_dir, store) = open_store();
        assert!(apply_each(
            &store,
            &[tx(
                [0x42; 32],
                5002,
                vec![spent(funding(&[0xCC; 20], 500_00000000), [0x12; 32], 0)],
                vec![commitment(&commitment_args36(100, 1), 499_99999000)],
            )],
        )
        .is_err());
    }

    /// Re-sync round B, rule 3 (re-pinned from
    /// `test_settlement_unknown_channel_fails_fast`, which pinned the stop: a
    /// commitment-lock cell no channel tracked is a shape anyone can make, as
    /// a lock does not run when its cell is created): such a cell is an
    /// ordinary cell, and spending it changes no channel.
    #[test]
    fn test_spending_an_untracked_commitment_cell_changes_no_channel() {
        let (_dir, store) = open_store();
        let commitment_args = commitment_args36(100, 1);
        apply_each(
            &store,
            &[tx(
                [0x43; 32],
                5003,
                vec![spent(
                    commitment(&commitment_args, 500_00000000),
                    [0x39; 32],
                    0,
                )],
                vec![party(&[0xAA; 32], 499_99999000)],
            )],
        )
        .unwrap();
        assert!(store
            .list_fiber_channels(10, None, None)
            .unwrap()
            .is_empty());
    }

    /// Re-sync round B, rule 3 (re-pinned from
    /// `test_commitment_revocation_unknown_channel_fails_fast`, which pinned
    /// the stop on the same chain-reachable shape): an untracked commitment
    /// spent into a commitment output is two ordinary cells; nothing is
    /// tracked.
    #[test]
    fn test_an_untracked_commitment_spent_into_a_commitment_tracks_nothing() {
        let (_dir, store) = open_store();
        let old_args = commitment_args36(100, 1);
        let mut new_args = vec![0xEE; 20];
        new_args.extend_from_slice(&100u64.to_le_bytes());
        new_args.extend_from_slice(&2u64.to_be_bytes());
        apply_each(
            &store,
            &[tx(
                [0x44; 32],
                5004,
                vec![spent(commitment(&old_args, 500_00000000), [0x39; 32], 0)],
                vec![commitment(&new_args, 499_99999000)],
            )],
        )
        .unwrap();
        assert!(store
            .list_fiber_channels(10, None, None)
            .unwrap()
            .is_empty());
        assert_eq!(tracked_by(&store, [0x44; 32], 0), None);
    }

    #[test]
    fn test_no_fiber_actions_is_noop() {
        let (_dir, store) = open_store();
        apply_each(
            &store,
            &[tx(
                [0x50; 32],
                6000,
                vec![party(&[0xAA; 32], 100_00000000)],
                vec![party(&[0xBB; 32], 99_00000000)],
            )],
        )
        .unwrap();

        // No channels should exist
        let channels = store.list_fiber_channels(10, None, None).unwrap();
        assert!(channels.is_empty());
    }

    /// A second open of one funding out point cannot happen on chain (a cell
    /// is created once), so it is a hard failure: it means replay or reorg
    /// mishandling.
    #[test]
    fn test_duplicate_channel_open_still_fails_fast() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x13; 32];
        apply_each(
            &store,
            &[open(funding_tx_hash, 5005, &[0xAA; 32], &[0xCC; 20])],
        )
        .unwrap();

        let error = apply_each(
            &store,
            &[open(funding_tx_hash, 5006, &[0xAA; 32], &[0xCC; 20])],
        )
        .unwrap_err();
        assert!(error.to_string().contains("duplicate fiber channel_open"));
    }

    #[test]
    fn test_channel_open_multiple_participants() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let participant_a = [0xAA; 32];
        let participant_b = [0xBB; 32];

        apply_each(
            &store,
            &[tx(
                funding_tx_hash,
                5000,
                vec![
                    party(&participant_a, 300_00000000),
                    party(&participant_b, 300_00000000),
                ],
                vec![funding(&[0xCC; 20], 500_00000000)],
            )],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.participants.len(), 2);

        // Both participants should be indexed
        let a_channels = store.list_addr_fiber_channels(&participant_a, 10).unwrap();
        assert_eq!(a_channels.len(), 1);
        let b_channels = store.list_addr_fiber_channels(&participant_b, 10).unwrap();
        assert_eq!(b_channels.len(), 1);
    }

    /// A rotation tracks the new commitment cell; plan D1: the spent cell
    /// keeps its row (old: the v1 args-hash row was deleted).
    #[test]
    fn test_commitment_revocation_rotates_hash() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];
        let commitment_args_v1 = commitment_args57(100, 1, 0xE1);
        let commitment_args_v2 = commitment_args57(100, 1, 0xE2);

        apply_each(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &funding_lock_args),
                tx(
                    [0x42; 32],
                    5002,
                    vec![spent(
                        funding(&funding_lock_args, 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![commitment(&commitment_args_v1, 499_99999000)],
                ),
            ],
        )
        .unwrap();
        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        assert!(tracked_by(&store, [0x42; 32], 0).is_some());

        apply_each(
            &store,
            &[tx(
                [0x44; 32],
                5004,
                vec![
                    spent(commitment(&commitment_args_v1, 499_99999000), [0x42; 32], 0),
                    party(&participant, 10_00000000),
                ],
                vec![
                    commitment(&commitment_args_v2, 499_99999000),
                    party(&participant, 9_00000000),
                ],
            )],
        )
        .unwrap();

        for commitment_tx in [[0x42; 32], [0x44; 32]] {
            assert_eq!(
                tracked_by(&store, commitment_tx, 0),
                Some(channel_id.clone())
            );
        }

        // Channel state should remain ForceClosed
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::ForceClosed);
        assert_eq!(channel.commitment_tx_hash, Some(vec![0x44; 32]));
    }

    /// Plan D1: every tracked commitment cell keeps its row through the
    /// chain (old: only v3's args-hash row remained).
    #[test]
    fn test_revocation_chain_then_settlement() {
        let (_dir, store) = open_store();
        let funding_tx_hash = [0x10; 32];
        let funding_lock_args = [0xCC; 20];
        let participant = [0xAA; 32];
        let args_v1 = commitment_args57(100, 1, 0xE1);
        let args_v2 = commitment_args57(100, 1, 0xE2);
        let args_v3 = commitment_args57(100, 1, 0xE3);

        let rotate = |hash: [u8; 32], block: i64, from: [u8; 32], old: &[u8], new: &[u8]| {
            tx(
                hash,
                block,
                vec![spent(commitment(old, 499_99999000), from, 0)],
                vec![commitment(new, 499_99999000)],
            )
        };
        apply_each(
            &store,
            &[
                open(funding_tx_hash, 5000, &participant, &funding_lock_args),
                tx(
                    [0x42; 32],
                    5002,
                    vec![spent(
                        funding(&funding_lock_args, 500_00000000),
                        funding_tx_hash,
                        0,
                    )],
                    vec![commitment(&args_v1, 499_99999000)],
                ),
                rotate([0x44; 32], 5004, [0x42; 32], &args_v1, &args_v2),
                rotate([0x45; 32], 5005, [0x44; 32], &args_v2, &args_v3),
                tx(
                    [0x46; 32],
                    5006,
                    vec![spent(commitment(&args_v3, 499_99999000), [0x45; 32], 0)],
                    vec![party(&participant, 499_99998000)],
                ),
            ],
        )
        .unwrap();

        let channel_id = keys::encode_fiber_channel_id(&funding_tx_hash, 0);
        let channel = store.get_fiber_channel(&channel_id).unwrap().unwrap();
        assert_eq!(channel.state, FiberChannelState::Settled);
        assert_eq!(channel.settlement_tx_hash, Some(vec![0x46; 32]));
        assert_eq!(channel.settlement_block, Some(5006));

        for commitment_tx in [[0x42; 32], [0x44; 32], [0x45; 32]] {
            assert_eq!(
                tracked_by(&store, commitment_tx, 0),
                Some(channel_id.clone())
            );
        }
    }
}
