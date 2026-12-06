//! Lane "protocol drift", V, second dispatch: what the API answers of a
//! `.cell` name of data layout 4 and of a first byte with its high bit (store
//! layout 15).
//!
//! The chain is testnet's, rebuilt: seven real testnet transactions of
//! `crates/indexer/src/parser/dotcell_fixtures.rs` (T10 and T11, the incident
//! `up1127consent` and its next edit; T29, a transfer of `v4ctl1128a` between
//! two whole lock hashes; T21, `deedctl1128` from 0x04 to 0x84; T20,
//! `a1.p232lb41` from 0x03 to 0x84; T22 and T19, `v3-first-name` from 0x03 to
//! 0x83 and back, the pair a build that read layout 3 alone froze and read
//! back), each with its real outputs (capacities,
//! locks, types, data) and the real witness at the name cell's output (its
//! records), and with inputs holding the real cells it spends (a creator
//! transaction of block 1 makes each, with the real witness of its creating
//! output). The transactions' hashes are this chain's, not testnet's, so the
//! node database the API reads agrees with them; the other witnesses
//! (signatures) are empty. Three transactions are built by the test, each said
//! where: `neighbour.cell`, a layout 4 name whose owner begins with the 20
//! bytes of `up1127consent`'s owner and differs after them (two locks sharing
//! a 20-byte prefix cannot be built from a chain); `held20.cell`, a layout
//! 3 name owned by that prefix; and a rewrite of `held20.cell`'s first
//! byte alone, 0x03 → 0x83 (no chain has shown one: the classifier's
//! `first_byte_change`). Between them the chain holds a name cell of each
//! first byte the read reads: 0x03, 0x04, 0x83 and 0x84.
//!
//! Every test syncs the chain by the bulk sync and, apart, by the live path,
//! on a testnet store, and asks the API over each.

use crate::api_layout_pins::{hex32, output, Chain, FUND, GENESIS_CELLBASE};
use crate::api_registry_pairs::{app_on_seeded, App, Written};
use crate::api_script_family_rule::genesis_default_lock;
use crate::api_unreadable_protocol_cells::tx_with_witnesses;
use crate::common::*;
use ckbadger_indexer::rpc::{BlockResponseWithCycles, CellOutput, Script, TransactionView};

// ---------------------------------------------------------------------------
// Real testnet bytes, copied from `crates/indexer/src/parser/dotcell_fixtures.rs`
// ---------------------------------------------------------------------------

/// The testnet Cells Account lock and type (`dotcell_fixtures`'s
/// `ACCOUNT_LOCK_CODE_HASH_TESTNET`, `ACCOUNT_TYPE_CODE_HASH_TESTNET`,
/// `NAMESPACE_ARGS_TESTNET`).
const ACCOUNT_LOCK: &str = "0xede6a3d80717c3d7927eea678d095abbe68dbb08ca6fdbbbdd9de906455a4afd";
const ACCOUNT_TYPE: &str = "0xe0706b176678181d982290d93dfcd82098e60cceaa4a87f10f32dcbcc91df1d9";
const NAMESPACE: &str = "0x2510c78057479c9b023fe6e98ce43979e92a1353";
const DEFAULT_LOCK: &str = "0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8";

/// The Default Lock args of the three holders of these transactions, and
/// their lock hashes (blake2b of the molecule script, CKB personalization).
const ARGS_58E6: &str = "0x87a174cb43b161c9d4329fd04e73f28943577220";
const ARGS_9D60: &str = "0xadaec3261a8f17e0c2785990c02a7a3781635514";
const ARGS_AE88: &str = "0xac85e4ebea6f06db76bcbe2bc193eca7a338d750";
const LOCK_58E6: &str = "0x58e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42";
const LOCK_9D60: &str = "0x9d602bfc26415da790c79526703cbbc1e9267cbe4be38f8f98b769ad0a90e1a1";
const LOCK_AE88: &str = "0xae8808dce50b40efd0386440adbd8707dc32504d3db1e1726ebb6e3e743b6c38";
/// The first 20 bytes of [`LOCK_58E6`]: the owner `up1127consent`'s layout 3
/// cell stores.
const PREFIX_58E6: &str = "0x58e6c6f873af57732daae458be3c56c2c847b141";
/// `v3-first-name`'s owner (layout 3): 20 bytes no lock of this chain begins
/// with.
const PREFIX_D502: &str = "0xd5026c2c742a379b0c422271a4e1f59b211a6c31";
/// The holders' testnet addresses (RFC 21 full format, `ckt`). The first is
/// also on chain: `up1127consent`'s owner wrote it as the name's
/// `address.309` record (T10's input 0's creation witness).
const ADDR_58E6: &str =
    "ckt1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqv8596vksa3v8yagv5l6p888u5fgdthygq43tf4k";
const ADDR_9D60: &str =
    "ckt1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdd4mpjvx50zlsvy7zejrqz573hs93429q3pa5x9";
const ADDR_AE88: &str =
    "ckt1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdvshjwh6n0qmdhd09790qe8m985vudw5q9ar4et";

// T10: testnet tx 0x13a8b53a5e38a2fe2fc70c1348eff4cd92fb9532ddd47283f43ba2255788e671, block 23,206,788
// (`dotcell_fixtures::T10_EDIT_INTO_LAYOUT_4`): `up1127consent` rewritten from layout 3 into layout 4 by an `edit_records` (the incident).
const T10_IN0_DATA: &str = "0x03a15b28707237cee42120cce959579a2af24b1a4f5e1f575e373f9b23afe57650ae096547eb6cd8907e7bb4902727882f0ba1e5e591bbea6c0058e6c6f873af57732daae458be3c56c2c847b14158e6c6f873af57732daae458be3c56c2c847b141757031313237636f6e73656e74";
const T10_IN0_CREATION_WITNESS: &str = "0x1401000010000000550000007900000041000000a4fc60163c39ed1dfb66840ee346ec0da6929d8871abd37c7287ba05dbc435345b2fb20c478465088c1c4c050f2cd1a00c3d0b8ba1a5257c5443c3d43fa8812a012000000095bfc81396cfadbd54d39ae7e4c35e364c9f1bda8e0319fd3afc698813626d119700000002000b616464726573732e333039006100636b7431717a646130637230386d38356863386a6c6e6670337a65723778756c656a79777434396b7432727230767468797761613530787773717638353936766b736133763879616776356c36703838387535666764746879677134337466346b2c0100000f70726f66696c652e77656273697465000a0063656c6c756c612e69642c010000";
const T10_OUT0_DATA: &str = "0x0495752a88016c9e17b3f5e854d6609b2cbfb779433aeb07fa045e3fb5ddad1883ae096547eb6cd8907e7bb4902727882f0ba1e5e591bbea6c0058e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc4258e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42757031313237636f6e73656e74";
const T10_WITNESS0: &str = "0x470000001000000010000000200000000c000000656469745f7265636f7264732300000001000f70726f66696c652e77656273697465000a0063656c6c756c612e69642c010000";
// T11: testnet tx 0x602b7b6c302959493f572dab04a5e1d61b699146579f3ca9eca9747201ff9298, block 23,206,802
// (`dotcell_fixtures::T11_EDIT_AFTER_LAYOUT_4`): the next `edit_records` of `up1127consent`; it spends T10's outputs.
const T11_OUT0_DATA: &str = "0x04131bde6dcef6ae34ceb9f00b15575ed8604d788cd086e6b51d79a27f33284ac6ae096547eb6cd8907e7bb4902727882f0ba1e5e591bbea6c0058e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc4258e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42757031313237636f6e73656e74";
const T11_WITNESS0: &str = "0x4f0000001000000010000000200000000c000000656469745f7265636f7264732b00000001000f70726f66696c652e77656273697465001200746573746e65742e63656c6c756c612e69642c010000";
// T29: testnet tx 0x576c54749aa27eb7a96331aac4abffa394d85a79b556a58b722791f8a9709f8a, block 23,206,844
// (`dotcell_fixtures::T29_TRANSFER_04_TO_04`): `v4ctl1128a` (0x04) transferred from LOCK_58E6 to LOCK_AE88, both whole lock hashes.
const T29_IN0_DATA: &str = "0x04bb9a4fa7b410276bd14f09af8afb9c3fb39246174dc7fb7608255351d31967ea4144e782dfaadeeb07625e11e4b6de717893aacb6459eb6c0058e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc4258e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42763463746c3131323861";
const T29_IN0_CREATION_WITNESS: &str = "0xf300000010000000550000007900000041000000902e0cba4194affe2c692d0299f6d0449ddc8e478ba6116754c683ffba9bf4e43ab075c7ea6181858f6cd151a8759f37a7ed9aa7644014ff6c52ede6428074380020000000f411658a1f1253c4840385e32b5d71aaf11cddc79c5042ab1f42170ce76499bb7600000001000b616464726573732e333039006100636b7431717a646130637230386d38356863386a6c6e6670337a65723778756c656a79777434396b7432727230767468797761613530787773717638353936766b736133763879616776356c36703838387535666764746879677134337466346b2c010000";
const T29_OUT0_DATA: &str = "0x04bb9a4fa7b410276bd14f09af8afb9c3fb39246174dc7fb7608255351d31967ea4144e782dfaadeeb07625e11e4b6de717893aacb6459eb6c00ae8808dce50b40efd0386440adbd8707dc32504d3db1e1726ebb6e3e743b6c38ae8808dce50b40efd0386440adbd8707dc32504d3db1e1726ebb6e3e743b6c38763463746c3131323861";
const T29_WITNESS0: &str = "0x9600000010000000100000001c000000080000007472616e736665727600000001000b616464726573732e333039006100636b7431717a646130637230386d38356863386a6c6e6670337a65723778756c656a79777434396b7432727230767468797761613530787773717638353936766b736133763879616776356c36703838387535666764746879677134337466346b2c010000";
// T21: testnet tx 0x68cde236b37158f0bdde9f5e68d45843fd9ee97d3d943fbba7ba34c49638faf5, block 23,213,689
// (`dotcell_fixtures::T21_EDIT_RECORDS_04_TO_84`): an `edit_records` of `deedctl1128` that rewrote its first byte from 0x04 to 0x84.
const T21_IN0_DATA: &str = "0x04f866d3b1bde45cb7faf4d8d904dafa8e9f23e3e825bbcda6bebb8448f98d1e3412d05f59a6a9b025ff7e5116b9057cbcd6b2ae4c100e8f72009d602bfc26415da790c79526703cbbc1e9267cbe4be38f8f98b769ad0a90e1a19d602bfc26415da790c79526703cbbc1e9267cbe4be38f8f98b769ad0a90e1a16465656463746c31313238";
const T21_IN0_CREATION_WITNESS: &str = "0x5200000010000000100000001c000000080000007472616e73666572320000000100046e6f746500240068656c6420627920422076696120646565642c20323032362d31312d32385430323a353800000000";
const T21_OUT0_DATA: &str = "0x84a10ded721ca3b7caeb1fc47dd776c90bfdb4cf2e716e734680243963d41f68e812d05f59a6a9b025ff7e5116b9057cbcd6b2ae4c100e8f72009d602bfc26415da790c79526703cbbc1e9267cbe4be38f8f98b769ad0a90e1a19d602bfc26415da790c79526703cbbc1e9267cbe4be38f8f98b769ad0a90e1a16465656463746c31313238";
const T21_WITNESS0: &str = "0x400000001000000010000000200000000c000000656469745f7265636f7264731c00000001000f70726f66696c652e776562736974650003006f6e652c010000";
// T20: testnet tx 0x9e4ed050bc485de8a1797012c727524bdceffac9c8e56fbe3c635050c866afe5, block 23,217,247
// (`dotcell_fixtures::T20_EDIT_RECORDS_03_TO_84`): an `edit_records` of `a1.p232lb41` that rewrote its first byte from 0x03 to 0x84.
const T20_IN0_DATA: &str = "0x0372ad09e23868d88a8e85519ebeee56f60eda6c5a564e8a369a4c9d8ea29087e2eb3945173ac92a68c3158acfda30d9f19e609015c109786e0058e6c6f873af57732daae458be3c56c2c847b14158e6c6f873af57732daae458be3c56c2c847b14161312e703233326c623431";
const T20_IN0_CREATION_WITNESS: &str =
    "0x1f0000001000000010000000190000000500000072656e6577020000000000";
