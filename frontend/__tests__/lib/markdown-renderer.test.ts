import { beforeEach, describe, expect, it, vi } from 'vitest';
import { DEFAULT_LOCK_CODE_HASH } from '@/lib/lock-script';
import { lockNoun, namedLockWords } from '@/lib/lock-words';
import { ckbAddress } from '@/__tests__/utils/ckb-address';
import { parseMarkdownSourcePath } from '@/lib/ai/markdown-route';
import { MarkdownRenderError, renderMarkdownPage } from '@/lib/ai/markdown-renderer';
import { api } from '@/lib/api';
import { blockUncle } from '@/__tests__/msw/fixtures/block-uncle';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { activityRead } from '@/__tests__/utils/activity-read';
import { proposalsAnswer } from '@/__tests__/utils/proposals-answer';
import layout4NameDetail from '@/__tests__/fixtures/dotcell/layout-4-name-detail.json';

// the module's own constants (its tags, which an activity's classification reads) beside the
// mocked reads (the lead's final round, item 7: a called lock's activity reaches the tags)
vi.mock('@/lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/api')>()),
  api: {
    getActivitySummary24h: vi.fn(),
    getBlocks: vi.fn(),
    getScripts: vi.fn(),
    getScriptFamilyDetail: vi.fn(),
    getScriptUsage: vi.fn(),
    lookupScripts: vi.fn(),
    getCodeCell: vi.fn(),
    getGlobalActivities: vi.fn(),
    getTransactionDetail: vi.fn(),
    getTransactionLifecycle: vi.fn(),
    getTransactionCellDeps: vi.fn(),
    getMinerAddressDistributionChart: vi.fn(),
    getAverageBlockTimeChart: vi.fn(),
    getEpochTimeLengthChart: vi.fn(),
    getDotbitItemDetail: vi.fn(),
    getDotbitItemActivities: vi.fn(),
    getDidCkbItemDetail: vi.fn(),
    getDidCkbItemActivities: vi.fn(),
    getBitCellItemDetail: vi.fn(),
    getBitCellItemActivities: vi.fn(),
    getDotCellItemDetail: vi.fn(),
    getDotCellItemActivities: vi.fn(),
    getMnftItemDetail: vi.fn(),
    getMnftItemActivities: vi.fn(),
    // polish lane D6, D6-1: a Spore object's view reads its collection and its DNA's number
    getSporeObject: vi.fn(),
    getSporeCluster: vi.fn(),
    getObjectGenetics: vi.fn(),
    getNetworkSummary: vi.fn(),
    getFiberChannels: vi.fn(),
    getFiberChannel: vi.fn(),
    getBlockUncle: vi.fn(),
    // lane Q (closing P1-2): the block page's proposals
    getBlock: vi.fn(),
    getBlockFeeStats: vi.fn(),
    getBlockProposals: vi.fn(),
    getTransactions: vi.fn(),
    // F2 group dao (DAO-12)
    getDaoDepositors: vi.fn(),
    getDaoStatistics: vi.fn(),
    getDaoDeposits: vi.fn(),
    getHardforks: vi.fn(),
    getHardforkEvents: vi.fn(),
  },
}));

