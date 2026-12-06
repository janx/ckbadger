import type { ProtocolRead } from '@/lib/api';

/**
 * The `.cell` protocol's entry of `/protocol-reads` on a testnet store synced before this explorer
 * reads data layout 4 (protocol drift round, lane U): the answer's shape is the API's
 * (`crates/api/src/routes/protocol_reads.rs`, lane U's first hand-back), its cell figures the first
 * testnet bed's (176 `.cell` name cells the read refused, all live, the first in transaction
 * 0x13a8b53a…e671 at block 23,206,788, index 1, output 0); the last cell and the unread item count
 * (12) are this test's own, not measured. Its reason re-pinned (lane V): the read knows layout 4
 * since, so the refusal is a first byte it does not know, 0x05, in the words the API answers.
 */
const FIRST = {
  blockNumber: 23206788,
  txIndex: 1,
  txHash: '0x13a8b53a5e38a2fe2fc70c1348eff4cd92fb9532ddd47283f43ba2255788e671',
  outputIndex: 0,
  protocolCode: 9,
  protocol: '.cell name',
  reasonCode: 22,
  detail: 5,
  reason: 'dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)',
};
export const DOTCELL_READ_WITH_UNREADABLE_CELLS: ProtocolRead = {
  familyId: 'dotcell-account',
  references: [],
  unreadableCells: {
    total: 176,
    live: 176,
    first: FIRST,
    last: { ...FIRST, blockNumber: 23287000, txIndex: 2, txHash: '0x' + 'ab'.repeat(32) },
    byReason: [
      {
        protocolCode: 9,
        protocol: '.cell name',
        reasonCode: 22,
        detail: 5,
        reason: 'dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)',
        total: 176,
        live: 176,
        firstLive: FIRST,
      },
    ],
  },
  unreadItems: 12,
};