const T20_OUT0_DATA: &str = "0x84dd490f1d3c6a3cfede49fb9a4c97d6d44a9aa81c0150cf52aaa6eb24cd494379eb3945173ac92a68c3158acfda30d9f19e609015c109786e0058e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc4258e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc4261312e703233326c623431";
const T20_WITNESS0: &str = "0x460000001000000010000000200000000c000000656469745f7265636f7264732200000001000c70726f66696c652e6e616d65000c006f6c642d6d7831346b33397400000000";
// T22: testnet tx 0xc41d31eb7c57ee4d747d7f55b95442908d338e241dfc2021b8f400854f8b3f06, block 23,217,233
// (`dotcell_fixtures::T22_EDIT_RECORDS_BY_MANAGER_03_TO_83`): `v3-first-name`'s `edit_records` by its manager that rewrote its first byte from 0x03 to 0x83 (frozen at block 23,217,233 by the build that read layout 3 alone).
const T22_IN0_DATA: &str = "0x03c7e23b487357abed7fb0b9326e2d854ff7dfe01a2e737b9a4055a3b03b0310c4450cd7845400e8b017d95c4e5e4bf1f2afa58b026731646e00d5026c2c742a379b0c422271a4e1f59b211a6c3158e6c6f873af57732daae458be3c56c2c847b14176332d66697273742d6e616d65";
const T22_IN0_CREATION_WITNESS: &str = "0xf20000001000000010000000200000000c000000656469745f6d616e61676572ce00000003000b616464726573732e333039006100636b7431717a646130637230386d38356863386a6c6e6670337a65723778756c656a79777434396b7432727230767468797761613530787773717638353936766b736133763879616776356c36703838387535666764746879677134337466346b2c0100000f70726f66696c652e77656273697465000a0063656c6c756c612e69642c0100001070726f66696c652e6c6f636174696f6e001f00506f72746f2c20636865636b656420323032362d30392d31315430323a353500000000";
const T22_OUT0_DATA: &str = "0x83cbb4dbd8e6af4030ec10d537209551860657e59a188df7e20a23b18e747cd9c0450cd7845400e8b017d95c4e5e4bf1f2afa58b026731646e00d5026c2c742a379b0c422271a4e1f59b211a6c3158e6c6f873af57732daae458be3c56c2c847b14176332d66697273742d6e616d65";
const T22_WITNESS0: &str = "0x120100001000000010000000200000000c000000656469745f7265636f726473ee00000004000b616464726573732e333039006100636b7431717a646130637230386d38356863386a6c6e6670337a65723778756c656a79777434396b7432727230767468797761613530787773717638353936766b736133763879616776356c36703838387535666764746879677134337466346b2c0100000f70726f66696c652e77656273697465000a0063656c6c756c612e69642c0100001070726f66696c652e6c6f636174696f6e001f00506f72746f2c20636865636b656420323032362d30392d31315430323a3535000000000c70726f66696c652e6e616d65000c006f6c642d6d78313468627a6d00000000";
// T19: testnet tx 0x6128f9db6f3632fdb1cf6466afd7a7dae597c02056fd9d29a1d761f0bf6b9e4e, block 23,217,236
// (`dotcell_fixtures::T19_RENEW_83_TO_03`): the renew of `v3-first-name` that rewrote its first byte from 0x83 to 0x03 (read back at 23,217,236 by that build); it spends T22's outputs.
const T19_OUT0_DATA: &str = "0x03cbb4dbd8e6af4030ec10d537209551860657e59a188df7e20a23b18e747cd9c0450cd7845400e8b017d95c4e5e4bf1f2afa58b02e764457000d5026c2c742a379b0c422271a4e1f59b211a6c3158e6c6f873af57732daae458be3c56c2c847b14176332d66697273742d6e616d65";
const T19_WITNESS0: &str = "0x0b0100001000000010000000190000000500000072656e6577ee00000004000b616464726573732e333039006100636b7431717a646130637230386d38356863386a6c6e6670337a65723778756c656a79777434396b7432727230767468797761613530787773717638353936766b736133763879616776356c36703838387535666764746879677134337466346b2c0100000f70726f66696c652e77656273697465000a0063656c6c756c612e69642c0100001070726f66696c652e6c6f636174696f6e001f00506f72746f2c20636865636b656420323032362d30392d31315430323a3535000000000c70726f66696c652e6e616d65000c006f6c642d6d78313468627a6d00000000";