describe('renderMarkdownPage', () => {
  it('renders Fiber channel records and their on-chain lifecycle', async () => {
    const channel = {
      channelId: '0xchannel',
      state: 'open' as const,
      capacity: '9007199254740993',
      udtTypeHash: null,
      udtAmount: null,
      fundingTxHash: '0xfunding',
      fundingOutputIndex: 0,
      openBlock: 42,
      openTimestamp: '2026-09-08T00:00:00Z',
      closeBlock: null,
      closeTimestamp: null,
      closeTxHash: null,
      commitmentTxHash: null,
      delayEpoch: null,
      delayEpochDecoded: null,
      delaySince: null,
      settlementBlock: null,
      settlementTimestamp: null,
      settlementTxHash: null,
      participants: ['ckb1owner'],
      observedParties: [{ lockScriptHash: '0xowner', address: 'ckb1owner', lockScriptName: null }],
      observedLifetimeMs: '0',
      lifetimeAnchorBlock: 42,
      timeline: [
        { event: 'open', blockNumber: 42, txHash: '0xfunding', timestamp: '2026-09-08T00:00:00Z' },
      ],
      closeCommitmentChannelId: null,
    };
    vi.mocked(api.getFiberChannels).mockResolvedValue(
      pagedRead({
        data: [channel],
        limit: 1,
        hasMore: true,
        nextCursor: 'next',
      })
    );
    vi.mocked(api.getFiberChannel).mockResolvedValue(channel);
    const list = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/fiber/channels'),
      searchParams: new URLSearchParams('limit=20'),
      origin: 'https://explorer.example',
    });
    expect(list.body).toContain('9007199254740993');
    expect(list.body).toContain('Next cursor: next');
    const detail = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/fiber/channels/0xchannel'),
      searchParams: new URLSearchParams(),
      origin: 'https://explorer.example',
    });
    expect(detail.body).toContain('| open | 42 | 0xfunding |');
    expect(detail.body).toContain('ckb1owner');
  });
  beforeEach(() => {
    vi.clearAllMocks();
    window.__CKBADGER_RUNTIME_CONFIG__ = {
      buildVersion: '0.1.0+feature/foo@abcdef123456',
    };
  });

  // ---- F2 group dao (DAO-12, R2b-a 42) ----
  it('renders every DAO depositor, ranked at one tip, with the cursor to continue', async () => {
    vi.mocked(api.getDaoDepositors).mockResolvedValue(
      pagedRead({
        anchor: { blockNumber: 20879205, blockHash: `0x${'a'.repeat(64)}` },
        total: 16641,
        limit: 1,
        hasMore: true,
        nextCursor: '20879205:1',
        data: [
          {
            rank: 1,
            lockScriptHash: `0x${'1'.repeat(64)}`,
            address:
              'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqfs6k9ygrwtdrn828l4a04ns9fnes960jg3x8k26',
            capacity: '67073483600000000',
            depositCount: 1,
            sharePercent: '8.27',
          },
        ],
      })
    );
    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/dao/depositors'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });
    expect(result.status).toBe(200);
    expect(result.body).toContain('# DAO depositors');
    expect(result.body).toContain('| anchorBlockNumber | 20879205 |');
    expect(result.body).toContain('| nextCursor | 20879205:1 |');
    expect(result.body).toContain('| 1 | ckb1qzda0cr08m85');
    expect(result.body).toContain('| 67073483600000000 | 8.27 |');
    expect(api.getDaoDepositors).toHaveBeenCalledWith({ limit: 1, cursor: undefined });
  });

  it('renders blocks list markdown', async () => {
    vi.mocked(api.getBlocks).mockResolvedValue(
      pagedRead({
        data: [
          {
            number: 123,
            hash: `0x${'a'.repeat(64)}`,
            parentHash: `0x${'b'.repeat(64)}`,
            timestamp: '2026-02-23T00:00:00Z',
            transactionsCount: 3,
            proposalsCount: 1,
            unclesCount: 0,
            difficulty: '1',
            epoch: '1/10',
            epochNumber: 1,
            epochIndex: 0,
            epochLength: 10,
            nonce: '0x0',
            transactionsRoot: `0x${'c'.repeat(64)}`,
            minerAddress: null,
            minerPool: null,
            minerMessage: null,
            miningReward: null,
            miningRewardTxHash: null,
            hardforkActivation: null,
            compactTarget: '0x0',
            version: 0,
            maxBlockBytes: 597000,
            maxBlockCycles: '3500000000',
            minerMessageText: null,
            size: 1000,
            sizeWithoutUncleProposals: 1000,
            userTransactionsSize: 600,
            overheadSize: 400,
            totalFees: '1000',
            cycles: null,
            cyclesStatus: 'pending',
            transactionSizes: [400, 600],
            rewardBreakdown: null,
            cellbasePays: null, // F2 blocks (R2b-a 1)
            rewardPaidAtBlock: null,
            rewardFinalizesAt: 112,
            confirmations: 1,
            parentTimestamp: '2024-01-15T10:29:50Z',
            rawHeader: {
              epoch: '0x1',
              dao: `0x${'00'.repeat(32)}`,
              proposalsHash: `0x${'00'.repeat(32)}`,
              extraHash: `0x${'00'.repeat(32)}`,
            },
            uncles: [],
          },
        ],
        total: 1,
        limit: 1,
        hasMore: false,
        nextCursor: null,
      })
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/blocks'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('buildVersion: "0.1.0+feature/foo@abcdef123456"');
    expect(result.body).toContain('# Blocks');
    expect(result.body).toContain('| number | hash | txs | proposals | timestamp |');
    expect(result.body).toContain('| 123 |');
  });

  it('renders activities markdown', async () => {
    vi.mocked(api.getActivitySummary24h).mockResolvedValue({
      activityCount: 29,
      kindCounts: { dao: 5, token: 4, object: 2, identity: 1, protocol: 0, script: 5, ckb: 12 },
      coinbaseCount: 1,
      uniqueAddressCount: 9,
      totalCkbMoved: '123000000000',
      // the route lists the calls of the transactions it counts (the third read's T NOTE-4: it
      // said 5 transactions with a call beside no call)
      scriptCounts: [{ codeHash: `0x${'3a'.repeat(32)}`, hashType: 'type', name: null, count: 5 }],
      scriptCalls: 5,
      scriptRest: null,
      protocolActionCounts: {
        'dao:deposit': 3,
        'dao:withdraw_complete': 1,
        'dao:withdraw_request': 1,
      },
      hoursCovered: 24,
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: `0x${'a'.repeat(64)}`,
            blockNumber: 123,
            txIndex: 0,
            timestamp: '1700000000',
            isCellbase: false,
            typeCalls: [],
            lockCalls: [],
            protocolActions: [
              {
                protocol: 'dao',
                protocolName: 'Nervos DAO',
                action: 'deposit',
                metadata: { capacity: '10000000000' },
              },
            ],
            participants: [
              {
                address: 'ckt1qyq9sampleaddress0000000000000000000000000',
                ckbDelta: '10000000000',
                usedDelta: '0',
                itemDeltas: [],
                tags: 8,
              },
            ],
            // every party counted and named, as the route states them (lane feed)
            participantCount: 1,
            partyIds: [[`0x${'0a'.repeat(20)}`, 8]],
            feePayer: null,
            items: [],
          },
        ],
        total: 1,
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/activities'),
      searchParams: new URLSearchParams('limit=1&filter=dao'),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# Activities');
    expect(result.body).toContain('## Last 24 Hours');
    expect(result.body).toContain('daoDeposit');
    // One kind per transaction, and the DAO split by action from the action counts.
    expect(result.body).toContain('| kindCounts.dao | 5 |');
    expect(result.body).toContain('| kindCounts.ckb | 12 |');
    expect(result.body).toContain('| protocolActionCounts.dao:deposit | 3 |');
    expect(result.body).not.toContain('unknownCount');
    expect(api.getGlobalActivities).toHaveBeenCalledWith({
      limit: 1,
      cursor: undefined,
      filter: 'dao',
    });
  });

  // The lead's final round, item 7: the AI view's primary lock call is written by the one lock
  // decision, from its code hash, hash type and name together, so the page's row
  // (__tests__/components/activity-runs.test.tsx, "a called lock on a registered code hash by
  // another hash type") and its markdown view say the same lock: a lock on the Default Lock's code
  // hash by data, which today's API names "Default Lock", is its code hash and "by data".
  it('writes an activity’s called lock as the page’s row does, by the lock decision', async () => {
    // the 24 h summary as the one-kind API states it (merged with resync/int: its kinds partition
    // its activities; the per-action counters and kindOccurrences/daoCount are gone)
    vi.mocked(api.getActivitySummary24h).mockResolvedValue({
      activityCount: 1,
      kindCounts: { dao: 0, token: 0, object: 0, identity: 0, protocol: 0, script: 1, ckb: 0 },
      coinbaseCount: 0,
      uniqueAddressCount: 1,
      totalCkbMoved: '0',
      // the route lists the calls of the transactions it counts (the third read's T NOTE-4: it
      // said 1 transactions with a call beside no call)
      scriptCounts: [{ codeHash: `0x${'3a'.repeat(32)}`, hashType: 'type', name: null, count: 1 }],
      scriptCalls: 1,
      scriptRest: null,
      protocolActionCounts: {},
      hoursCovered: 24,
    });
    const byData = {
      lockCodeHash: DEFAULT_LOCK_CODE_HASH,
      lockHashType: 'data',
      lockArgs: '0x' + 'ab'.repeat(20),
      scriptHash: '0x' + 'cd'.repeat(32),
      // re-keyed at the merge (lane rd/api-lock-names): the API names the code a pair runs, and a
      // lock on the default lock's code hash by data runs none, so it sends no name; the client's
      // stopgap that dropped the name is gone. A called lock's name is `lockScriptName` (the third
      // read's T SHOULD-5)
      lockScriptName: null,
      decoded: null,
      decodeError: null,
    };
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          activityRead({
            txHash: `0x${'a'.repeat(64)}`,
            blockNumber: 123,
            txIndex: 1,
            timestamp: '1700000000',
            isCellbase: false,
            typeCalls: [],
            lockCalls: [byData],
            protocolActions: [],
            participants: [],
            recognizedTypes: [],
          }),
        ],
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );
    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/activities'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });
    expect(result.status).toBe(200);
    // the page's decision fed what the API sends: no name for that lock (re-keyed at the merge)
    const page = lockNoun(
      namedLockWords({ name: null, codeHash: DEFAULT_LOCK_CODE_HASH, hashType: 'data' }, 'column'),
      'row'
    );
    expect(page).toBe('lock 0x9bd7e06f…a3cce8 by data');
    expect(result.body).toContain(page);
    expect(result.body).not.toContain('Default Lock');
  });

  it('writes DAO metadata exactly, past 2^53, from the exact strings the API serves', async () => {
    vi.mocked(api.getActivitySummary24h).mockResolvedValue({
      // re-pinned on purpose (lane cd-fixes-controls, review-p-tests SHOULD-5): one activity of
      // one kind, as its kind counts say (it was 29 activities with one kind among them)
      activityCount: 1,
      kindCounts: { dao: 1, token: 0, object: 0, identity: 0, protocol: 0, script: 0, ckb: 0 },
      coinbaseCount: 0,
      uniqueAddressCount: 1,
      totalCkbMoved: '0',
      scriptCounts: [],
      scriptCalls: 0,
      scriptRest: null,
      protocolActionCounts: { 'dao:withdraw_request': 1 },
      hoursCovered: 24,
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: `0x${'b'.repeat(64)}`,
            blockNumber: 20_000_000,
            txIndex: 1,
            timestamp: '1700000000',
            isCellbase: false,
            typeCalls: [],
            lockCalls: [],
            protocolActions: [
              {
                protocol: 'dao',
                protocolName: 'Nervos DAO',
                action: 'withdraw_request',
                metadata: { capacity: '9007199254740993', depositBlock: '19695550' },
              },
            ],
            participants: [
              {
                address: 'ckt1qyq9sampleaddress0000000000000000000000000',
                ckbDelta: '0',
                usedDelta: '0',
                itemDeltas: [],
                tags: 8,
              },
            ],
            // every party counted and named, as the route states them (lane feed)
            participantCount: 1,
            partyIds: [[`0x${'0a'.repeat(20)}`, 8]],
            feePayer: null,
            items: [],
          },
        ],
        total: 1,
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/activities'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain(
      'dao:withdraw_request capacity=9007199254740993 depositBlock=19695550'
    );
  });

  it('writes "-" for an activity with no party, not an invented 0 CKB or an empty address', async () => {
    vi.mocked(api.getActivitySummary24h).mockResolvedValue({
      // re-pinned on purpose (lane cd-fixes-controls, SHOULD-5): one activity of one kind
      activityCount: 1,
      kindCounts: { dao: 0, token: 0, object: 0, identity: 0, protocol: 0, script: 1, ckb: 0 },
      coinbaseCount: 0,
      uniqueAddressCount: 0,
      totalCkbMoved: '0',
      // the route lists the calls of the transactions it counts (the third read's T NOTE-4: it
      // said 1 transactions with a call beside no call)
      scriptCounts: [{ codeHash: `0x${'3a'.repeat(32)}`, hashType: 'type', name: null, count: 1 }],
      scriptCalls: 1,
      scriptRest: null,
      protocolActionCounts: {},
      hoursCovered: 24,
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: `0x${'c'.repeat(64)}`,
            blockNumber: 7,
            txIndex: 1,
            timestamp: '1700000000',
            isCellbase: false,
            typeCalls: [],
            lockCalls: [],
            protocolActions: [
              { protocol: 'utxoswap', protocolName: 'UTXOSwap', action: 'swap', metadata: {} },
            ],
            participants: [],
            // no party, counted and named (lane feed)
            participantCount: 0,
            partyIds: [],
            feePayer: null,
            items: [],
          },
        ],
        total: 1,
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/activities'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });

    const row = result.body.split('\n').find((line) => line.includes('0xcccccccc'));
    expect(row).toBeDefined();
    const cells = (row as string).split('|').map((c) => c.trim());
    // re-pinned on purpose (lane feed, the lead's F2): the party columns are the first drawn
    // party's, after the parties counted and drawn (they were `address`, second, and `ckbDelta`)
    // | timestamp | txHash | blockNumber | kind | participants | drawn | firstDrawnParty | firstDrawnCkbDelta | detail |
    expect(cells[5]).toBe('0');
    expect(cells[6]).toBe('0');
    expect(cells[7]).toBe('-');
    expect(cells[8]).toBe('-');
  });

  // Lane feed (ruling 14 of gate P; the lead's F2): a feed row draws some of its parties, so the
  // agent view counts every party from the route's `participantCount`, names the party it lists as
  // the first one the row draws, and says where every party is read
  it('counts every party from the route and names its listed party as the first one drawn', async () => {
    vi.mocked(api.getActivitySummary24h).mockResolvedValue({
      // the summary as the route states it (resync/int: the kinds counted by `kindCounts`)
      activityCount: 1,
      kindCounts: { dao: 0, token: 0, object: 0, identity: 0, protocol: 0, script: 0, ckb: 1 },
      coinbaseCount: 0,
      uniqueAddressCount: 770,
      totalCkbMoved: '0',
      scriptCounts: [],
      scriptCalls: 0,
      scriptRest: null,
      protocolActionCounts: {},
      hoursCovered: 24,
    });
    const party = (i: number) => ({
      address: `ckt1qyq9party${String(i).padStart(4, '0')}0000000000000000000000000`,
      lockHash: `0x${String(i).padStart(64, '0')}`,
      lockHashPrefix: null,
      roles: [],
      ckbDelta: i === 0 ? '-500000000000' : '100000000000',
      usedDelta: '0',
      itemDeltas: [],
      tags: 0,
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: `0x${'d'.repeat(64)}`,
            blockNumber: 125,
            txIndex: 1,
            timestamp: '1700000000',
            isCellbase: false,
            typeCalls: [],
            lockCalls: [],
            protocolActions: [],
            // re-pinned on purpose (lane feed, part 4): a row of 770 parties with no fee payer
            // draws the five largest CKB changes alone (it drew six)
            participants: [0, 1, 2, 3, 4].map(party),
            participantCount: 770,
            partyIds: Array.from({ length: 770 }, (_, i) => [party(i).lockHash, 0]),
            feePayer: null,
            items: [],
          },
        ],
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/activities'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    const lines = result.body.split('\n');
    const head = lines.find((line) => line.startsWith('| timestamp'))!;
    const row = lines.find((line) => line.includes('0xdddddddd'))!;
    const cell = (name: string) => {
      const names = head.split('|').map((c) => c.trim());
      return row.split('|').map((c) => c.trim())[names.indexOf(name)];
    };
    expect(cell('participants')).toBe('770');
    expect(cell('drawn')).toBe('5');
    expect(cell('firstDrawnParty')).toBe('ckt1qyq9pa...00000000');
    expect(cell('firstDrawnCkbDelta')).toBe('-500000000000');
    // re-pinned on purpose (lane feed, part 4): a row draws no party for moving an item, and the
    // detail is the row's stated item
    expect(result.body).toContain(
      "firstDrawnParty is the first of the parties a row draws: every party of a row of at most six; beyond six, the five largest CKB changes and the fee payer. detail names the row's first item as the route states it from every party: its movement and, for a token, its amount moved. Every party of a transaction, with its change, is on its page, /tx/{txHash}."
    );
  });

  // Lane feed, part 4: the detail is the row's first item as the route states it from every party
  // (its movement, a token's amount moved), not a drawn party's delta: none of the drawn moved it
  it('details a token row by its stated item, which none of its drawn parties moved', async () => {
    vi.mocked(api.getActivitySummary24h).mockResolvedValue({
      // the summary as the route states it (resync/int: the kinds counted by `kindCounts`)
      activityCount: 1,
      kindCounts: { dao: 0, token: 1, object: 0, identity: 0, protocol: 0, script: 0, ckb: 0 },
      coinbaseCount: 0,
      uniqueAddressCount: 300,
      totalCkbMoved: '0',
      scriptCounts: [],
      scriptCalls: 0,
      scriptRest: null,
      protocolActionCounts: {},
      hoursCovered: 24,
    });
    const party = (i: number) => ({
      address: `ckt1qyq9party${String(i).padStart(4, '0')}0000000000000000000000000`,
      lockHash: `0x${String(i).padStart(64, '0')}`,
      lockHashPrefix: null,
      roles: [],
      ckbDelta: `-${9 - i}00000000000`,
      usedDelta: '0',
      itemDeltas: [],
      tags: 0,
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: `0x${'e'.repeat(64)}`,
            blockNumber: 126,
            txIndex: 1,
            timestamp: '1700000000',
            isCellbase: false,
            typeCalls: [],
            lockCalls: [],
            protocolActions: [],
            participants: [0, 1, 2, 3, 4].map(party),
            participantCount: 300,
            partyIds: Array.from({ length: 300 }, (_, i) => [party(i).lockHash, 0]),
            feePayer: null,
            items: [
              {
                kind: 'token',
                typeScriptHash: `0x${'7e'.repeat(32)}`,
                symbol: 'USDC',
                decimals: 6,
                movement: 'burn',
                amount: '1234567890123456789012345678901',
                parties: 295,
              },
            ],
          },
        ],
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/activities'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    const lines = result.body.split('\n');
    const head = lines.find((line) => line.startsWith('| timestamp'))!;
    const row = lines.find((line) => line.includes('0xeeeeeeee'))!;
    const cell = (name: string) => {
      const names = head.split('|').map((c) => c.trim());
      return row.split('|').map((c) => c.trim())[names.indexOf(name)];
    };
    expect(cell('kind')).toBe('token');
    expect(cell('detail')).toBe('USDC burn amount=1234567890123456789012345678901');
  });

  // READ-O O5: a row's stated identity is written by the name its item carries, as the pages write
  // it (it wrote `identity 0xe8f5…`); an item with no name keeps the standard and the id
  it.each([
    ['kingdom.bit', 'kingdom.bit transfer'],
    [null, '.bit 0xe8f5119c...f6354b09 transfer'],
  ])('details an identity row by its stated item named %s', async (name, detail) => {
    vi.mocked(api.getActivitySummary24h).mockResolvedValue({
      activityCount: 1,
      kindCounts: { dao: 0, token: 0, object: 0, identity: 1, protocol: 0, script: 0, ckb: 0 },
      coinbaseCount: 0,
      uniqueAddressCount: 2,
      totalCkbMoved: '0',
      scriptCounts: [],
      scriptCalls: 0,
      scriptRest: null,
      protocolActionCounts: {},
      hoursCovered: 24,
    });
    const party = (i: number) => ({
      address: `ckt1qyq9party${String(i).padStart(4, '0')}0000000000000000000000000`,
      lockHash: `0x${String(i).padStart(64, '0')}`,
      lockHashPrefix: null,
      roles: [],
      ckbDelta: `-${9 - i}00000000`,
      usedDelta: '0',
      itemDeltas: [],
      tags: 0,
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: `0x${'d'.repeat(64)}`,
            blockNumber: 127,
            txIndex: 1,
            timestamp: '1700000000',
            isCellbase: false,
            typeCalls: [],
            lockCalls: [],
            protocolActions: [],
            participants: [0, 1].map(party),
            participantCount: 2,
            partyIds: [0, 1].map((i) => [party(i).lockHash, 0]),
            feePayer: null,
            items: [
              {
                kind: 'identity',
                standard: 'dotbit',
                identityId: '0xe8f5119c78e133ebd2d15133fdf39e78f6354b09',
                name,
                movement: 'transfer',
                parties: 2,
              },
            ],
          },
        ],
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/activities'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    const lines = result.body.split('\n');
    const head = lines.find((line) => line.startsWith('| timestamp'))!;
    const row = lines.find((line) => line.includes('0xdddddddd'))!;
    const names = head.split('|').map((c) => c.trim());
    expect(row.split('|').map((c) => c.trim())[names.indexOf('detail')]).toBe(detail);
  });

  it('names a lock party without an address by its lock hash in the activities table', async () => {
    // A Lock participant whose lock script the store does not know encodes to
    // no address; the API sends its lock hash instead.
    const lockHash = `0x${'5'.repeat(64)}`;
    vi.mocked(api.getActivitySummary24h).mockResolvedValue({
      // re-pinned on purpose (lane cd-fixes-controls, SHOULD-5): one activity of one kind
      activityCount: 1,
      kindCounts: { dao: 0, token: 0, object: 0, identity: 0, protocol: 0, script: 0, ckb: 1 },
      coinbaseCount: 0,
      uniqueAddressCount: 1,
      totalCkbMoved: '0',
      scriptCounts: [],
      scriptCalls: 0,
      scriptRest: null,
      protocolActionCounts: {},
      hoursCovered: 24,
    });
    vi.mocked(api.getGlobalActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: `0x${'b'.repeat(64)}`,
            blockNumber: 124,
            txIndex: 0,
            timestamp: '1700000000',
            isCellbase: false,
            typeCalls: [],
            lockCalls: [],
            protocolActions: [
              {
                protocol: 'dao',
                protocolName: 'Nervos DAO',
                action: 'deposit',
                metadata: { capacity: '10000000000' },
              },
            ],
            participants: [
              {
                address: null,
                lockHash,
                lockHashPrefix: null,
                roles: [],
                ckbDelta: '-10000000000',
                usedDelta: '0',
                itemDeltas: [],
                tags: 8,
              },
            ],
            // every party counted and named, as the route states them (lane feed)
            participantCount: 1,
            partyIds: [[lockHash.slice(0, 42), 8]],
            feePayer: lockHash,
            items: [],
          },
        ],
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/activities'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain(`${lockHash.slice(0, 10)}...${lockHash.slice(-8)}`);
  });

  it('fails fast on invalid limit query param', async () => {
    await expect(
      renderMarkdownPage({
        page: parseMarkdownSourcePath('/blocks'),
        searchParams: new URLSearchParams('limit=0'),
        origin: 'http://localhost:3000',
      })
    ).rejects.toEqual(expect.objectContaining<Partial<MarkdownRenderError>>({ status: 400 }));
  });

  it('renders miner distribution chart markdown', async () => {
    vi.mocked(api.getMinerAddressDistributionChart).mockResolvedValue({
      title: 'Miner Distribution',
      totalBlocks: 100,
      restBlocks: 58,
      windowDays: 7,
      fromDate: '2026-07-23',
      toDate: '2026-07-29',
      data: [
        {
          minerLockHash: `0x${'d'.repeat(64)}`,
          address: `0x${'d'.repeat(64)}`,
          minerName: 'ExampleMiner',
          blocksMined: 42,
          percentage: '42%',
        },
      ],
    });

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/charts/miner-address-distribution'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# Chart miner-address-distribution');
    expect(result.body).toContain('ExampleMiner');
    expect(result.body).toContain('Total blocks: 100');
  });

  // Lane rd/api-lock-names, L S5: a code hash alone names no script. The view of
  // /script/{codeHash} with no hashType asked lists the pairs on it, as the HTML page does; it
  // asked the lookup by `type` alone and wrote that pair as the script.
  it('lists the pairs on a code hash asked without a hash type, guessing none', async () => {
    const codeHash = `0x${'9b'.repeat(32)}`;
    vi.mocked(api.lookupScripts).mockResolvedValue({
      [`${codeHash}:type`]: {
        codeHash,
        hashType: 'type',
        name: 'Default Lock',
        nameBy: null,
        scriptKind: 'lock',
        liveCellsCount: 7,
        cellsCount: 9,
        ownedCapacitySum: '700',
      },
      [`${codeHash}:data1`]: {
        codeHash,
        hashType: 'data1',
        name: 'Default Lock',
        nameBy: 'data1',
        scriptKind: 'lock',
        liveCellsCount: 2,
        cellsCount: 2,
        ownedCapacitySum: '200',
      },
    } as any);

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath(`/script/${codeHash}`),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(vi.mocked(api.lookupScripts)).toHaveBeenCalledWith(
      ['type', 'data', 'data1', 'data2'].map((hashType) => ({ codeHash, hashType }))
    );
    expect(vi.mocked(api.getCodeCell)).not.toHaveBeenCalled();
    expect(result.body).toContain(
      'A code hash alone names no script: a script is its code hash and its hash type.'
    );
    expect(result.body).toContain(
      '| hashType | name | nameBy | scriptKind | liveCellsCount | cellsCount | ownedCapacitySum |'
    );
    expect(result.body).toContain('| type | Default Lock | - | lock | 7 | 9 | 700 |');
    expect(result.body).toContain('| data1 | Default Lock | data1 | lock | 2 | 2 | 200 |');
    expect(result.body).not.toContain('queryHashType');
  });

  // lane exactness, part A2 (the routes review's N8): a chart's columns are named with its axes, so the two duration
  // charts, which the routes send in whole ms, say so (a reader got 14418000 under "value")
  // lane exactness, part A2 (the routes review's S2): the DAO's live cells are one figure under one name, its two
  // parts beside it, as the DAO page states them (the view wrote the legacy activeDeposits, which
  // counts the withdrawal requests too)
  it('states the DAO’s live cells once, as deposits and withdrawal requests', async () => {
    vi.mocked(api.getDaoStatistics).mockResolvedValue({
      totalDeposited: '1300000000000',
      totalDepositedCkb: '13000',
      totalDepositors: 3,
      depositCellsCount: 9,
      withdrawalRequestCellsCount: 4,
      liveCellsCount: 13,
      totalCompensationPaid: '0',
      totalCompensationPaidCkb: '0',
      unclaimedCompensation: '0',
      unclaimedCompensationCkb: '0',
      averageDepositDays: null,
      estimatedApc: '2.10',
    } as never);
    vi.mocked(api.getDaoDeposits).mockResolvedValue(
      pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null }) as never
    );
    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/dao'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(result.status).toBe(200);
    expect(result.body).toContain('| depositCellsCount | 9 |');
    expect(result.body).toContain('| withdrawalRequestCellsCount | 4 |');
    expect(result.body).toContain('| liveCellsCount | 13 |');
    expect(result.body).not.toContain('activeDeposits');
  });

  it('names a chart’s columns by its axes: the durations in milliseconds', async () => {
    vi.mocked(api.getEpochTimeLengthChart).mockResolvedValue({
      title: 'Epoch Time Length',
      yAxisLabel: 'Milliseconds',
      y2AxisLabel: 'Blocks',
      data: [{ date: '12000', value: '14418000', value2: '1800' }],
    } as never);
    vi.mocked(api.getAverageBlockTimeChart).mockResolvedValue({
      title: 'Average Block Time',
      yAxisLabel: 'Milliseconds',
      data: [{ date: '2026-11-18', value: '9955' }],
    } as never);
    const epochs = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/charts/epoch-time-length'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(epochs.body).toContain('| date | value (Milliseconds) | value2 (Blocks) |');
    expect(epochs.body).toContain('| 12000 | 14418000 | 1800 |');
    const blocks = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/charts/average-block-time'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(blocks.body).toContain('| date | value (Milliseconds) | value2 |');
  });

  it('renders scripts list markdown with family-level columns', async () => {
    vi.mocked(api.getScripts).mockResolvedValue(
      pagedRead({
        data: [
          {
            codeHash: 'family:default-lock',
            name: 'Default Lock',
            description: 'Default lock family',
            scriptKind: 'lock',
            rfc: null,
            website: null,
            sourceUrl: null,
            decoderType: null,
            network: '',
            hashType: null,
            dataHash: null,
            typeHash: null,
            tag: null,
            deprecated: false,
            isSystem: false,
            codeCellTxHash: null,
            codeCellOutputIndex: null,
            ownedCapacitySum: '1500',
            ownedKnowledgeSum: '900',
            liveCellsCount: 10,
            cellsCount: 14,
          },
        ],
        total: 1,
        limit: 1,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/scripts'),
      searchParams: new URLSearchParams('limit=1'),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# Scripts');
    expect(result.body).toContain(
      '| name | scriptKind | liveCellsCount | cellsCount | ownedCapacitySum |'
    );
    expect(result.body).toContain('| Default Lock | lock | 10 | 14 | 1500 |');
    expect(result.body).not.toContain('family:default-lock');
    expect(result.body).not.toContain('| network |');
  });

  it('renders script detail markdown with family, versions, deployments, and observed references', async () => {
    vi.mocked(api.getScriptFamilyDetail).mockResolvedValue({
      familyId: 'default-lock',
      name: 'Default Lock',
      description: 'Default lock family',
      category: null,
      scriptKind: 'lock',
      website: null,
      liveCellsCount: 10,
      cellsCount: 14,
      ownedCapacitySum: '1500',
      ownedKnowledgeSum: '900',
      versionsCount: 1,
      versions: [
        {
          versionHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
          name: 'Default Lock',
          description: 'Default lock family',
          scriptKind: 'lock',
          website: null,
          deprecated: false,
          canonicalReferenceHash:
            '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
          canonicalHashType: 'type',
          deployedAt: 1700000000000,
          liveCellsCount: 10,
          cellsCount: 14,
          ownedCapacitySum: '1500',
          ownedKnowledgeSum: '900',
          codeCellsLiveCount: 1,
          codeCellsTotal: 1,
          deployments: [
            {
              hashType: 'type',
              typeReferenceHash:
                '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
              dataReferenceHash:
                '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
              codeCellTxHash: '0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
              codeCellOutputIndex: 0,
              deployedAt: 1700000000000,
            },
          ],
          references: [
            {
              referenceHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
              hashType: 'data1',
              liveCellsCount: 6,
              cellsCount: 8,
              ownedCapacitySum: '800',
              ownedKnowledgeSum: '500',
            },
          ],
        },
      ],
      // the family's references as the route sends them (every reference its page lists, with
      // the version each runs): the agent page's Observed References (registry 14, fix round P5)
      references: [
        {
          referenceHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
          hashType: 'data1',
          liveCellsCount: 6,
          cellsCount: 8,
          ownedCapacitySum: '800',
          ownedKnowledgeSum: '500',
          currentVersionHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
        },
      ],
    } as any);
    vi.mocked(api.getScriptUsage).mockResolvedValue({
      name: 'Default Lock',
      cellsCount: 14,
      liveCellsCount: 10,
      capacitySum: '1500',
      ownedCapacitySum: '1500',
      commonKnowledgeSizeSum: '900',
      ownedKnowledgeSum: '900',
      byDeployment: [
        {
          codeHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
          scriptKind: 'lock',
          cellsCount: 14,
          liveCellsCount: 10,
          capacitySum: '1500',
          ownedCapacitySum: '1500',
          commonKnowledgeSizeSum: '900',
          ownedKnowledgeSum: '900',
        },
      ],
    } as any);

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/scripts/Default%20Lock'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# Script Default Lock');
    expect(result.body).toContain('## Family');
    expect(result.body).toContain('default-lock');
    expect(result.body).toContain('## Versions');
    expect(result.body).toContain('## Deployments');
    expect(result.body).toContain('## Observed References');
    expect(result.body).toContain(
      '| 0x709f3fda...cce08649 | 0x709f3fda...cce08649 | data1 | 6 | 8 |'
    );
    expect(result.body).not.toContain('family:default-lock');
    expect(result.body).not.toContain('| isSystem |');
  });

  // Registry 14, fix round P5: the agent page lists the references the family's page lists, a
  // retired Type ID the registry declares included (it runs no version).
  it('lists the declared retired reference of a family with no version among its references', async () => {
    const reference = '0xe305abb02155db4393497ac45377808b7210bee5a0fe9b28f3e793d35714fec2';
    vi.mocked(api.getScriptFamilyDetail).mockResolvedValue({
      familyId: 'bit-account-first-deployment',
      name: '.bit Account (first deployment)',
      description: 'The first mainnet deployment of the .bit AccountCell type.',
      category: null,
      scriptKind: 'type',
      website: null,
      liveCellsCount: 65,
      cellsCount: 138,
      ownedCapacitySum: '1775499940000',
      ownedKnowledgeSum: '1702100000000',
      versionsCount: 0,
      versions: [],
      references: [
        {
          referenceHash: reference,
          hashType: 'type',
          liveCellsCount: 65,
          cellsCount: 138,
          ownedCapacitySum: '1775499940000',
          ownedKnowledgeSum: '1702100000000',
          currentVersionHash: null,
          custody: { class: 'retired' },
        },
      ],
      codeClasses: [],
      history: [],
    } as any);
    vi.mocked(api.getScriptUsage).mockResolvedValue({
      name: '.bit Account (first deployment)',
      cellsCount: 138,
      liveCellsCount: 65,
      capacitySum: '1775499940000',
      ownedCapacitySum: '1775499940000',
      commonKnowledgeSizeSum: '1702100000000',
      ownedKnowledgeSum: '1702100000000',
      byDeployment: [],
    } as any);

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/scripts/.bit%20Account%20(first%20deployment)'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    const references = result.body.slice(result.body.indexOf('## Observed References'));
    expect(references).toContain('| retired | 0xe305abb0...5714fec2 | type | 65 | 138 |');
    expect(references).not.toContain('_No rows_');
  });

  it('writes the hardforks document from the events read alone (H3 R3)', async () => {
    // polish lane H3, fix round 2 (READ-H3-2 R3): the document holds the network and the events,
    // so it reads `/hardforks/events` and never pays for, or fails with, the lanes
    const mirana = {
      id: 'mirana-2021',
      name: 'CKB Edition Mirana',
      shortName: 'Mirana',
      editionYear: 2021,
      activationEpoch: 5414,
      activationDate: '2022-05-10',
      activationBlock: 7087867,
      status: 'activated' as const,
      summary: '',
      resources: [],
    };
    const eventsAnswer = {
      network: 'mainnet',
      tipEpoch: 15383,
      tipBlock: 21137440,
      events: [
        mirana,
        {
          ...mirana,
          id: 'meepo-2024',
          name: 'CKB Edition Meepo',
          shortName: 'Meepo',
          activationEpoch: 12293,
          activationDate: '2025-07-01',
          activationBlock: 16595590,
        },
      ],
      consensusFeatures: [],
    };
    vi.mocked(api.getHardforks).mockRejectedValue(new Error('the lanes failed'));
    vi.mocked(api.getHardforkEvents).mockResolvedValue(eventsAnswer);
    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/hardforks'),
      searchParams: new URLSearchParams(),
      origin: 'https://explorer.example',
    });
    expect(result.status).toBe(200);
    expect(result.body).toContain('## Hardfork Events');
    expect(result.body).toContain(
      '| mirana-2021 | CKB Edition Mirana | activated | 5414 | 7087867 | 2022-05-10 |'
    );
    expect(result.body).toContain(
      '| meepo-2024 | CKB Edition Meepo | activated | 12293 | 16595590 | 2025-07-01 |'
    );
    expect(api.getHardforks).not.toHaveBeenCalled();
  });

  it('returns 404 for unknown chart slug', async () => {
    await expect(
      renderMarkdownPage({
        page: parseMarkdownSourcePath('/charts/not-exists'),
        searchParams: new URLSearchParams(),
        origin: 'http://localhost:3000',
      })
    ).rejects.toEqual(expect.objectContaining<Partial<MarkdownRenderError>>({ status: 404 }));
  });

  it('returns 404 for removed cell age chart slug', async () => {
    await expect(
      renderMarkdownPage({
        page: parseMarkdownSourcePath('/charts/cell-age-vs-used-capacity'),
        searchParams: new URLSearchParams(),
        origin: 'http://localhost:3000',
      })
    ).rejects.toEqual(expect.objectContaining<Partial<MarkdownRenderError>>({ status: 404 }));
  });

  it('renders mnft item detail markdown', async () => {
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      nftId: '0xmnft',
      standard: 'm-nft',
      isLive: true,
      ownerLockHash: '0xowner',
      createdAtBlock: 123,
      tokenIndex: 9,
      characteristicHex: '0x0102',
      configure: 1,
      state: 0,
      txHash: '0xtx',
      outputIndex: 3,
      class: {
        classId: '0xclass',
        issuerId: '0xissuer',
        name: 'Class A',
        description: 'desc',
        renderer: 'renderer:v1',
        total: 100,
        issued: 9,
        configure: 1,
      },
      issuer: {
        issuerId: '0xissuer',
        name: 'Issuer A',
        classCount: 2,
        setCount: 3,
        infoHex: '0x7b7d',
      },
      lifecycle: [],
    } as any);
    vi.mocked(api.getMnftItemActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: '0xtx',
            blockNumber: 123,
            txIndex: 0,
            timestamp: '1700000000',
            actions: ['transfer'],
          },
        ],
        limit: 20,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/objects/mnft/0xmnft'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    // re-pinned on purpose (polish lane Z's fix round, READ-Z Z-5): the token is titled by the one
    // writer of its name, as its page's h1 is ("# mNFT 0xmnft" spelled the standard another way and
    // named neither its class nor its number); its id stays in the Token table
    expect(result.body).toContain('\n# Class A #9\n');
    expect(result.body).not.toContain('Class A\u00a0#9');
    expect(result.body).not.toContain('# mNFT');
    expect(result.body).toContain('| nftId | 0xmnft |');
    expect(result.body).toContain('## Token');
    expect(result.body).toContain('Class A');
    expect(result.body).toContain('Issuer A');
    expect(result.body).toContain('## Activities');
    expect(result.body).toContain('transfer');
    expect(api.getMnftItemActivities).toHaveBeenCalledWith('0xmnft', {
      limit: 20,
      cursor: undefined,
      action: undefined,
    });
  });

  // Polish lane D6, D6-1 (board 12, ask 1, ruled (a)): a Spore object is titled as its page's h1,
  // by the one writer: its collection's name and the number its content states ("# Object
  // 0x0202…0202" named neither); its id stays the table's first row. A DOB's number is its
  // genetics read's; an object with no DOB reads none, and one in no collection reads no cluster.
  it('titles a Spore object by its collection and number, as its page does', async () => {
    const sporeId = `0x${'02'.repeat(32)}`;
    const clusterId = `0x${'77'.repeat(32)}`;
    const object = {
      sporeId,
      txHash: '0xtx',
      outputIndex: 0,
      clusterId,
      contentType: 'dob/0',
      contentSize: 50,
      ownerLockHash: '0xlock',
      ownerAddress: null,
      isLive: true,
      createdAtBlock: 100,
      ownedCapacity: '50000000000',
      ownedKnowledge: '22900000000',
    };
    vi.mocked(api.getSporeObject).mockResolvedValue(object as any);
    vi.mocked(api.getSporeCluster).mockResolvedValue({ clusterId, name: 'Nervape' } as any);
    vi.mocked(api.getObjectGenetics).mockResolvedValue({ number: '2730' } as any);
    const render = () =>
      renderMarkdownPage({
        page: parseMarkdownSourcePath(`/objects/${sporeId}`),
        searchParams: new URLSearchParams(),
        origin: 'http://localhost:3000',
      });
    const numbered = await render();
    expect(numbered.status).toBe(200);
    expect(numbered.body).toContain('\n# Nervape #2,730\n');
    // lane D6's fix round (READ-D6 D5): plain text, read by programs that split on spaces, keeps
    // an ordinary space before the number (a page holds it with a no-break space)
    expect(numbered.body).not.toContain('\u00a0');
    expect(numbered.body).toContain(`| sporeId | ${sporeId} |`);
    expect(api.getSporeCluster).toHaveBeenCalledWith(clusterId);
    expect(api.getObjectGenetics).toHaveBeenCalledWith(sporeId);
    // no number stated: its collection's name
    vi.mocked(api.getObjectGenetics).mockResolvedValue({ number: null } as any);
    expect((await render()).body).toContain('\n# Nervape\n');
    // no DOB and no collection: no genetics or cluster read, "Spore object" as its page's h1
    vi.mocked(api.getObjectGenetics).mockClear();
    vi.mocked(api.getSporeCluster).mockClear();
    vi.mocked(api.getSporeObject).mockResolvedValue({
      ...object,
      clusterId: null,
      contentType: 'image/png',
    } as any);
    expect((await render()).body).toContain('\n# Spore object\n');
    expect(api.getObjectGenetics).not.toHaveBeenCalled();
    expect(api.getSporeCluster).not.toHaveBeenCalled();
  });

  // Re-sync round C, round 2, R1: a class issued from a cell this index reads as no m-NFT issuer
  // has `issuer: null`; the page says so and names the issuer id (it read `item.issuer.issuerId`).
  it('renders mnft item detail markdown whose class has no issuer cell this index reads', async () => {
    vi.mocked(api.getMnftItemDetail).mockResolvedValue({
      nftId: '0xmnft',
      standard: 'm-nft',
      isLive: true,
      ownerLockHash: '0xowner',
      createdAtBlock: 123,
      tokenIndex: 9,
      characteristicHex: '0x0102',
      configure: 1,
      state: 0,
      txHash: '0xtx',
      outputIndex: 3,
      class: {
        classId: '0xclass',
        issuerId: '0xissuer',
        name: 'Class A',
        description: 'desc',
        renderer: 'renderer:v1',
        total: 100,
        issued: 9,
        configure: 1,
      },
      issuer: null,
      lifecycle: [],
    } as any);
    vi.mocked(api.getMnftItemActivities).mockResolvedValue(
      pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/objects/mnft/0xmnft'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain(
      '## Issuer\n\nNo m-NFT issuer cell this index reads; issuer id 0xissuer.'
    );
  });

  it('fails fast on invalid mnft activity action query param', async () => {
    await expect(
      renderMarkdownPage({
        page: parseMarkdownSourcePath('/objects/mnft/0xmnft'),
        searchParams: new URLSearchParams('action=invalid'),
        origin: 'http://localhost:3000',
      })
    ).rejects.toEqual(expect.objectContaining<Partial<MarkdownRenderError>>({ status: 400 }));
  });

  it('renders dotbit item detail markdown', async () => {
    vi.mocked(api.getDotbitItemDetail).mockResolvedValue({
      nftId: '0xdotbit',
      name: 'alice.bit',
      standard: 'dotbit',
      ownerLockHash: '0xowner',
      isLive: false,
      createdAtBlock: 456,
      expiredAt: 1800000000,
      txHash: null,
      outputIndex: null,
    } as any);
    vi.mocked(api.getDotbitItemActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: '0xtx',
            blockNumber: 456,
            txIndex: 0,
            timestamp: '1700000000',
            actions: ['transfer'],
          },
        ],
        limit: 20,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/identities/dotbit/0xdotbit'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# .bit alice.bit');
    expect(result.body).toContain('## Account');
    expect(result.body).toContain('## Activities');
    expect(result.body).toContain('transfer');
    expect(api.getDotbitItemActivities).toHaveBeenCalledWith('0xdotbit', {
      limit: 20,
      cursor: undefined,
      action: undefined,
    });
  });

  it('renders did:ckb item detail markdown', async () => {
    vi.mocked(api.getDidCkbItemDetail).mockResolvedValue({
      nftId: '0xdid',
      name: 'did:alice.ckb',
      standard: 'did_ckb',
      ownerLockHash: '0xowner',
      isLive: false,
      createdAtBlock: 456,
      txHash: null,
      outputIndex: null,
    } as any);
    vi.mocked(api.getDidCkbItemActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: '0xtx',
            blockNumber: 456,
            txIndex: 0,
            timestamp: '1700000000',
            actions: ['transfer'],
          },
        ],
        limit: 20,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/identities/did/0xdid'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# did:ckb did:alice.ckb');
    expect(result.body).toContain('## Identity');
    expect(result.body).toContain('## Activities');
    expect(result.body).toContain('transfer');
    expect(api.getDidCkbItemActivities).toHaveBeenCalledWith('0xdid', {
      limit: 20,
      cursor: undefined,
      action: undefined,
    });
  });

  it('renders .bit Cell item detail markdown', async () => {
    vi.mocked(api.getBitCellItemDetail).mockResolvedValue({
      nftId: '0xbitcell',
      name: 'alice.bit-cell',
      standard: 'bit_cell',
      ownerLockHash: '0xowner',
      isLive: true,
      createdAtBlock: 456,
      expiredAt: 1800000000,
      txHash: '0xtx',
      outputIndex: 3,
    } as any);
    vi.mocked(api.getBitCellItemActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: '0xtx',
            blockNumber: 456,
            txIndex: 0,
            timestamp: '1700000000',
            actions: ['mint'],
          },
        ],
        limit: 20,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/identities/bit-cell/0xbitcell'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# .bit Cell alice.bit-cell');
    expect(result.body).toContain('## Identity');
    expect(result.body).toContain('expiredAt');
    expect(result.body).toContain('## Activities');
    expect(api.getBitCellItemActivities).toHaveBeenCalledWith('0xbitcell', {
      limit: 20,
      cursor: undefined,
      action: undefined,
    });
  });

  // Lane V (protocol drift round): a name of data layout 4 stores its owner and manager as whole
  // lock hashes, and its first byte is the byte as the chain has it. The detail is the API's answer
  // for up1127consent.cell on a real test store (first byte 0x04); its activity carries the
  // indexer's `first_byte_change` (the API's answer for held20.cell's rewrite), written as it is.
  it('renders a .cell name of layout 4 by its first byte and its parties as stored', async () => {
    const { _source, ...detail } = layout4NameDetail;
    expect(_source).toMatch(/^testnet test store/);
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue(detail as any);
    vi.mocked(api.getDotCellItemActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: '0x92c71fca507e458f1053b0ef690527a981d978a5ca324c7085850bc72b3cdcea',
            blockNumber: 9,
            txIndex: 1,
            timestamp: '1790044200000',
            actions: ['first_byte_change'],
          },
        ],
        limit: 20,
        hasMore: false,
        nextCursor: null,
      }) as any
    );
    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath(
        '/identities/dotcell/0xac6a428172e92e0def5062bd3bdb130370d70040'
      ),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(result.status).toBe(200);
    expect(result.body).toContain('| layoutVersion | 4 |');
    expect(result.body).toContain('| firstByte | 0x04 |');
    const whole = '0x58e6c6f873af57732daae458be3c56c2c847b14123b09908c29da905e754fc42';
    expect(result.body).toContain(`| ownerAsStored | ${whole} |`);
    expect(result.body).toContain(`| managerAsStored | ${whole} |`);
    expect(result.body).toContain(`| ownerLockHash | ${whole} |`);
    expect(result.body).toContain(`| ownerAddress | ${detail.owner.address} |`);
    expect(result.body).toContain('| first_byte_change |');
    // a layout 4 party with no lock hash is the API contradicting itself
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
      ...detail,
      owner: { ...detail.owner, lockHash: null, address: null },
    } as any);
    await expect(
      renderMarkdownPage({
        page: parseMarkdownSourcePath(
          '/identities/dotcell/0xac6a428172e92e0def5062bd3bdb130370d70040'
        ),
        searchParams: new URLSearchParams(),
        origin: 'http://localhost:3000',
      })
    ).rejects.toThrow('up1127consent.cell: its layout 4 owner carries no lock hash');
  });

  it('renders .cell item detail markdown with the owner prefix, never a guessed address', async () => {
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
      identityId: '0x62d71147ac82b83c8531126cacb0d2f072bfd94a',
      label: 'support',
      name: 'support.cell',
      isLive: true,
      createdAtBlock: 18_000_000,
      createdAtTx: `0x${'7'.repeat(64)}`,
      layoutVersion: 3,
      firstByte: '0x03',
      namespaceArgs: `0x${'5'.repeat(64)}`,
      expiredAt: 1_821_507_678,
      state: 'active',
      graceEndsAt: 1_824_099_678,
      owner: {
        // Unresolved: this prefix belongs to a lock never seen on chain.
        hashPrefix: '0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019',
        lockHash: null,
        address: null,
        lockScriptName: null,
      },
      // re-pinned on purpose (lane P2's third round, item 12): a party's lock is read off its address by the one decision, so the fixture's address is a real one (it was a made-up string)
      manager: {
        hashPrefix: '0x57d926a44d83fc13b21ce037b1e31f4223e3c867',
        lockHash: '0x57d926a44d83fc13b21ce037b1e31f4223e3c867cfa3f60e1324d5bfd5cd742d',
        address: ckbAddress({
          codeHash: DEFAULT_LOCK_CODE_HASH,
          args: '0x' + '57'.repeat(20),
          network: 'ckt',
        }),
        lockScriptName: 'SECP256K1_BLAKE160',
      },
      sale: null,
      records: [],
      recordsHash: `0x${'0'.repeat(64)}`,
      nextId: '0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019',
      parent: null,
      children: [],
      childrenHasMore: false,
      childrenNextCursor: null,
      liveOutPoint: { txHash: `0x${'7'.repeat(64)}`, index: 0 },
    } as any);
    vi.mocked(api.getDotCellItemActivities).mockResolvedValue(
      pagedRead({
        data: [
          {
            txHash: '0xtx',
            blockNumber: 18_000_001,
            txIndex: 0,
            timestamp: '1700000000',
            actions: ['mint'],
          },
        ],
        limit: 20,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath(
        '/identities/dotcell/0x62d71147ac82b83c8531126cacb0d2f072bfd94a'
      ),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# .cell support.cell');
    expect(result.body).toContain('## Name');
    expect(result.body).toContain('ownerHashPrefix');
    // lane V: a layout 3 name stores its parties as their 20 bytes, and says its first byte
    expect(result.body).toContain('| firstByte | 0x03 |');
    expect(result.body).toContain('| ownerAsStored | 0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019 |');
    expect(result.body).toContain(
      '| managerAsStored | 0x57d926a44d83fc13b21ce037b1e31f4223e3c867 |'
    );
    // lane P2's third round (item 12): the manager's lock in the page's words, the decision's
    expect(result.body).toContain('| managerLock | SECP256K1_BLAKE160 |');
    expect(result.body).toContain('0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019');
    expect(result.body).toContain('## Activities');
    // protocol drift round, lane U: a name read since its creation has no unread mark
    expect(result.body).toContain('| unread | - |');
    // a name this explorer has not read since a block says so, and has no live out point
    const read = await api.getDotCellItemDetail('0x62d71147ac82b83c8531126cacb0d2f072bfd94a');
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
      ...read,
      liveOutPoint: null,
      unread: {
        blockNumber: 23_206_788,
        txIndex: 1,
        txHash: `0x${'13'.repeat(32)}`,
        cells: [
          {
            txHash: `0x${'13'.repeat(32)}`,
            outputIndex: 0,
            protocolCode: 9,
            protocol: '.cell name',
            reasonCode: 22,
            detail: 5,
            reason: 'dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)',
          },
        ],
      },
    });
    const frozen = await renderMarkdownPage({
      page: parseMarkdownSourcePath(
        '/identities/dotcell/0x62d71147ac82b83c8531126cacb0d2f072bfd94a'
      ),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(frozen.body).toContain(
      `| unread | not read since block 23206788, transaction 0x${'13'.repeat(32)} |`
    );
    expect(frozen.body).toContain('| liveOutPoint | - |');
    expect(api.getDotCellItemActivities).toHaveBeenCalledWith(
      '0x62d71147ac82b83c8531126cacb0d2f072bfd94a',
      {
        limit: 20,
        cursor: undefined,
        action: undefined,
      }
    );
  });

  it('says when the .cell sub-names listed are only the first page', async () => {
    const childId = '0x2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e';
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
      identityId: '0x62d71147ac82b83c8531126cacb0d2f072bfd94a',
      label: 'support',
      name: 'support.cell',
      isLive: true,
      createdAtBlock: 18_000_000,
      createdAtTx: `0x${'7'.repeat(64)}`,
      layoutVersion: 3,
      firstByte: '0x03',
      namespaceArgs: `0x${'5'.repeat(64)}`,
      expiredAt: 1_821_507_678,
      state: 'active',
      graceEndsAt: 1_824_099_678,
      owner: {
        hashPrefix: '0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019',
        lockHash: null,
        address: null,
        scriptName: null,
      },
      manager: {
        hashPrefix: '0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019',
        lockHash: null,
        address: null,
        scriptName: null,
      },
      sale: null,
      records: [],
      recordsHash: `0x${'0'.repeat(64)}`,
      nextId: '0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019',
      parent: null,
      children: [{ identityId: childId, label: 'blog.support', name: 'blog.support.cell' }],
      childrenHasMore: true,
      childrenNextCursor: childId,
      liveOutPoint: { txHash: `0x${'7'.repeat(64)}`, index: 0 },
    } as any);
    vi.mocked(api.getDotCellItemActivities).mockResolvedValue(
      pagedRead({
        data: [],
        limit: 20,
        hasMore: false,
        nextCursor: null,
      }) as any
    );

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath(
        '/identities/dotcell/0x62d71147ac82b83c8531126cacb0d2f072bfd94a'
      ),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('blog.support.cell');
    expect(result.body).toContain('| childrenHasMore | true |');
    expect(result.body).toContain(`| childrenNextCursor | ${childId} |`);
  });

  it('renders peers markdown with the reachability caveat when the crawler is off', async () => {
    vi.mocked(api.getNetworkSummary).mockResolvedValue({
      enabled: false,
      hasData: false,
      lastRound: null,
      activeRound: null,
    });

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/network'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# Peers');
    expect(result.body).toContain('advertised candidate is not verified');
    expect(result.body).toContain('Crawler disabled');
    expect(result.body).toContain('/network/summary');
  });

  it('renders peers markdown with last-round stats when crawl data exists', async () => {
    vi.mocked(api.getNetworkSummary).mockResolvedValue({
      enabled: true,
      hasData: true,
      lastRound: {
        roundId: 5,
        startedAt: 0,
        finishedAt: 1700000000,
        candidatePeers: 2,
        verifiedRetainedPeers: 2,
        reachablePeers: 1,
        verifiedUnavailablePeers: 1,
        exhaustedCandidates: 1,
        addressAttempts: 2,
        nonSuccessfulAddressAttempts: 1,
        foreignPeers: 0,
        malformedAddresses: 0,
        newVerifiedPeers: 0,
        peerOutcomes: {
          sameNetworkIdentified: 1,
          exhausted: { withRetainedVerification: 1, withoutRetainedVerification: 0 },
          foreignNetwork: { withRetainedVerification: 0, withoutRetainedVerification: 0 },
        },
        addressObservations: {
          dialRequestFailed: 1,
          noAuthenticatedSessionBeforeDeadline: 0,
          authenticatedSessionWithoutIdentifyBeforeDeadline: 0,
          malformedIdentify: 0,
          foreignNetwork: 0,
          sameNetworkIdentified: 1,
        },
        discovery: {
          validNodesMessages: 1,
          validResponseMessages: 1,
          validAnnounceMessages: 0,
          malformedMessages: 0,
          unexpectedMessages: 0,
          normalizedAdvertisedAddresses: 2,
          rejectedAdvertisedAddresses: 0,
        },
        localObserver: null,
        directSessionObservations: { observerInitiated: 0, peerInitiated: 0 },
      },
      activeRound: null,
    });

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/network'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('## Last Round');
    expect(result.body).toContain('reachablePeers');
    expect(result.body).toContain('| verifiedRetainedPeers | 2 |');
    expect(result.body).not.toContain('totalKnown');
  });

  it('renders tx detail markdown with witness summary', async () => {
    const hash = `0x${'1'.repeat(64)}`;
    vi.mocked(api.getTransactionDetail).mockResolvedValue({
      hash,
      status: 'committed',
      blockNumber: 100,
      blockHash: `0x${'2'.repeat(64)}`,
      index: 0,
      inputsCount: 1,
      outputsCount: 1,
      fee: '1000',
      feeRate: '500',
      txSize: 222,
      cycles: 333,
      isCellbase: false,
      timestamp: '2026-02-20T16:46:12Z',
      confirmations: 4,
      inputsCapacity: '10000000000',
      outputsCapacity: '9999999000',
      inputsCommonKnowledgeSize: '100',
      outputsCommonKnowledgeSize: '90',
      inputs: [],
      outputs: [],
      witnesses: ['0x1b00000010000000160000001600000006000000112205000000aa', '0x64617301020304'],
      witnessesAvailable: true,
    } as any);
    vi.mocked(api.getTransactionLifecycle).mockResolvedValue({
      hash,
      phase: 'committed',
      proposalId: '0x01',
      proposedIn: null,
      committedIn: null,
      commitmentDistance: null,
      commitmentWindow: { close: 2, far: 10 },
      isCellbase: false,
      confirmations: 4,
    } as any);
    vi.mocked(api.getTransactionCellDeps).mockResolvedValue([]);

    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath(`/tx/${hash}`),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });

    expect(result.status).toBe(200);
    expect(result.body).toContain('# Transaction');
    expect(result.body).toContain('## Witnesses');
    expect(result.body).toContain('## Witness Inference');
    expect(result.body).toContain('WitnessArgs');
    expect(result.body).toContain('DASWitness');
    expect(result.body).toContain('extra_witnesses');
    expect(result.body).toContain('| index | role | bytes | deterministicKind | heuristics |');

    vi.mocked(api.getTransactionDetail).mockResolvedValue({
      ...(await vi.mocked(api.getTransactionDetail).mock.results[0].value),
      witnesses: [],
      witnessesAvailable: false,
    } as any);
    const unavailable = await renderMarkdownPage({
      page: parseMarkdownSourcePath(`/tx/${hash}`),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(unavailable.body).toContain('| witnessesCount | — |');
    expect(unavailable.body).toContain('| witnessesAvailable | false |');
  });

  it('says a pending tx is pending instead of printing undefined (TX-06, #11)', async () => {
    const hash = `0x${'3'.repeat(64)}`;
    // The API omits every unindexed key; it never sends null for them.
    vi.mocked(api.getTransactionDetail).mockResolvedValue({
      hash,
      status: 'pending',
      pendingSince: '2026-03-12T12:00:00Z',
      inputsCount: 1,
      outputsCount: 1,
      fee: '1000',
      feeRate: null,
      txSize: null,
      cycles: null,
      cyclesStatus: 'pending',
      isCellbase: false,
      inputs: [],
      outputs: [],
      scriptGroups: [],
      witnessDetails: [],
      witnesses: [],
      witnessesAvailable: false,
    } as any);
    vi.mocked(api.getTransactionLifecycle).mockResolvedValue({
      hash,
      phase: 'pending',
      proposalId: '0x03',
      proposedIn: null,
      committedIn: null,
      commitmentDistance: null,
      commitmentWindow: null,
      isCellbase: false,
      confirmations: 0,
    } as any);
    vi.mocked(api.getTransactionCellDeps).mockResolvedValue([]);
    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath(`/tx/${hash}`),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(result.body).toContain('| status | pending |');
    expect(result.body).toContain('| blockNumber | pending |');
    expect(result.body).toContain('| confirmations | pending |');
    expect(result.body).not.toContain('not indexed');
    expect(result.body).not.toContain('undefined');
  });

  it('renders an uncle through its including block (BA-10)', async () => {
    vi.mocked(api.getBlockUncle).mockResolvedValue(blockUncle);
    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/blocks/8775638/uncles/0'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(api.getBlockUncle).toHaveBeenCalledWith('8775638', 0);
    expect(result.status).toBe(200);
    expect(result.body).toContain('# Uncle 8775637');
    expect(result.body).toContain('included by block 8775638 as its uncle 0');
    expect(result.body).toContain(`| canonicalAtHeight | ${blockUncle.canonicalAtHeight.hash} |`);
    // R6 (lane J): the header's exact time beside its date.
    expect(result.body).toContain(`| timestampMs | ${blockUncle.timestampMs} |`);
    const bad = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/blocks/8775638/uncles/x'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    expect(bad.status).toBe(404);
  });

  // Polish batch 4, lane Q (closing P1-2; READ-Q Q1): the block's proposals say what the page's
  // rows say: every transaction an id names, its block, inside or outside the window, and the
  // other block's proposal it was committed on.
  it('states every transaction each proposal names, inside or outside its window and on which proposal', async () => {
    const tx = `0xa21571e8f05e6f328512${'fa'.repeat(22)}`;
    const twin = `0xa21571e8f05e6f328512${'fb'.repeat(22)}`;
    const third = `0xa21571e8f05e6f328512${'fc'.repeat(22)}`;
    vi.mocked(api.getBlock).mockResolvedValue({ number: 21_120_342 } as any);
    vi.mocked(api.getBlockFeeStats).mockResolvedValue({} as any);
    vi.mocked(api.getTransactions).mockResolvedValue(
      pagedRead({ data: [], total: 0, limit: 20, hasMore: false, nextCursor: null })
    );
    vi.mocked(api.getBlockProposals).mockResolvedValue(
      proposalsAnswer(21_120_342, [
        {
          proposalIndex: 2,
          proposalId: '0xa21571e8f05e6f328512',
          commitments: [
            {
              txHash: tx,
              blockNumber: 21_120_342,
              inWindow: false,
              committedOn: { blockNumber: 21_120_340, uncle: null },
            },
            { txHash: twin, blockNumber: 21_120_345, inWindow: true, committedOn: null },
            {
              txHash: third,
              blockNumber: 21_120_356,
              inWindow: false,
              committedOn: {
                blockNumber: 21_120_354,
                uncle: { number: 21_120_353, hash: `0x${'35'.repeat(32)}` },
              },
            },
          ],
          uncle: { number: 21_120_340, hash: `0x${'23'.repeat(32)}` },
        },
      ])
    );
    const result = await renderMarkdownPage({
      page: parseMarkdownSourcePath('/blocks/21120342'),
      searchParams: new URLSearchParams(),
      origin: 'http://localhost:3000',
    });
    // the window, of the same read as the rows (READ-Q Q2)
    expect(result.body).toContain('Commitment window 21120344 to 21120352, closed.');
    // and the uncle that carried each copy, number and hash (READ-Q Q7)
    expect(result.body).toContain('| proposalIndex | proposalId | uncle | commitments |');
    expect(result.body).toContain(
      `| 2 | 0xa21571e8f05e6f328512 | 21120340 0x${'23'.repeat(32)} | ${tx} in 21120342, outside its window, on block 21120340’s own proposal; ${twin} in 21120345, inside its window; ${third} in 21120356, outside its window, on block 21120354’s proposal, carried by its uncle 21120353 |`
    );
  });
});

// Lane P2's fifth round (item 3): the AI view's ownerLock / managerLock cells read the party
// through the page's one reader, which refuses a party an older API sends (no lockScriptName).
describe('the .cell AI view on an API older than this page', () => {
  it('refuses a party with no lockScriptName by name', async () => {
    const manager = {
      hashPrefix: '0x57d926a44d83fc13b21ce037b1e31f4223e3c867',
      lockHash: '0x57d926a44d83fc13b21ce037b1e31f4223e3c867cfa3f60e1324d5bfd5cd742d',
      address: ckbAddress({
        codeHash: DEFAULT_LOCK_CODE_HASH,
        args: '0x' + '57'.repeat(20),
        network: 'ckt',
      }),
      scriptName: 'SECP256K1_BLAKE160',
    };
    vi.mocked(api.getDotCellItemDetail).mockResolvedValue({
      identityId: '0x62d71147ac82b83c8531126cacb0d2f072bfd94a',
      label: 'support',
      name: 'support.cell',
      isLive: true,
      createdAtBlock: 18_000_000,
      createdAtTx: `0x${'1'.repeat(64)}`,
      // re-pinned (lane V): a layout the API answers (it read 1, which no read knows; the AI view
      // now names each party as its layout stores it, and refuses a layout it does not know)
      layoutVersion: 3,
      firstByte: '0x03',
      namespaceArgs: '0x' + '34'.repeat(20),
      expiredAt: 1900000000,
      state: 'active',
      graceEndsAt: 1902592000,
      owner: manager,
      manager,
      ownerNameCount: 1,
      sale: null,
      records: [],
      recordsHash: `0x${'0'.repeat(64)}`,
      nextId: '0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019',
      parent: null,
      children: [],
      childrenHasMore: false,
      childrenNextCursor: null,
      liveOutPoint: { txHash: `0x${'7'.repeat(64)}`, index: 0 },
    } as any);
    vi.mocked(api.getDotCellItemActivities).mockResolvedValue(
      pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null }) as any
    );
    await expect(
      renderMarkdownPage({
        page: parseMarkdownSourcePath(
          '/identities/dotcell/0x62d71147ac82b83c8531126cacb0d2f072bfd94a'
        ),
        searchParams: new URLSearchParams(),
        origin: 'https://explorer.example',
      })
    ).rejects.toThrow(/the API sends no lockScriptName: it is older than this page/);
  });
});