/// The real transactions (a name's in the order testnet committed them).
const REAL: [Real; 7] = [
    Real {
        source: "0x13a8b53a5e38a2fe2fc70c1348eff4cd92fb9532ddd47283f43ba2255788e671",
        spends: &[
            Spent::Made(
                Cell::Name("0x59682f000", T10_IN0_DATA),
                T10_IN0_CREATION_WITNESS,
            ),
            Spent::Made(Cell::Plain("0x6aa6d5f3c8f", ARGS_58E6), "0x"),
        ],
        outputs: &[
            Cell::Name("0x59682f000", T10_OUT0_DATA),
            Cell::Plain("0x6aa6d5f35ed", ARGS_58E6),
        ],
        witness0: T10_WITNESS0,
    },
    Real {
        source: "0x602b7b6c302959493f572dab04a5e1d61b699146579f3ca9eca9747201ff9298",
        spends: &[Spent::Step(T10, 0), Spent::Step(T10, 1)],
        outputs: &[
            Cell::Name("0x59682f000", T11_OUT0_DATA),
            Cell::Plain("0x6aa6d5f2f3b", ARGS_58E6),
        ],
        witness0: T11_WITNESS0,
    },
    Real {
        source: "0x576c54749aa27eb7a96331aac4abffa394d85a79b556a58b722791f8a9709f8a",
        spends: &[
            Spent::Made(
                Cell::Name("0x625900800", T29_IN0_DATA),
                T29_IN0_CREATION_WITNESS,
            ),
            Spent::Made(Cell::Plain("0x62fbfaf365b", ARGS_58E6), "0x"),
        ],
        outputs: &[
            Cell::Name("0x625900800", T29_OUT0_DATA),
            Cell::Plain("0x2540be400", ARGS_AE88),
            Cell::Plain("0x62d6ba34a47", ARGS_58E6),
        ],
        witness0: T29_WITNESS0,
    },
    Real {
        source: "0x68cde236b37158f0bdde9f5e68d45843fd9ee97d3d943fbba7ba34c49638faf5",
        spends: &[
            Spent::Made(
                Cell::Name("0x625900800", T21_IN0_DATA),
                T21_IN0_CREATION_WITNESS,
            ),
            Spent::Made(Cell::Plain("0xa9802dd56", ARGS_9D60), "0x"),
        ],
        outputs: &[
            Cell::Name("0x625900800", T21_OUT0_DATA),
            Cell::Plain("0xa9802d6c6", ARGS_9D60),
        ],
        witness0: T21_WITNESS0,
    },
    Real {
        source: "0x9e4ed050bc485de8a1797012c727524bdceffac9c8e56fbe3c635050c866afe5",
        spends: &[
            Spent::Made(
                Cell::Name("0x59682f000", T20_IN0_DATA),
                T20_IN0_CREATION_WITNESS,
            ),
            Spent::Made(Cell::Plain("0x4278c24c75a", ARGS_58E6), "0x"),
        ],
        outputs: &[
            Cell::Name("0x59682f000", T20_OUT0_DATA),
            Cell::Plain("0x4278c24c0be", ARGS_58E6),
        ],
        witness0: T20_WITNESS0,
    },
    Real {
        source: "0xc41d31eb7c57ee4d747d7f55b95442908d338e241dfc2021b8f400854f8b3f06",
        spends: &[
            Spent::Made(
                Cell::Name("0x59682f000", T22_IN0_DATA),
                T22_IN0_CREATION_WITNESS,
            ),
            Spent::Made(Cell::Plain("0x49b7f41cc84", ARGS_58E6), "0x"),
        ],
        outputs: &[
            Cell::Name("0x59682f000", T22_OUT0_DATA),
            Cell::Plain("0x49b7f41c47c", ARGS_58E6),
        ],
        witness0: T22_WITNESS0,
    },
    Real {
        source: "0x6128f9db6f3632fdb1cf6466afd7a7dae597c02056fd9d29a1d761f0bf6b9e4e",
        spends: &[Spent::Step(T22, 0), Spent::Step(T22, 1)],
        outputs: &[
            Cell::Name("0x59682f000", T19_OUT0_DATA),
            Cell::Locked(
                "0x73f31cf400",
                "0xd23761b364210735c19c60561d213fb3beae2fd6172743719eff6920e020baac",
                "0x000140911fa94eaef8c1d0eca81b23e1972ecb0548dc",
            ),
            Cell::Plain("0x4278c24c75a", ARGS_58E6),
        ],
        witness0: T19_WITNESS0,
    },
];
/// The indexes of [`REAL`].
const T10: usize = 0;
const T11: usize = 1;
const T29: usize = 2;
const T21: usize = 3;
const T20: usize = 4;
const T22: usize = 5;
const T19: usize = 6;

// ---------------------------------------------------------------------------
// The chain
// ---------------------------------------------------------------------------

/// A cell of a real transaction: a `.cell` name cell under the testnet Cells
/// Account lock and type (its capacity and data), a Default Lock cell with no
/// type (its capacity and args), or a cell under another lock by `type` with
/// no type (its capacity, code hash and args).
#[derive(Clone, Copy)]
enum Cell {
    Name(&'static str, &'static str),
    Plain(&'static str, &'static str),
    Locked(&'static str, &'static str, &'static str),
}

impl Cell {
    fn output(self) -> (CellOutput, String) {
        match self {
            Cell::Name(capacity, data) => (name_output(capacity), data.to_string()),
            Cell::Plain(capacity, args) => (
                CellOutput {
                    capacity: capacity.to_string(),
                    lock: default_lock(args),
                    type_: None,
                },
                "0x".to_string(),
            ),
            Cell::Locked(capacity, code_hash, args) => (
                CellOutput {
                    capacity: capacity.to_string(),
                    lock: Script {
                        code_hash: code_hash.to_string(),
                        hash_type: "type".to_string(),
                        args: args.to_string(),
                    },
                    type_: None,
                },
                "0x".to_string(),
            ),
        }
    }
}

/// What a real transaction spends: a cell the creator transaction of block 1
/// makes, with the witness at its creating output (a name cell's records, the
/// real ones), or an output of an earlier real transaction of the chain.
#[derive(Clone, Copy)]
enum Spent {
    Made(Cell, &'static str),
    Step(usize, u32),
}

/// One real testnet transaction: its hash there (provenance), what it spends,
/// its outputs, and the witness at its output 0 (the name cell's records).
struct Real {
    #[allow(dead_code)]
    source: &'static str,
    spends: &'static [Spent],
    outputs: &'static [Cell],
    witness0: &'static str,
}

/// Transaction tags: the creator of real transaction `k`'s inputs is
/// `MADE + k`, real transaction `k` itself `STEP + k`.
const MADE: u16 = 0x0100;
const STEP: u16 = 0x0200;
const NEIGHBOUR: u16 = 0x0110;
const HELD20: u16 = 0x0111;
const FIRST_BYTE_ONLY: u16 = 0x0300;

/// The lock hash of the testnet Cells Account lock (empty args), which holds
/// every name cell.
const ACCOUNT_LOCK_HASH: &str =
    "0x70428db4f565d1a8c4ea9239558e152693038f6bb151a697f4d03b2230eae5ee";

/// The block of real transaction `k`.
fn step_block(k: usize) -> u64 {
    2 + k as u64
}

/// The block of [`FIRST_BYTE_ONLY`].
const FIRST_BYTE_ONLY_BLOCK: u64 = 2 + REAL.len() as u64;

/// `neighbour.cell`'s owner and manager (built by the test): the 20 bytes of
/// [`PREFIX_58E6`], then twelve bytes no lock of the chain ends with.
fn neighbour_owner() -> String {
    format!("{PREFIX_58E6}{}", "ab".repeat(12))
}

fn bytes(hex_str: &str) -> Vec<u8> {
    hex::decode(hex_str.trim_start_matches("0x")).unwrap()
}

fn default_lock(args: &str) -> Script {
    Script {
        code_hash: DEFAULT_LOCK.to_string(),
        hash_type: "type".to_string(),
        args: args.to_string(),
    }
}

fn name_output(capacity: &str) -> CellOutput {
    CellOutput {
        capacity: capacity.to_string(),
        lock: Script {
            code_hash: ACCOUNT_LOCK.to_string(),
            hash_type: "type".to_string(),
            args: "0x".to_string(),
        },
        type_: Some(Script {
            code_hash: ACCOUNT_TYPE.to_string(),
            hash_type: "type".to_string(),
            args: NAMESPACE.to_string(),
        }),
    }
}

/// `neighbour.cell` (built by the test): `up1127consent`'s layout 4 cell
/// (T10's output 0) with its owner and manager `[58..122)` replaced by
/// [`neighbour_owner`] and its label by `neighbour`; its records are T10's.
fn neighbour_data() -> String {
    let mut data = bytes(T10_OUT0_DATA);
    let owner = bytes(&neighbour_owner());
    data.truncate(58);
    data.extend_from_slice(&owner);
    data.extend_from_slice(&owner);
    data.extend_from_slice(b"neighbour");
    format!("0x{}", hex::encode(data))
}

/// `held20.cell` (built by the test): `up1127consent`'s layout 3 cell
/// (T10's input 0, owner and manager [`PREFIX_58E6`]) with the first byte
/// `first_byte` and the label `held20`; its records are that cell's.
fn held20_data(first_byte: u8) -> String {
    let mut data = bytes(T10_IN0_DATA);
    data[0] = first_byte;
    data.truncate(98);
    data.extend_from_slice(b"held20");
    format!("0x{}", hex::encode(data))
}

fn shannons(capacity: &str) -> u64 {
    u64::from_str_radix(capacity.trim_start_matches("0x"), 16).unwrap()
}

/// A transaction funded by the genesis cell `funding` (owner `0x20 +
/// funding`), creating `outputs` with `witnesses` at their indexes and the
/// change, less one CKB of fee, back to the funder.
fn funded(
    c: &mut Chain,
    tag: u16,
    funding: u32,
    mut outputs: Vec<(CellOutput, String)>,
    mut witnesses: Vec<String>,
) -> TransactionView {
    let spent: u64 = outputs
        .iter()
        .map(|(cell, _)| shannons(&cell.capacity))
        .sum();
    let change = FUND * 100_000_000 - spent - 100_000_000;
    outputs.push((
        output(0, crate::api_layout_pins::lock(0x20 + funding as u8), None),
        "0x".to_string(),
    ));
    outputs.last_mut().unwrap().0.capacity = format!("0x{change:x}");
    witnesses.resize(outputs.len(), "0x".to_string());
    let inputs = vec![c.input(GENESIS_CELLBASE, funding)];
    tx_with_witnesses(c, tag, inputs, outputs, witnesses)
}

/// The chain (the module's header): block 0 funds eight holders; block 1
/// makes the real transactions' inputs, `neighbour.cell` and
/// `held20.cell`; blocks 2 … hold the real transactions in [`REAL`]'s
/// order, one a block; the last rewrites `held20.cell`'s first byte alone.
fn chain() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let mut blocks = vec![c.block(0, 0, vec![])];
    let mut made = Vec::new();
    let mut funding = 0u32;
    for (k, real) in REAL.iter().enumerate() {
        let cells: Vec<(Cell, &str)> = real
            .spends
            .iter()
            .filter_map(|spent| match spent {
                Spent::Made(cell, witness) => Some((*cell, *witness)),
                Spent::Step(..) => None,
            })
            .collect();
        if cells.is_empty() {
            continue;
        }
        made.push(funded(
            &mut c,
            MADE + k as u16,
            funding,
            cells.iter().map(|(cell, _)| cell.output()).collect(),
            cells
                .iter()
                .map(|(_, witness)| witness.to_string())
                .collect(),
        ));
        funding += 1;
    }
    made.push(funded(
        &mut c,
        NEIGHBOUR,
        funding,
        vec![(name_output("0x59682f000"), neighbour_data())],
        vec![T10_WITNESS0.to_string()],
    ));
    funding += 1;
    made.push(funded(
        &mut c,
        HELD20,
        funding,
        vec![(name_output("0x59682f000"), held20_data(0x03))],
        vec![T10_IN0_CREATION_WITNESS.to_string()],
    ));
    funding += 1;
    blocks.push(c.block(1, 0, made));
    for (k, real) in REAL.iter().enumerate() {
        let mut made_index = 0u32;
        let inputs = real
            .spends
            .iter()
            .map(|spent| match spent {
                Spent::Made(..) => {
                    made_index += 1;
                    c.input(MADE + k as u16, made_index - 1)
                }
                Spent::Step(step, index) => c.input(STEP + *step as u16, *index),
            })
            .collect::<Vec<_>>();
        let outputs: Vec<_> = real.outputs.iter().map(|cell| cell.output()).collect();
        let mut witnesses = vec!["0x".to_string(); outputs.len().max(inputs.len())];
        witnesses[0] = real.witness0.to_string();
        let tx = tx_with_witnesses(&mut c, STEP + k as u16, inputs, outputs, witnesses);
        blocks.push(c.block(step_block(k), 0, vec![tx]));
    }
    // The first byte alone, 0x03 → 0x83 (built by the test): the same
    // cell, its records the same, funded by the next genesis cell.
    let change = FUND * 100_000_000 - 100_000_000;
    let mut change_cell = output(0, crate::api_layout_pins::lock(0x20 + funding as u8), None);
    change_cell.capacity = format!("0x{change:x}");
    let inputs = vec![c.input(HELD20, 0), c.input(GENESIS_CELLBASE, funding)];
    let tx = tx_with_witnesses(
        &mut c,
        FIRST_BYTE_ONLY,
        inputs,
        vec![
            (name_output("0x59682f000"), held20_data(0x83)),
            (change_cell, "0x".to_string()),
        ],
        vec![T10_IN0_CREATION_WITNESS.to_string(), "0x".to_string()],
    );
    blocks.push(c.block(FIRST_BYTE_ONLY_BLOCK, 0, vec![tx]));
    (c, blocks)
}

/// The chain, or its first `blocks` blocks, synced by `written` on a testnet
/// store, and the API over it. The default lock's Type ID is bound to its
/// binary, as the genesis code cell a real chain deploys binds it (lane X's
/// seed, `genesis_default_lock`).
async fn app(written: Written, blocks: Option<usize>) -> App {
    let (c, mut chain_blocks) = chain();
    if let Some(blocks) = blocks {
        chain_blocks.truncate(blocks);
    }
    app_on_seeded("testnet", written, (c, chain_blocks), &genesis_default_lock).await
}

/// The chain synced by each path.
async fn apps() -> Vec<(Written, App)> {
    let mut apps = Vec::new();
    for written in [Written::Bulk, Written::Live] {
        apps.push((written, app(written, None).await));
    }
    apps
}

/// `path`'s answer, refused unless 200.
async fn answer(app: &App, written: Written, path: &str) -> serde_json::Value {
    let (status, json) = get_json(&app.app, path).await;
    assert_eq!(status, StatusCode::OK, "{written:?}: {path}: {json}");
    json
}

fn item(name: &str) -> String {
    format!("/assets/identities/dotcell/items/{name}.cell")
}

fn tx_of(app: &App, tag: u16) -> String {
    hex32(app.chain.tx_hash(tag))
}

/// Every string value in `json`, keys aside.
fn string_values(json: &serde_json::Value, out: &mut Vec<String>) {
    match json {
        serde_json::Value::String(value) => out.push(value.clone()),
        serde_json::Value::Array(values) => values.iter().for_each(|v| string_values(v, out)),
        serde_json::Value::Object(map) => map.values().for_each(|v| string_values(v, out)),
        _ => {}
    }
}

/// A party as an answer gives it: `(hashPrefix, lockHash, address)`.
type Party = (String, serde_json::Value, serde_json::Value);

fn party(json: &serde_json::Value) -> Party {
    (
        json["hashPrefix"].as_str().unwrap().to_string(),
        json["lockHash"].clone(),
        json["address"].clone(),
    )
}

fn whole(lock: &str, address: &str) -> Party {
    (
        lock[..42].to_string(),
        serde_json::json!(lock),
        serde_json::json!(address),
    )
}

// ---------------------------------------------------------------------------
// 1. A name's detail
// ---------------------------------------------------------------------------

/// A name's detail answers the first byte as the chain has it, the layout,
/// and the owner and manager at the width the name's data stores them: under
/// layout 4 the whole lock hash and that lock's exact address; under layout 3
/// the 20 bytes and the one known lock they begin, as before. `neighbour.cell`
/// holds the "no prefix resolve": its owner begins with `up1127consent`'s
/// owner's 20 bytes, and its detail names its own whole hash and no address
/// (no cell of the chain is under it), never `up1127consent`'s owner's (the
/// API resolved every owner by its first 20 bytes before). No value of a
/// detail says "prefix". Both paths answer each detail alike.
#[tokio::test]
async fn a_names_detail_answers_its_first_byte_and_its_parties_at_their_stored_width() {
    let cases: [(&str, &str, u8, Party); 6] = [
        ("up1127consent", "0x04", 4, whole(LOCK_58E6, ADDR_58E6)),
        ("deedctl1128", "0x84", 4, whole(LOCK_9D60, ADDR_9D60)),
        ("a1.p232lb41", "0x84", 4, whole(LOCK_58E6, ADDR_58E6)),
        ("v4ctl1128a", "0x04", 4, whole(LOCK_AE88, ADDR_AE88)),
        (
            "neighbour",
            "0x04",
            4,
            (
                PREFIX_58E6.to_string(),
                serde_json::json!(neighbour_owner()),
                serde_json::Value::Null,
            ),
        ),
        (
            "held20",
            "0x83",
            3,
            (
                PREFIX_58E6.to_string(),
                serde_json::json!(LOCK_58E6),
                serde_json::json!(ADDR_58E6),
            ),
        ),
    ];
    let mut details: Vec<Vec<serde_json::Value>> = Vec::new();
    for (written, app) in apps().await {
        // `v3-first-name` (T22, T19), layout 3 again: its owner's 20 bytes
        // begin no lock the chain knows, its manager's begin LOCK_58E6's.
        let v3 = answer(&app, written, &item("v3-first-name")).await;
        assert_eq!(v3["firstByte"], "0x03", "{written:?}: {v3}");
        assert_eq!(v3["layoutVersion"], 3, "{written:?}");
        assert_eq!(
            party(&v3["owner"]),
            (
                PREFIX_D502.to_string(),
                serde_json::Value::Null,
                serde_json::Value::Null
            ),
            "{written:?}"
        );
        assert_eq!(
            party(&v3["manager"]),
            (
                PREFIX_58E6.to_string(),
                serde_json::json!(LOCK_58E6),
                serde_json::json!(ADDR_58E6)
            ),
            "{written:?}"
        );
        let mut answers = vec![v3];
        for (name, first_byte, layout, owner) in &cases {
            let detail = answer(&app, written, &item(name)).await;
            assert_eq!(detail["firstByte"], *first_byte, "{written:?}: {name}");
            assert_eq!(detail["layoutVersion"], *layout, "{written:?}: {name}");
            assert_eq!(
                party(&detail["owner"]),
                *owner,
                "{written:?}: {name}: owner"
            );
            assert_eq!(
                party(&detail["manager"]),
                *owner,
                "{written:?}: {name}: manager"
            );
            let mut values = Vec::new();
            string_values(&detail, &mut values);
            assert!(
                values.iter().all(|value| !value.contains("prefix")),
                "{written:?}: {name}: {values:?}"
            );
            answers.push(detail);
        }
        details.push(answers);
    }
    assert_eq!(details[0], details[1], "the bulk and the live store");
}

// ---------------------------------------------------------------------------
// 2. List rows, holders, an address's names, the holdings classifier, search
// ---------------------------------------------------------------------------

/// An address's `.cell` names (`/addresses/{addr}/dotcell-names`): a layout
/// 4 name is the address's only when its whole owner is the address's lock
/// hash; a layout 3 name is the address's when its 20 bytes begin the
/// address's lock hash, as before. `neighbour.cell`'s owner begins with
/// `up1127consent`'s owner's 20 bytes (the owner index keys both by them) and
/// differs after them: it is not that address's name, and it is the name of
/// the lock hash it stores. The layout 3 `held20.cell` is the name of
/// every lock hash its 20 bytes begin (a layout 3 name stores no more; no two
/// locks of a chain share 20 bytes).
#[tokio::test]
async fn an_addresss_names_are_those_whose_owner_is_its_lock_at_the_stored_width() {
    for (written, app) in apps().await {
        for (address, names) in [
            (
                ADDR_58E6.to_string(),
                vec!["a1.p232lb41.cell", "held20.cell", "up1127consent.cell"],
            ),
            (
                LOCK_58E6.to_string(),
                vec!["a1.p232lb41.cell", "held20.cell", "up1127consent.cell"],
            ),
            (ADDR_9D60.to_string(), vec!["deedctl1128.cell"]),
            (ADDR_AE88.to_string(), vec!["v4ctl1128a.cell"]),
            (neighbour_owner(), vec!["held20.cell", "neighbour.cell"]),
        ] {
            let page = answer(
                &app,
                written,
                &format!("/addresses/{address}/dotcell-names?limit=100"),
            )
            .await;
            let mut got: Vec<&str> = page["data"]
                .as_array()
                .unwrap_or_else(|| panic!("{written:?}: {address}: {page}"))
                .iter()
                .map(|row| row["name"].as_str().unwrap())
                .collect();
            got.sort_unstable();
            assert_eq!(got, names, "{written:?}: {address}");
        }
    }
}

/// The names list gives each row's owner at its stored width (a layout 4
/// owner's whole hash and exact address, `neighbour.cell`'s own whole hash
/// and no address); the holders list, keyed by the 20 bytes under both
/// layouts (the store's owner index), resolves a layout 4 owner's row to its
/// lock; the holdings classifier reads every live name cell under the Cells
/// Account lock, whatever its first byte; search finds a name by its label.
#[tokio::test]
async fn the_names_list_the_holders_the_holdings_and_search_answer_every_first_byte() {
    for (written, app) in apps().await {
        let list = answer(&app, written, "/assets/identities/dotcell/items?limit=50").await;
        let rows: std::collections::BTreeMap<String, (serde_json::Value, serde_json::Value)> = list
            ["data"]
            .as_array()
            .unwrap_or_else(|| panic!("{written:?}: {list}"))
            .iter()
            .map(|row| {
                (
                    row["name"].as_str().unwrap().to_string(),
                    (row["ownerLockHash"].clone(), row["ownerAddress"].clone()),
                )
            })
            .collect();
        let row = |lock: &str, address: &str| (serde_json::json!(lock), serde_json::json!(address));
        assert_eq!(
            rows["up1127consent.cell"],
            row(LOCK_58E6, ADDR_58E6),
            "{written:?}"
        );
        assert_eq!(
            rows["deedctl1128.cell"],
            row(LOCK_9D60, ADDR_9D60),
            "{written:?}"
        );
        assert_eq!(
            rows["a1.p232lb41.cell"],
            row(LOCK_58E6, ADDR_58E6),
            "{written:?}"
        );
        assert_eq!(
            rows["v4ctl1128a.cell"],
            row(LOCK_AE88, ADDR_AE88),
            "{written:?}"
        );
        assert_eq!(
            rows["held20.cell"],
            row(LOCK_58E6, ADDR_58E6),
            "{written:?}"
        );
        assert_eq!(
            rows["v3-first-name.cell"],
            (serde_json::Value::Null, serde_json::Value::Null),
            "{written:?}"
        );
        assert_eq!(
            rows["neighbour.cell"],
            (
                serde_json::json!(neighbour_owner()),
                serde_json::Value::Null
            ),
            "{written:?}"
        );

        let holders = answer(&app, written, "/assets/identities/dotcell/holders").await;
        for (lock, address) in [(LOCK_9D60, ADDR_9D60), (LOCK_AE88, ADDR_AE88)] {
            let holder = holders["data"]
                .as_array()
                .unwrap_or_else(|| panic!("{written:?}: {holders}"))
                .iter()
                .find(|row| row["ownerHashPrefix"] == lock[..42])
                .unwrap_or_else(|| panic!("{written:?}: no holder {lock}: {holders}"));
            assert_eq!(holder["lockScriptHash"], lock, "{written:?}");
            assert_eq!(holder["address"], address, "{written:?}");
            assert_eq!(holder["itemCount"], 1, "{written:?}");
        }

        let holdings = answer(
            &app,
            written,
            &format!("/addresses/{ACCOUNT_LOCK_HASH}/holdings"),
        )
        .await;
        // the seven live names, each an identity item of the Cells Account lock
        assert_eq!(
            holdings["holdings"]["identity"], 7,
            "{written:?}: {holdings}"
        );
        assert_eq!(
            holdings["classes"]["identity"]["cellCount"], 7,
            "{written:?}: {holdings}"
        );

        for label in ["up1127consent", "deedctl1128", "held20"] {
            let id = hex::encode(ckbadger_store::types::derive_dotcell_id(label));
            let search = answer(&app, written, &format!("/search?q={label}.cell")).await;
            assert!(
                search.to_string().contains(&id),
                "{written:?}: {label}: {search}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 3. The cell page's decode and the protocol page's fields
// ---------------------------------------------------------------------------

/// The byte map of each layout: `(label, start, end)`, the label running to
/// the end of `len` bytes.
fn byte_map(layout: u8, len: i64) -> Vec<(String, i64, i64)> {
    let (owner, manager, header) = match layout {
        3 => (("owner_hash20", 58, 78), ("manager_hash20", 78, 98), 98),
        _ => (
            ("owner_lock_hash", 58, 90),
            ("manager_lock_hash", 90, 122),
            122,
        ),
    };
    [
        ("first_byte", 0, 1),
        ("records_hash", 1, 33),
        ("next_id", 33, 53),
        ("expired_at", 53, 58),
        owner,
        manager,
        ("label", header, len),
    ]
    .into_iter()
    .map(|(label, start, end)| (label.to_string(), start, end))
    .collect()
}

/// The protocol page's fields of each layout: `(name, start, end)`.
fn protocol_fields(layout: u8, len: i64) -> Vec<(String, i64, i64)> {
    let (owner, manager, header) = match layout {
        3 => ((58, 78), (78, 98), 98),
        _ => ((58, 90), (90, 122), 122),
    };
    [
        ("firstByte", 0, 1),
        ("recordsHash", 1, 33),
        ("nextId", 33, 53),
        ("expiredAt", 53, 58),
        ("owner", owner.0, owner.1),
        ("manager", manager.0, manager.1),
        ("label", header, len),
    ]
    .into_iter()
    .map(|(name, start, end)| (name.to_string(), start, end))
    .collect()
}

/// The cell page of a name cell of each first byte the read reads (0x03,
/// 0x04, 0x83, 0x84) maps its bytes by its layout's table, and the first
/// byte's segment says the byte, the layout and the bit as they are. The
/// protocol page of a name gives each version's fields by that version's
/// layout, its owner at its stored width, and its record edits' editor (the
/// manager of the version an edit consumed) at its stored width:
/// `up1127consent`'s two edits were made by its owner, the first named by 20
/// bytes (the layout 3 version), the second by the whole hash (the layout 4
/// version), one party, a run of two.
#[tokio::test]
async fn the_cell_page_and_the_protocol_page_map_each_first_byte_by_its_layouts_table() {
    for (written, app) in apps().await {
        for (tag, first_byte, layout, high_bit) in [
            (MADE + T10 as u16, "0x03", 3u8, 0u8),
            (STEP + T10 as u16, "0x04", 4, 0),
            (FIRST_BYTE_ONLY, "0x83", 3, 1),
            (STEP + T22 as u16, "0x83", 3, 1),
            (STEP + T21 as u16, "0x84", 4, 1),
        ] {
            let cell = answer(&app, written, &format!("/cells/{}/0", tx_of(&app, tag))).await;
            let decode = &cell["dataAnalysis"]["deterministic"];
            assert_eq!(
                decode["kind"], "dotcell_name",
                "{written:?}: {first_byte}: {cell}"
            );
            let segments = decode["segments"].as_array().unwrap();
            let len = segments.last().unwrap()["end"].as_i64().unwrap();
            let shape: Vec<(String, i64, i64)> = segments
                .iter()
                .map(|s| {
                    (
                        s["label"].as_str().unwrap().to_string(),
                        s["start"].as_i64().unwrap(),
                        s["end"].as_i64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(shape, byte_map(layout, len), "{written:?}: {first_byte}");
            assert_eq!(
                segments[0]["humanValue"],
                format!("{first_byte}: layout {layout}, high bit {high_bit}"),
                "{written:?}"
            );
        }

        for (name, first_bytes) in [
            ("up1127consent", vec!["0x03", "0x04", "0x04"]),
            ("deedctl1128", vec!["0x04", "0x84"]),
            ("a1.p232lb41", vec!["0x03", "0x84"]),
            ("held20", vec!["0x03", "0x83"]),
            ("v3-first-name", vec!["0x03", "0x83", "0x03"]),
        ] {
            let protocol = answer(&app, written, &format!("{}/protocol", item(name))).await;
            let versions = protocol["versions"]
                .as_array()
                .unwrap_or_else(|| panic!("{written:?}: {name}: {protocol}"));
            let got: Vec<&str> = versions
                .iter()
                .map(|v| v["decoded"]["firstByte"].as_str().unwrap())
                .collect();
            assert_eq!(got, first_bytes, "{written:?}: {name}");
            for version in versions {
                let first_byte = version["decoded"]["firstByte"].as_str().unwrap();
                let layout = if first_byte.ends_with('3') { 3 } else { 4 };
                assert_eq!(version["decoded"]["layoutVersion"], layout, "{written:?}");
                let len = (version["dataHex"].as_str().unwrap().len() as i64 - 2) / 2;
                let fields: Vec<(String, i64, i64)> = version["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| {
                        (
                            f["name"].as_str().unwrap().to_string(),
                            f["start"].as_i64().unwrap(),
                            f["end"].as_i64().unwrap(),
                        )
                    })
                    .collect();
                assert_eq!(fields, protocol_fields(layout, len), "{written:?}: {name}");
                let owner = &version["decoded"]["owner"];
                if layout == 4 {
                    assert_eq!(
                        owner["lockHash"].as_str().unwrap().len(),
                        66,
                        "{written:?}: {name}: {owner}"
                    );
                }
            }
        }

        let protocol = answer(
            &app,
            written,
            &format!("{}/protocol", item("up1127consent")),
        )
        .await;
        let edits = &protocol["recordEdits"];
        assert_eq!(edits["count"], 2, "{written:?}: {edits}");
        assert_eq!(party(&edits["last"]["editor"]), whole(LOCK_58E6, ADDR_58E6));
        assert_eq!(edits["last"]["editorRun"], 2, "{written:?}: {edits}");
        assert_eq!(edits["last"]["txHash"], tx_of(&app, STEP + T11 as u16));
        let protocol = answer(&app, written, &format!("{}/protocol", item("deedctl1128"))).await;
        let edits = &protocol["recordEdits"];
        assert_eq!(edits["count"], 1, "{written:?}: {edits}");
        assert_eq!(party(&edits["last"]["editor"]), whole(LOCK_9D60, ADDR_9D60));
    }
}

// ---------------------------------------------------------------------------
// 4. Every party of an action
// ---------------------------------------------------------------------------

/// A row's participants: `(lockHash, address, lockHashPrefix)`, `none` for
/// a party with no lock hash.
fn participants(row: &serde_json::Value) -> Vec<(String, serde_json::Value, serde_json::Value)> {
    row["participants"]
        .as_array()
        .unwrap_or_else(|| panic!("{row}"))
        .iter()
        .map(|p| {
            (
                p["lockHash"].as_str().unwrap_or("none").to_string(),
                p["address"].clone(),
                p["lockHashPrefix"].clone(),
            )
        })
        .collect()
}

/// The protocol actions of `protocol` in an answer: `(action, metadata)`.
fn actions_of(row: &serde_json::Value, protocol: &str) -> Vec<(String, serde_json::Value)> {
    row["protocolActions"]
        .as_array()
        .unwrap_or_else(|| panic!("{row}"))
        .iter()
        .filter(|a| a["protocol"] == protocol)
        .map(|a| {
            (
                a["action"].as_str().unwrap().to_string(),
                a["metadata"].clone(),
            )
        })
        .collect()
}

/// The row of `tx` in a feed answer.
fn row_of<'a>(feed: &'a serde_json::Value, tx: &str) -> &'a serde_json::Value {
    feed["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{feed}"))
        .iter()
        .find(|row| row["txHash"] == tx)
        .unwrap_or_else(|| panic!("no row of {tx}: {feed}"))
}

/// T29 transfers `v4ctl1128a` between two whole lock hashes: the
/// transaction's activity, the name's activity feed, the collection's
/// activity feed and the receiver's feed name both parties by their whole
/// lock hashes and exact addresses, and the action's metadata names them by
/// their 64 hex digits. The creator of `up1127consent`'s layout 3 cell names
/// its owner by 20 bytes, and the lock they begin holds a cell in the same
/// transaction: one party, by its whole hash, in every answer.
#[tokio::test]
async fn every_party_of_an_action_is_its_lock_hash_at_its_stored_width_and_its_address() {
    for (written, app) in apps().await {
        let transfer = tx_of(&app, STEP + T29 as u16);
        let both = vec![
            (
                LOCK_58E6.to_string(),
                serde_json::json!(ADDR_58E6),
                serde_json::Value::Null,
            ),
            (
                LOCK_AE88.to_string(),
                serde_json::json!(ADDR_AE88),
                serde_json::Value::Null,
            ),
        ];
        // the parties but the Cells Account lock, which holds every name cell
        let named = |row: &serde_json::Value| {
            let mut got = participants(row);
            got.retain(|(lock, _, _)| lock != ACCOUNT_LOCK_HASH);
            got.sort_by(|a, b| a.0.cmp(&b.0));
            got
        };
        let activity = answer(&app, written, &format!("/transactions/{transfer}/activity")).await;
        assert_eq!(named(&activity), both, "{written:?}: {activity}");
        let transfers = actions_of(&activity, "dotcell");
        assert_eq!(transfers.len(), 1, "{written:?}: {activity}");
        assert_eq!(transfers[0].0, "transfer", "{written:?}");
        assert_eq!(transfers[0].1["from"], LOCK_58E6, "{written:?}");
        assert_eq!(transfers[0].1["to"], LOCK_AE88, "{written:?}");

        let feed = answer(
            &app,
            written,
            &format!("{}/activity-feed?limit=50", item("v4ctl1128a")),
        )
        .await;
        let row = row_of(&feed, &transfer);
        assert_eq!(named(row), both, "{written:?}: {row}");
        assert_eq!(
            row["itemContext"]["action"], "transfer",
            "{written:?}: {row}"
        );

        let feed = answer(
            &app,
            written,
            "/assets/identities/dotcell/activity-feed?limit=50",
        )
        .await;
        let row = row_of(&feed, &transfer);
        assert_eq!(named(row), both, "{written:?}: {row}");
        assert!(!row["collectionContext"].is_null(), "{written:?}: {row}");

        let feed = answer(
            &app,
            written,
            &format!("/addresses/{ADDR_AE88}/activities?limit=50"),
        )
        .await;
        let row = row_of(&feed, &transfer);
        assert_eq!(
            actions_of(row, "dotcell")[0].1["to"],
            LOCK_AE88,
            "{written:?}: {row}"
        );

        let made = tx_of(&app, MADE + T10 as u16);
        let activity = answer(&app, written, &format!("/transactions/{made}/activity")).await;
        let owners: Vec<_> = participants(&activity)
            .into_iter()
            .filter(|(lock, _, prefix)| lock.starts_with(PREFIX_58E6) || !prefix.is_null())
            .collect();
        assert_eq!(
            owners,
            vec![(
                LOCK_58E6.to_string(),
                serde_json::json!(ADDR_58E6),
                serde_json::Value::Null
            )],
            "{written:?}: {activity}"
        );
    }
}

// ---------------------------------------------------------------------------
// The tx-pool mirror
// ---------------------------------------------------------------------------

/// The tx-pool mirror's record of `pending` (in the node's pool), the mirror
/// running over `domain` (the chain's blocks before it, synced).
async fn pending_record(
    domain: Arc<CkbadgerStore>,
    blocks: &[BlockResponseWithCycles],
    pending: &TransactionView,
) -> ckbadger_store::TxActions {
    use crate::api_unread_shapes::{hash32, rpc_tx, ChainPool};
    use ckbadger_api::pool::{NodeTxStatus, PoolTxLookup};
    let mut lookups = std::collections::HashMap::new();
    for block in blocks {
        let number =
            i64::from_str_radix(block.block.header.number.trim_start_matches("0x"), 16).unwrap();
        for tx in &block.block.transactions {
            lookups.insert(
                hash32(&tx.hash),
                PoolTxLookup {
                    status: NodeTxStatus::Committed,
                    transaction: Some(rpc_tx(tx)),
                    block_number: Some(number),
                    block_hash: Some(hash32(&block.block.header.hash)),
                },
            );
        }
    }
    let pending_hash = hash32(&pending.hash);
    lookups.insert(
        pending_hash,
        PoolTxLookup {
            status: NodeTxStatus::Pending,
            transaction: Some(rpc_tx(pending)),
            block_number: None,
            block_hash: None,
        },
    );
    let mirror = Arc::new(ckbadger_api::pool::PoolMirror::new(true));
    let mut refresher = ckbadger_api::pool::PoolRefresher::new(
        Arc::new(ChainPool {
            lookups,
            pending: pending_hash,
        }),
        domain,
        mirror.clone(),
        ckbadger_api::pool::PoolRefresherConfig {
            max_tracked_txs: std::num::NonZeroUsize::new(16).unwrap(),
            network: ckbadger_indexer::parser::registry::Network::Testnet,
        },
    );
    let outcome = refresher.refresh_once().await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let snapshot = mirror.load();
    let record = snapshot.records.get(&pending_hash).unwrap_or_else(|| {
        panic!(
            "the mirror tracks the pending transaction: {:?}",
            snapshot.status
        )
    });
    record
        .actions
        .clone()
        .unwrap_or_else(|| panic!("the pending transaction is interpreted: {record:?}"))
}

/// What a record says of `.cell`: its `dotcell` actions (word and metadata)
/// and its parties' ids, sorted.
fn dotcell_record(actions: &ckbadger_store::TxActions) -> (Vec<serde_json::Value>, Vec<String>) {
    let mut words: Vec<serde_json::Value> = actions
        .protocol_actions
        .iter()
        .filter(|action| action.protocol == "dotcell")
        .map(|action| serde_json::to_value(action).unwrap())
        .collect();
    words.sort_by_key(|word| word.to_string());
    let mut parties: Vec<String> = actions
        .participants
        .iter()
        .map(|party| hex::encode(party.id.as_bytes()))
        .collect();
    parties.sort();
    (words, parties)
}

/// A pending T29 (a transfer between two whole lock hashes) and a pending
/// rewrite of `held20.cell`'s first byte alone read in the tx-pool mirror
/// as the indexer records them once committed: the same `dotcell` actions
/// with the same metadata (`first_byte_change` and its `changes`), the same
/// parties at the same widths.
#[tokio::test]
async fn the_pool_mirror_reads_a_layout_4_transfer_and_a_first_byte_change_as_committed() {
    for written in [Written::Bulk, Written::Live] {
        let committed = app(written, None).await;
        let (_, blocks) = chain();
        for (tag, block) in [
            (STEP + T29 as u16, step_block(T29)),
            (FIRST_BYTE_ONLY, FIRST_BYTE_ONLY_BLOCK),
        ] {
            let hash = committed.chain.tx_hash(tag);
            let (number, index) = committed.domain.get_tx_location(&hash).unwrap().unwrap();
            let recorded = committed
                .domain
                .get_tx_actions(number, index, &hash)
                .unwrap()
                .unwrap();
            let before = app(written, Some(block as usize)).await;
            let pending = blocks[block as usize]
                .block
                .transactions
                .iter()
                .find(|tx| tx.hash == hex32(hash))
                .unwrap()
                .clone();
            let mirrored =
                pending_record(before.domain.clone(), &blocks[..block as usize], &pending).await;
            assert_eq!(
                dotcell_record(&mirrored),
                dotcell_record(&recorded),
                "{written:?}: {tag:#06x}"
            );
            assert!(
                !dotcell_record(&recorded).0.is_empty(),
                "{written:?}: {tag:#06x}: a .cell action"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 5. The new action and change words
// ---------------------------------------------------------------------------

/// `first_byte_change`, and `layout` and `high_bit` in `changes`, answer on
/// every route that shows a name's history, on the collection's feeds and on
/// the transaction's activity: the API keeps no closed set of `dotcell`
/// actions of its own that refuses or drops them (every route of every name
/// of the chain answers 200).
#[tokio::test]
async fn the_new_words_answer_on_every_route_of_a_names_history() {
    // (transaction, name, its `dotcell` action, the action's changes, the
    // item's coarse action its `activities` row states)
    type Row = (
        u16,
        &'static str,
        &'static str,
        &'static [&'static str],
        &'static str,
    );
    let rows: [Row; 6] = [
        (
            STEP + T10 as u16,
            "up1127consent",
            "edit_records",
            &["records", "layout"],
            "update",
        ),
        (
            STEP + T21 as u16,
            "deedctl1128",
            "edit_records",
            &["records", "high_bit"],
            "update",
        ),
        (
            STEP + T20 as u16,
            "a1.p232lb41",
            "edit_records",
            &["records", "layout", "high_bit"],
            "update",
        ),
        (
            STEP + T22 as u16,
            "v3-first-name",
            "edit_records",
            &["records", "high_bit"],
            "update",
        ),
        (
            STEP + T19 as u16,
            "v3-first-name",
            "renew",
            &["expiry", "high_bit"],
            "renew",
        ),
        (
            FIRST_BYTE_ONLY,
            "held20",
            "first_byte_change",
            &["high_bit"],
            "update",
        ),
    ];
    for (written, app) in apps().await {
        for (tag, name, action, changes, coarse) in rows {
            let tx = tx_of(&app, tag);
            let changes = serde_json::json!(changes);
            let activity = answer(&app, written, &format!("/transactions/{tx}/activity")).await;
            let recorded = actions_of(&activity, "dotcell");
            assert_eq!(recorded.len(), 1, "{written:?}: {name}: {activity}");
            assert_eq!(recorded[0].0, action, "{written:?}: {name}");
            assert_eq!(recorded[0].1["changes"], changes, "{written:?}: {name}");

            let feed = answer(
                &app,
                written,
                &format!("{}/activities?limit=50", item(name)),
            )
            .await;
            let row = row_of(&feed, &tx);
            assert_eq!(
                row["actions"],
                serde_json::json!([coarse]),
                "{written:?}: {name}: {row}"
            );

            for path in [
                format!("{}/activity-feed?limit=50", item(name)),
                "/assets/identities/dotcell/activity-feed?limit=50".to_string(),
            ] {
                let feed = answer(&app, written, &path).await;
                let row = row_of(&feed, &tx);
                let recorded = actions_of(row, "dotcell");
                assert_eq!(recorded[0].0, action, "{written:?}: {path}");
                assert_eq!(recorded[0].1["changes"], changes, "{written:?}: {path}");
            }
            let feed = answer(
                &app,
                written,
                "/assets/identities/dotcell/activities?limit=50",
            )
            .await;
            assert!(
                feed["data"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["txHash"] == tx),
                "{written:?}: {name}: the collection's activities: {feed}"
            );
        }

        let mut refused = Vec::new();
        let mut paths = vec![
            "/assets/identities/dotcell".to_string(),
            "/assets/identities/dotcell/items?limit=50".to_string(),
            "/assets/identities/dotcell/holders".to_string(),
            "/assets/identities/dotcell/activities?limit=50".to_string(),
            "/assets/identities/dotcell/activity-feed?limit=50".to_string(),
            "/assets/identities/dotcell/transactions?limit=50".to_string(),
            "/protocol-reads".to_string(),
        ];
        for name in [
            "up1127consent",
            "deedctl1128",
            "a1.p232lb41",
            "v4ctl1128a",
            "neighbour",
            "held20",
            "v3-first-name",
        ] {
            paths.push(item(name));
            for tail in [
                "activities",
                "activity-feed",
                "transactions",
                "cell-versions",
                "protocol",
                "children",
            ] {
                paths.push(format!("{}/{tail}", item(name)));
            }
        }
        for path in paths {
            let (status, json) = get_json(&app.app, &path).await;
            if status != StatusCode::OK {
                refused.push(format!("{written:?}: {path}: {status} {json}"));
            }
        }
        assert!(refused.is_empty(), "{}", refused.join("\n"));
    }
}

// ---------------------------------------------------------------------------
// 8. The hand-back's examples
// ---------------------------------------------------------------------------

/// The answers lane "protocol drift", V hands the pages engineer as examples
/// (its `HANDBACK-2.md`), from this chain's stores: both paths answer each
/// alike. With `CKBADGER_WRITE_DOTCELL_LAYOUT_EXAMPLES` set to a directory,
/// the bulk store's answers are written there, one file each.
#[tokio::test]
async fn the_hand_backs_examples_are_answered_alike_by_both_paths() {
    let mut answers: Vec<Vec<(String, serde_json::Value)>> = Vec::new();
    for (written, app) in apps().await {
        let examples = [
            ("layout-4-name-detail", item("up1127consent")),
            (
                "layout-4-name-cell-versions",
                format!("{}/cell-versions", item("up1127consent")),
            ),
            (
                "layout-4-name-protocol",
                format!("{}/protocol", item("up1127consent")),
            ),
            (
                "cell-0x04",
                format!("/cells/{}/0", tx_of(&app, STEP + T10 as u16)),
            ),
            (
                "cell-0x84",
                format!("/cells/{}/0", tx_of(&app, STEP + T21 as u16)),
            ),
            (
                "row-layout-4-parties",
                format!("/transactions/{}/activity", tx_of(&app, STEP + T29 as u16)),
            ),
            (
                "row-first-byte-change",
                format!("/transactions/{}/activity", tx_of(&app, FIRST_BYTE_ONLY)),
            ),
            (
                "row-layout-and-high-bit",
                format!("/transactions/{}/activity", tx_of(&app, STEP + T20 as u16)),
            ),
        ];
        let mut got = Vec::new();
        for (example, path) in examples {
            got.push((example.to_string(), answer(&app, written, &path).await));
        }
        answers.push(got);
    }
    assert_eq!(answers[0], answers[1], "the bulk and the live store");
    if let Ok(dir) = std::env::var("CKBADGER_WRITE_DOTCELL_LAYOUT_EXAMPLES") {
        for (example, json) in &answers[0] {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{example}.json")),
                serde_json::to_string_pretty(json).unwrap(),
            )
            .unwrap();
        }
    }
}

// ---------------------------------------------------------------------------
// 7. Verify
// ---------------------------------------------------------------------------

/// A whole ring of four names, one of each first byte the read reads, built
/// by the test (no fixture holds a whole real ring): `ring-a` (0x03) and
/// `ring-c` (0x83) name their owners by 20 bytes, `ring-b` (0x04) and
/// `ring-d` (0x84) by the whole lock hash, the owners those of
/// `up1127consent` and `deedctl1128`. The records hash, its witness and the
/// expiry are `up1127consent`'s (T10's output 0).
const RING: [(&str, u8, &str); 4] = [
    ("ring-a", 0x03, LOCK_58E6),
    ("ring-b", 0x04, LOCK_58E6),
    ("ring-c", 0x83, LOCK_9D60),
    ("ring-d", 0x84, LOCK_9D60),
];
const RING_TX: u16 = 0x0400;

/// A name's data: `first_byte`, T10's records hash, `next`, T10's expiry,
/// `owner` as owner and manager, `label`.
fn ring_name_data(first_byte: u8, next: &[u8; 20], owner: &[u8], label: &str) -> String {
    let template = bytes(T10_OUT0_DATA);
    let mut data = vec![first_byte];
    data.extend_from_slice(&template[1..33]);
    data.extend_from_slice(next);
    data.extend_from_slice(&template[53..58]);
    data.extend_from_slice(owner);
    data.extend_from_slice(owner);
    data.extend_from_slice(label.as_bytes());
    format!("0x{}", hex::encode(data))
}

/// Block 1 creates the ring root (layout 3, the empty label, owner and
/// manager zero) and the four [`RING`] names in id order, each `next` the
/// following id (the last zero), and a Default Lock cell of each owner.
fn ring_chain() -> (Chain, Vec<BlockResponseWithCycles>) {
    let mut c = Chain::default();
    let genesis = c.block(0, 0, vec![]);
    let mut names: Vec<([u8; 20], &str, u8, &str)> = RING
        .iter()
        .map(|(label, first_byte, owner)| {
            (
                ckbadger_store::types::derive_dotcell_id(label),
                *label,
                *first_byte,
                *owner,
            )
        })
        .collect();
    names.sort();
    let mut outputs = vec![(
        name_output("0x59682f000"),
        ring_name_data(0x03, &names[0].0, &[0u8; 20], ""),
    )];
    for (k, (_, label, first_byte, owner)) in names.iter().enumerate() {
        let next = names.get(k + 1).map(|next| next.0).unwrap_or([0u8; 20]);
        let owner = bytes(owner);
        let owner = if first_byte & 0x7f == 3 {
            &owner[..20]
        } else {
            &owner[..]
        };
        outputs.push((
            name_output("0x59682f000"),
            ring_name_data(*first_byte, &next, owner, label),
        ));
    }
    let witnesses = vec![T10_WITNESS0.to_string(); outputs.len()];
    outputs.push(Cell::Plain("0x4a817c800", ARGS_58E6).output());
    outputs.push(Cell::Plain("0x4a817c800", ARGS_9D60).output());
    let tx = funded(&mut c, RING_TX, 0, outputs, witnesses);
    let block = c.block(1, 0, vec![tx]);
    (c, vec![genesis, block])
}

/// A node RPC that answers `get_live_cell` and `get_transaction` for the
/// ring transaction's name cells, as a node holding the chain does.
async fn ring_rpc(c: &Chain, blocks: &[BlockResponseWithCycles]) -> wiremock::MockServer {
    use wiremock::matchers::{body_partial_json, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    let hash = hex32(c.tx_hash(RING_TX));
    let tx = blocks[1]
        .block
        .transactions
        .iter()
        .find(|tx| tx.hash == hash)
        .unwrap();
    // the ring root and the four names, outputs 0 … 4
    for (index, (output, data)) in tx
        .outputs
        .iter()
        .zip(&tx.outputs_data)
        .enumerate()
        .take(RING.len() + 1)
    {
        Mock::given(method("POST"))
            .and(body_partial_json(serde_json::json!({
                "method": "get_live_cell",
                "params": [{ "tx_hash": hash, "index": format!("0x{index:x}") }],
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": {
                    "status": "live",
                    "cell": { "output": output, "data": { "content": data } },
                },
            })))
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(body_partial_json(serde_json::json!({
            "method": "get_transaction",
            "params": [hash],
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "transaction": tx, "tx_status": { "status": "committed" } },
        })))
        .mount(&server)
        .await;
    server
}

/// The four `.cell` checks run, as `ckbadger verify` runs them, against the
/// real routes over a store of the ring, on both paths: the ring walk, the
/// ids, the owner index (each holder's count against its address's names:
/// the 20 bytes of a layout 3 owner and the whole hash of a layout 4 owner
/// name the same lock, one holder whose names its address lists), and the
/// records parity (against a node answering the chain's cells). F12 finds
/// no live cell the read refuses on the chain of the real transactions.
#[tokio::test]
async fn the_dotcell_checks_and_f12_pass_on_names_of_every_first_byte_through_the_real_routes() {
    use ckbadger_indexer::verify::api_checks::{
        DotCellIdIsLabelHash, DotCellOwnerIndexConsistency, DotCellRecordsHashParity,
        DotCellRingIntegrity, ProtocolCellsReadable,
    };
    use ckbadger_indexer::verify::checks::{Check, CheckStatus};
    for written in [Written::Bulk, Written::Live] {
        let (_, blocks) = ring_chain();
        let ring = app_on_seeded("testnet", written, ring_chain(), &genesis_default_lock).await;
        let rpc = ring_rpc(&ring.chain, &blocks).await;
        let checks: Vec<Box<dyn Check>> = vec![
            Box::new(DotCellRingIntegrity),
            Box::new(DotCellIdIsLabelHash),
            Box::new(DotCellOwnerIndexConsistency),
            Box::new(DotCellRecordsHashParity),
        ];
        for check in checks {
            let name = check.name();
            let result = crate::api_verify::run_check_on_real_router_with_rpc(
                ring.app.clone(),
                rpc.uri(),
                check,
            )
            .await
            .unwrap_or_else(|e| panic!("{written:?}: {name}: {e:#}"));
            assert_eq!(
                result.status,
                CheckStatus::Pass,
                "{written:?}: {name}: {result:?}"
            );
            assert!(result.items_checked > 0, "{written:?}: {name}: {result:?}");
        }

        let app = app(written, None).await;
        let f12 = crate::api_verify::run_check_on_real_router(
            app.app.clone(),
            Box::new(ProtocolCellsReadable),
        )
        .await
        .unwrap();
        assert_eq!(f12.status, CheckStatus::Pass, "{written:?}: {f12:?}");
        assert!(f12.findings.is_empty(), "{written:?}: {f12:?}");
    }
}
