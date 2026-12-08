// Readability 2026-11-18, lane B4 (pG) item 5: a feed folds consecutive rows that say the same
// thing into one counted row. This pins what "the same" is (lib/activity-runs.ts) and how runs are
// cut. The rule is the owner's of Gate B (2026-11-19), built by the lists lane P3: what was done and
// the script code called, not the args, not the parties (re-pinned on purpose: B4 compared whole
// scripts with their args and the parties with their roles, which left the live feed unfolded,
// 100 activities 99 rows).
import { describe, expect, it } from 'vitest';
import {
  foldRuns,
  kindCount,
  movesOnlyCkb,
  readWindow,
  runKey,
  runSenders,
  runTokens,
  wholeBlockRows,
  type RunSubject,
} from '@/lib/activity-runs';
import { partyIds } from '@/lib/activity-parties';
import { liveFeeds } from '@/__tests__/utils/live-activities';
import { TAG_INPUT, type GlobalActivity, type PartyId } from '@/lib/api';
import { activityTitleText } from '@/components/activity/activity-row';

/**
 * A party as the route names it (lane feed): its short id, the first 20 bytes of its lock hash, and
 * its tags; a sender by default (the senders bit, `TAG_INPUT`, which a run counts).
 */
const party = (id: string, tags = TAG_INPUT): PartyId => [`0x${id.padStart(40, '0')}`, tags];
const typeCall = (code: string, hashType = 'type') => ({
  typeCodeHash: `0x${code.padStart(64, '0')}`,
  typeHashType: hashType,
});
const lockCall = (code: string, hashType = 'type') => ({
  lockCodeHash: `0x${code.padStart(64, '0')}`,
  lockHashType: hashType,
});
const recognizedType = (code: string, hashType = 'type') => ({
  typeCodeHash: `0x${code.padStart(64, '0')}`,
  typeHashType: hashType,
});

/** A .bit time oracle's update: one script call by one party, the shape that fills a day's feed. */
function oracle(over: Partial<RunSubject> = {}): RunSubject {
  return {
    title: 'Script call',
    txHash: `0x${'aa'.repeat(32)}`,
    blockNumber: 21047791,
    isCellbase: false,
    protocolActions: [],
    typeCalls: [typeCall('3a'), typeCall('9e')],
    lockCalls: [],
    recognizedTypes: [],
    parties: [party('01')],
    tokens: null,
    ...over,
  };
}

describe('runKey: what makes two rows the same', () => {
  it('is equal for rows that differ only in what the folded row does not show', () => {
    // another transaction, another block: amounts, items and times are not in the subject at all
    expect(runKey(oracle({ txHash: `0x${'bb'.repeat(32)}`, blockNumber: 21047785 }))).toBe(
      runKey(oracle())
    );
  });

  it('compares what was done in words: the title as drawn', () => {
    expect(runKey(oracle({ title: 'CKB Transfer' }))).not.toBe(runKey(oracle()));
    // the class mark is part of the title the feed hands over
    expect(runKey(oracle({ title: 'tokens|Token transfer' }))).not.toBe(
      runKey(oracle({ title: 'objects|Token transfer' }))
    );
  });

  // re-pinned on purpose (the third read's Lb NOTE 1, by the rule of the final round's item 1):
  // the actions are a SET of (protocol, action): one deposit against three in one batch did one
  // thing; it was a multiset, which made them two runs
  it('compares what was done as the API names it: the set of protocol actions, not their count or figures', () => {
    const deposit = { protocol: 'dao', action: 'deposit' };
    const request = { protocol: 'dao', action: 'withdraw_request' };
    const dao = (actions: RunSubject['protocolActions']) =>
      runKey(oracle({ title: 'DAO Deposit', typeCalls: [], protocolActions: actions }));
    expect(dao([deposit, request])).not.toBe(dao([deposit]));
    expect(dao([deposit, deposit, deposit])).toBe(dao([deposit]));
    expect(dao([request, deposit])).toBe(dao([deposit, request]));
    expect(dao([deposit, request, deposit])).toBe(dao([request, deposit]));
  });

  // re-pinned on purpose (the lead's final round, item 1): the code is a SET. The owner's rule is
  // "what was done plus the script code": the code that was called, not how many cells carried it
  // (it was a multiset, which cut the live token feed where only the count of one lock's outputs
  // changed)
  it('compares the set of script codes (code hash and hash type), in any order, never the args or the count', () => {
    // the subject carries no args at all: the three oracles' 0x00 / 0x01 / 0x02 are one call
    expect(runKey(oracle({ typeCalls: [typeCall('9e'), typeCall('3a')] }))).toBe(runKey(oracle()));
    expect(runKey(oracle({ typeCalls: [typeCall('3a'), typeCall('5c')] }))).not.toBe(
      runKey(oracle())
    );
    // one code twice is the code: the same set
    expect(runKey(oracle({ typeCalls: [typeCall('3a'), typeCall('3a'), typeCall('9e')] }))).toBe(
      runKey(oracle())
    );
    expect(runKey(oracle({ lockCalls: [lockCall('c1'), lockCall('c1'), lockCall('c1')] }))).toBe(
      runKey(oracle({ lockCalls: [lockCall('c1')] }))
    );
    expect(runKey(oracle({ recognizedTypes: [recognizedType('5e'), recognizedType('5e')] }))).toBe(
      runKey(oracle({ recognizedTypes: [recognizedType('5e')] }))
    );
    // a script is the pair: one code hash referenced by data is another script
    expect(runKey(oracle({ typeCalls: [typeCall('3a', 'data1'), typeCall('9e')] }))).not.toBe(
      runKey(oracle())
    );
    // a lock call is a script too, and a lock is not a type
    expect(runKey(oracle({ lockCalls: [lockCall('c1')] }))).not.toBe(runKey(oracle()));
    expect(runKey(oracle({ typeCalls: [typeCall('9e')], lockCalls: [lockCall('3a')] }))).not.toBe(
      runKey(oracle())
    );
  });

  it('never compares the parties', () => {
    expect(runKey(oracle({ parties: [party('02')] }))).toBe(runKey(oracle()));
    expect(runKey(oracle({ parties: [party('01'), party('02'), party('03')] }))).toBe(
      runKey(oracle())
    );
  });

  it('never folds a row still in the pool, with anything', () => {
    const pending = oracle({ blockNumber: null });
    expect(runKey(pending)).not.toBe(runKey(oracle()));
    expect(runKey(pending)).not.toBe(
      runKey(oracle({ blockNumber: null, txHash: `0x${'cc'.repeat(32)}` }))
    );
  });
});

// The page-phase review's MUST-1 (the P3 follow-up): the fold compared no code for a token, object
// or identity row (an item's type is never a `typeCall`), so rows that ran different code folded.
// The API states each row's recognised type codes (`recognizedTypes`, C7: every type script code
// the indexer recognises that ran, read from the row; it stated `itemTypes`, the items' codes
// only), and the key compares them as it compares the calls.
describe('runKey: the recognised codes that ran', () => {
  // mainnet's sUDT and xUDT, Spore and m-NFT, .bit Cell and did:ckb codes (docs/metadata/scripts)
  const SUDT = recognizedType('5e7a36a77e68eecc013dfa2fe6a23f3b6c344b04005808694ae6dd45eea4cfd5');
  const XUDT = recognizedType(
    '50bd8d6680b8b9cf98b73f3c08faf8b2a21914311954118ad6609be6e78a1b95',
    'data1'
  );
  const SPORE = recognizedType(
    '4a4dce1df3dffff7f8b2cd7dff7303df3b6150c9788cb75dcf6747247132b9f5',
    'data1'
  );
  const MNFT = recognizedType('2b24f0d644ccbdd77bbf86b27c8cca02efa0ad051e447c212636d9ee7acaaec9');
  const BIT_CELL = recognizedType(
    'cfba73b58b6f30e70caed8a999748781b164ef9a1e218424a6fb55ebf641cb33'
  );
  const DID = recognizedType('4a06164dc34dccade5afe3e847a97b6db743e79f5477fa3295acf02849c5984a');
  const row = (title: string, types: RunSubject['recognizedTypes'], n: number) =>
    oracle({
      title,
      typeCalls: [],
      recognizedTypes: types,
      txHash: `0x${String(n).padStart(2, '0').repeat(32)}`,
    });
  const runsOf = (rows: RunSubject[]) => foldRuns(rows, runKey).map((r) => r.length);

  it('makes two token standards side by side two runs', () => {
    expect(
      runsOf([row('tokens: Token transfer', [SUDT], 1), row('tokens: Token transfer', [XUDT], 2)])
    ).toEqual([1, 1]);
  });

  it('makes a Spore and an m-NFT transfer two runs', () => {
    expect(
      runsOf([
        row('objects: Object transfer', [SPORE], 1),
        row('objects: Object transfer', [MNFT], 2),
      ])
    ).toEqual([1, 1]);
  });

  it('makes a .bit Cell and a did:ckb transfer two runs', () => {
    expect(
      runsOf([
        row('identities: Identity transfer', [BIT_CELL], 1),
        row('identities: Identity transfer', [DID], 2),
      ])
    ).toEqual([1, 1]);
  });

  it('makes one standard with two tokens one run: the token is the script’s args, not compared', () => {
    // two transfers of two sUDT tokens: their rows differ only in the items they moved, which
    // the key does not hold (the expanded rows name each token)
    expect(
      runsOf([row('tokens: Token transfer', [SUDT], 1), row('tokens: Token transfer', [SUDT], 2)])
    ).toEqual([2]);
    // a code by its pair, in any order, each once
    expect(runKey(row('t', [SUDT, SPORE], 1))).toBe(runKey(row('t', [SPORE, SUDT], 2)));
    expect(runKey(row('t', [recognizedType('5e', 'data1')], 1))).not.toBe(
      runKey(row('t', [recognizedType('5e')], 2))
    );
    // a recognised code is not an unrecognised call: the same code as a type call is another key
    expect(runKey(row('t', [recognizedType('3a')], 1))).not.toBe(
      runKey(oracle({ title: 't', typeCalls: [typeCall('3a')], recognizedTypes: [] }))
    );
  });

  // C7: a wallet merging its own sUDT cells moves no item, so the item types of before held no
  // code for it, and under one title it folded with a plain CKB transfer. The list holds every
  // recognised code that ran: by the code alone, whatever the title, they are two runs.
  it('keeps a wallet’s sUDT merge apart from a plain CKB transfer by the code that ran', () => {
    expect(
      runsOf([
        row('CKB Transfer', [], 1),
        row('CKB Transfer', [SUDT], 2),
        row('CKB Transfer', [], 3),
      ])
    ).toEqual([1, 1, 1]);
    expect(runsOf([row('Script call', [SUDT], 1), row('Script call', [SUDT], 2)])).toEqual([2]);
  });
});

// Re-pinned on purpose (resync/int, step 2: the owner's word at Gate B): a run counts its SENDERS,
// the parties whose lock is an input's, each once; it counted every party (`runParties`) while the
// stores did not say who sent. Re-pinned again at the merge of lane feed (ruling 14 of gate P): a
// party is the route's short id with its tags, every party of each transaction, drawn or not, and
// it sent where its tags carry the senders bit (`TAG_INPUT`, the API's `sent` of a drawn party);
// it was a party sent in full with its `sent`, named by its lock hash, else its prefix, else its
// address (so a protocol-named party and the same party by its full hash were two).
describe('runSenders: how many parties of a run sent', () => {
  it('counts each sender once across the run, by the short id the route names it by', () => {
    expect(runSenders([oracle(), oracle(), oracle({ parties: [party('02')] })])).toBe(2);
    expect(runSenders([oracle({ parties: [party('01'), party('02')] }), oracle()])).toBe(2);
    // its other tags are not its name: one party in two rows
    expect(
      runSenders([
        oracle({ parties: [party('03', TAG_INPUT | 64)] }),
        oracle({ parties: [party('03')] }),
      ])
    ).toBe(1);
  });

  it('counts no party that did not send: a payee, a party a protocol only named', () => {
    expect(
      runSenders([
        oracle({ parties: [party('01'), party('02', 0), party('1234', 0)] }),
        oracle({ parties: [party('03', 0), party('01')] }),
      ])
    ).toBe(1);
  });

  // the refusal of a party it cannot name moved to where the ids are read (lane feed): every party
  // the route names has its short id, and `partyIds` refuses a row naming fewer than its count
  it('refuses a row that names fewer parties than it counts, with the transaction', () => {
    expect(() =>
      partyIds({ txHash: `0x${'aa'.repeat(32)}`, participantCount: 2, partyIds: [party('01')] })
    ).toThrow(`transaction 0x${'aa'.repeat(32)}: it names 1 of its 2 parties`);
  });

  it('refuses a committed transaction no party of which sent, never counting it as none', () => {
    expect(() => runSenders([oracle(), oracle({ parties: [party('02', 0)] })])).toThrow(
      `transaction 0x${'aa'.repeat(32)}: a committed transaction with no party that sent (every transaction but a cellbase has an input)`
    );
  });

  // an API older than the page states no party ids: refused where they are read
  it('refuses a row that states no party ids: an API older than the page', () => {
    expect(() => partyIds({ txHash: `0x${'aa'.repeat(32)}`, participantCount: 1 })).toThrow(
      'partyIds'
    );
  });

  it('has no sender to count in a cellbase', () => {
    expect(() => runSenders([oracle({ isCellbase: true, parties: [party('c0', 0)] })])).toThrow(
      `transaction 0x${'aa'.repeat(32)}: a cellbase has no sender to count`
    );
  });
});

describe('runKey: a cellbase folds with cellbases only', () => {
  it('never gives a cellbase and a transaction one key, whatever else they share', () => {
    expect(runKey(oracle({ isCellbase: true }))).not.toBe(runKey(oracle()));
    expect(runKey(oracle({ isCellbase: true }))).toBe(
      runKey(oracle({ isCellbase: true, txHash: `0x${'bb'.repeat(32)}` }))
    );
  });
});

describe('runTokens: how many tokens a run of token rows moved (ruling 6 of gate P)', () => {
  const tokens = (...ids: string[]) => ({ title: 'tokens: Token transfer', tokens: ids });
  it('counts each token once across the run, by its type script hash', () => {
    expect(
      runTokens([oracle(tokens('0x7e')), oracle(tokens('0x7e', '0x7f')), oracle(tokens('0x7e'))])
    ).toBe(2);
    expect(runTokens([oracle(tokens('0x7e')), oracle(tokens('0x7e'))])).toBe(1);
  });

  it('counts none on a run of another kind, and refuses a run that mixes the two', () => {
    expect(runTokens([oracle(), oracle()])).toBeNull();
    expect(() => runTokens([oracle(tokens('0x7e')), oracle()])).toThrow(
      `transaction 0x${'aa'.repeat(32)}: a run of token rows holds a row of another kind`
    );
  });
});

describe('foldRuns: consecutive rows with one key', () => {
  const key = (row: string) => row[0];

  it('folds each run of consecutive equal keys, in order, every row once', () => {
    expect(foldRuns(['a1', 'a2', 'b1', 'a3', 'a4', 'a5', 'c1'], key)).toEqual([
      ['a1', 'a2'],
      ['b1'],
      ['a3', 'a4', 'a5'],
      ['c1'],
    ]);
  });

  it('never lets a run cross a row that differs', () => {
    expect(foldRuns(['x1', 'y1', 'z1', 'x2', 'y2', 'z2'], key)).toEqual([
      ['x1'],
      ['y1'],
      ['z1'],
      ['x2'],
      ['y2'],
      ['z2'],
    ]);
  });

  it('folds only what it is given: a page boundary starts a new run', () => {
    const page1 = ['a1', 'a2'];
    const page2 = ['a3', 'b1'];
    expect(foldRuns(page1, key)).toEqual([['a1', 'a2']]);
    expect(foldRuns(page2, key)).toEqual([['a3'], ['b1']]);
    // rows appended to the rows already shown are consecutive with them, and fold with them
    expect(foldRuns([...page1, ...page2], key)).toEqual([['a1', 'a2', 'a3'], ['b1']]);
  });

  it('is empty for no rows', () => {
    expect(foldRuns([], key)).toEqual([]);
  });
});

// Polish 2026-11-26, ruling 3: on an asset's own feed a row that moved that asset never folds. The
// fact is the feed's (`alone`), not a sixth point of the key: the five points do not move.
describe('foldRuns: a row that stands alone (ruling 3)', () => {
  const key = (row: string) => row[0];
  // a row whose name ends in "*" moved the asset the feed is about
  const moved = (row: string) => row.endsWith('*');

  it('draws a moved-this-asset row as its own run, though its key is its neighbours’', () => {
    expect(foldRuns(['a1*', 'a2*', 'a3*'], key, moved)).toEqual([['a1*'], ['a2*'], ['a3*']]);
  });

  it('still folds two rows with one key that did not move it', () => {
    expect(foldRuns(['a1', 'a2', 'b1*', 'b2', 'b3'], key, moved)).toEqual([
      ['a1', 'a2'],
      ['b1*'],
      ['b2', 'b3'],
    ]);
  });

  it('ends the run before it: the rows on either side are not consecutive', () => {
    expect(foldRuns(['a1', 'a2*', 'a3'], key, moved)).toEqual([['a1'], ['a2*'], ['a3']]);
  });

  it('never asks the key of a row that stands alone', () => {
    const asked: string[] = [];
    foldRuns(
      ['a1', 'b1*', 'a2'],
      (row) => {
        asked.push(row);
        return row[0];
      },
      moved
    );
    expect(asked).toEqual(['a1', 'a2']);
  });

  it('folds as before when no row stands alone', () => {
    expect(foldRuns(['a1', 'a2', 'b1'], key, () => false)).toEqual(
      foldRuns(['a1', 'a2', 'b1'], key)
    );
  });
});

// Polish 2026-11-27, the owner's ruling on ask 3 (lane F2): on the home feed the routine calls and
// the transfers alternate, so its rows said one sentence three or four times. There, and only there,
// a routine kind's runs among the rows given are one run (`saidOnce`, here said of every row): it
// holds every row of the key and stands where its first row, the newest, stands; a row that stands
// alone keeps its place and is joined to nothing. The five points of the key do not move, and
// without the option nothing changes.
describe('foldRuns: every kind said once, one run per key (ruling on ask 3)', () => {
  const key = (row: string) => row[0];
  const moved = (row: string) => row.endsWith('*');
  const joined = (rows: string[], alone?: (row: string) => boolean) =>
    foldRuns(rows, key, alone, { saidOnce: () => true });

  it('joins the runs of a key wherever they stand: A B A B A is A, then B, in the order of their newest', () => {
    expect(joined(['a1', 'b1', 'a2', 'b2', 'a3'])).toEqual([
      ['a1', 'a2', 'a3'],
      ['b1', 'b2'],
    ]);
    // the run whose newest row is first stands first
    expect(joined(['b1', 'a1', 'a2', 'b2', 'c1', 'a3'])).toEqual([
      ['b1', 'b2'],
      ['a1', 'a2', 'a3'],
      ['c1'],
    ]);
  });

  it('joins nothing to a row that stands alone, which keeps its place between nothing', () => {
    // an alone row between two runs of A: the two are one run, at A's newest; the row after it
    expect(joined(['a1', 'a2', 'x1*', 'a3'], moved)).toEqual([['a1', 'a2', 'a3'], ['x1*']]);
    // two alone rows of one key are never one run, and each keeps its place among the others
    expect(joined(['a1*', 'b1', 'a2*', 'b2'], moved)).toEqual([['a1*'], ['b1', 'b2'], ['a2*']]);
  });

  it('never asks the key of a row that stands alone', () => {
    const asked: string[] = [];
    foldRuns(
      ['a1', 'b1*', 'a2'],
      (row) => {
        asked.push(row);
        return row[0];
      },
      moved,
      { saidOnce: () => true }
    );
    expect(asked).toEqual(['a1', 'a2']);
  });

  it('holds every row once, in its order within its run', () => {
    const rows = ['a1', 'b1', 'c1', 'a2', 'c2', 'b2', 'a3', 'd1', 'c3'];
    const runs = joined(rows);
    expect(runs.flat().sort()).toEqual([...rows].sort());
    for (const run of runs) expect(run).toEqual(rows.filter((r) => r[0] === run[0][0]));
    expect(runs.map((run) => run[0][0])).toEqual(['a', 'b', 'c', 'd']);
  });

  it('folds consecutive rows only, as before, without the option', () => {
    const rows = ['a1', 'b1', 'a2', 'b2', 'a3'];
    expect(foldRuns(rows, key, undefined, { saidOnce: () => false })).toEqual(rows.map((r) => [r]));
    expect(foldRuns(rows, key, undefined, {})).toEqual(foldRuns(rows, key));
  });
});

// Polish 2026-11-27, the rulings side by side (the lead's correction to lane F2): ruling 2 folds the
// home feed by Gate B's rule, the consecutive fold; ask 3 adds only that a ROUTINE kind is said once
// across the feed, every other row as it is. So `saidOnce` says which rows join their key's one run
// wherever they stand; every other row folds with its neighbours only, as on /activities.
describe('foldRuns: a kind said once beside the consecutive fold (ruling on ask 3)', () => {
  const key = (row: string) => row[0];
  // "t" rows are transfers, folded consecutively; every other key is said once
  const routine = (row: string) => row[0] !== 't';
  const fold = (rows: string[], alone?: (row: string) => boolean) =>
    foldRuns(rows, key, alone, { saidOnce: routine });

  it('joins a routine kind wherever it stands and folds transfers with their neighbours only', () => {
    expect(fold(['t1', 't2', 't3', 'a1', 't4', 'a2', 'a3', 't5', 't6', 'b1', 'a4', 't7'])).toEqual([
      // three transfers one after another: one run, in its place
      ['t1', 't2', 't3'],
      ['a1', 'a2', 'a3', 'a4'],
      // a lone transfer, then two separated from it by a routine call: two runs, each in its place
      ['t4'],
      ['t5', 't6'],
      ['b1'],
      ['t7'],
    ]);
  });

  it('ends a run of transfers at a row that stands alone, and joins the routine rows across it', () => {
    const moved = (row: string) => row.endsWith('*');
    expect(fold(['t1', 'x1*', 't2', 'a1', 'x2*', 'a2'], moved)).toEqual([
      ['t1'],
      ['x1*'],
      ['t2'],
      ['a1', 'a2'],
      ['x2*'],
    ]);
  });
});

// Fix round 1 of the owner's ruling of 2026-12-08 (the lead's watch of the page under the poll,
// 1440 px, 105 s, two runs open: one poll brought each open kind a new member, and its 385 px block
// leapt 400 px to the top while the block the reader had before them dropped 318 px). While the
// reader has a kind said once open, its run is HELD: it stands where the row it is held at stands
// (the member it had newest when the reader opened it), not where its newest member stands now; its
// members are still every row of its key, newest first. Where that row is not among the rows given
// (it left the read), every row given is newer: the run stands last. A consecutive run, and a kind
// not held, stand as before.
describe('foldRuns: a kind said once held where the reader opened it (2026-12-08, fix round 1)', () => {
  const key = (row: string) => row[0];
  // "t" rows are transfers, folded consecutively; every other key is said once
  const routine = (row: string) => row[0] !== 't';
  const fold = (rows: string[], at: Record<string, string>, alone?: (row: string) => boolean) =>
    foldRuns(rows, key, alone, {
      saidOnce: routine,
      held: { at: new Map(Object.entries(at)), id: (row) => row },
    });

  it('stands a held kind where the row it is held at stands, its newer members in it', () => {
    // a2 was the kind's newest when the reader opened it; t1 came in over it, then a3
    expect(fold(['a3', 't1', 'a2', 't2', 'b1'], { a: 'a2' })).toEqual([
      ['t1'],
      ['a3', 'a2'],
      ['t2'],
      ['b1'],
    ]);
    // not held, it stands at its newest, as before
    expect(fold(['a3', 't1', 'a2', 't2', 'b1'], {})).toEqual([
      ['a3', 'a2'],
      ['t1'],
      ['t2'],
      ['b1'],
    ]);
  });

  it('keeps two held kinds in their order whatever new members each gains', () => {
    // opened when the read was a2, b2, t1: a stood over b
    expect(fold(['b3', 'a3', 'a2', 'b2', 't1'], { a: 'a2', b: 'b2' })).toEqual([
      ['a3', 'a2'],
      ['b3', 'b2'],
      ['t1'],
    ]);
  });

  it('stands a held kind last where the row it is held at is not among the rows given', () => {
    expect(fold(['a3', 't1', 'b1', 't2'], { a: 'a1' })).toEqual([['t1'], ['b1'], ['t2'], ['a3']]);
    // two such, in the order they are given
    expect(fold(['b3', 'a3', 't1'], { a: 'a1', b: 'b1' })).toEqual([['t1'], ['a3'], ['b3']]);
  });

  it('leaves a consecutive run and a kind not held where they stood', () => {
    expect(fold(['t1', 't2', 'b2', 'a2', 'b1', 't3', 'a1'], { a: 'a1' })).toEqual([
      ['t1', 't2'],
      ['b2', 'b1'],
      ['t3'],
      ['a2', 'a1'],
    ]);
  });

  it('refuses a row it is held at that is no row of its run, naming the row', () => {
    // a row of another kind
    expect(() => fold(['a2', 'b1', 'a1'], { a: 'b1' })).toThrow(
      'transaction b1: the run of a kind said once is held at it, and it is no row of that run'
    );
    // a transfer, folded with its neighbours
    expect(() => fold(['a2', 't1', 'a1'], { a: 't1' })).toThrow(
      'transaction t1: the run of a kind said once is held at it, and it is no row of that run'
    );
    // a row that stands alone
    const moved = (row: string) => row.endsWith('*');
    expect(() => fold(['a2', 'a1*'], { a: 'a1*' }, moved)).toThrow(
      'transaction a1*: the run of a kind said once is held at it, and it is no row of that run'
    );
  });
});

// Polish 2026-11-27, the ruling on ask 3 as the owner approved it (the lead, to lane F2): on the home
// feed one kind of ROUTINE activity is one row, and every other row keeps its place in time. A row
// that only moved CKB is no routine kind: who moved how much is its whole content, the feed's
// reason to be. It is told from the subject's own lists, the ones the key is made of: no protocol
// action, no type script that ran (recognised or not), not a cellbase. A lock call is a
// non-standard lock attached to an output: it did not run, it names where the CKB went.
describe('movesOnlyCkb: a row that only moved CKB (the home feed, ruling on ask 3)', () => {
  const transfer = (over: Partial<RunSubject> = {}) =>
    oracle({ title: 'CKB Transfer', typeCalls: [], ...over });

  it('is a transaction that took no protocol action and ran no type script', () => {
    expect(movesOnlyCkb(transfer())).toBe(true);
    // CKB sent to a lock the indexer does not count standard: the lock did not run
    expect(movesOnlyCkb(transfer({ lockCalls: [lockCall('4e')] }))).toBe(true);
    // in the pool as committed
    expect(movesOnlyCkb(transfer({ blockNumber: null }))).toBe(true);
  });

  it('is not a row that ran a type script, took a protocol action or is a cellbase', () => {
    expect(movesOnlyCkb(oracle())).toBe(false);
    expect(movesOnlyCkb(transfer({ recognizedTypes: [recognizedType('50')] }))).toBe(false);
    expect(
      movesOnlyCkb(
        transfer({
          protocolActions: [{ protocol: 'fiber', action: 'channel_close' }],
        })
      )
    ).toBe(false);
    expect(movesOnlyCkb(transfer({ isCellbase: true }))).toBe(false);
  });
});

// The live feeds (re-captured for the P3 follow-up, and again at the third read's head, 574cb27d,
// after the item resolver of 0ab62b48 (T NOTE-7); the capture is said in the fixture: the first
// page of /activities and of its token, object, identity and DAO filters, read through this lane's
// API build over the live mainnet stores on 2026-11-19 at 18:21 UTC, with the item types of then,
// read as the recognised codes, `liveFeeds` says how; the token feed from its 22nd row, its first
// 21 being Force Bridge transactions of more than 100 parties each). By the rule a run is what was
// done and the code its rows carry; a row that carries other code ends it. What the rule makes of
// them, read row by row: the whole feed's 50 rows in 12 (re-pinned on purpose at the recapture: the
// whole feed is the chain's newest page, #21,057,151 to #21,057,212, where it was #21,055,136 to
// #21,055,201 in 14; folded by the rows' code sets alone, read apart in Python, the same 12: .bit
// time cells' runs, CKB transfers and two pairs of Bitcoin SPV Type Lock calls); the token feed's
// 29 sUDT transfers in one run, every row calling the same codes (re-pinned on purpose, the lead's
// final round, item 1: the codes are a set; as a multiset they were 4 runs, [11, 11, 3, 4], cut
// only where the number of Godwoken Withdrawal Lock outputs changed, 2 to 5); the run, #21,016,902
// to #21,016,521, holds transactions that moved six sets of five tokens of the one standard.
const LIVE_ALL_RUNS = [2, 3, 1, 3, 2, 6, 2, 6, 5, 12, 2, 6];
const LIVE_ALL_JOINED = [4, 36, 10];
const LIVE_TOKEN_RUNS = [29];
const LIVE_TOKEN_MIXED = new Set([
  'USDC',
  'USDC,USDC|bsc',
  'USDC,USDC|bsc,dCKB',
  'USDC,WBTC,dCKB',
  'BTCB|bsc,USDC,USDC|bsc,dCKB',
  'USDC,dCKB',
]);

describe('the rule on the live feeds', () => {
  const feeds = liveFeeds();
  // the title as the row draws it, in words (the one the stream hands over)
  const subject = (a: GlobalActivity): RunSubject => ({
    title: activityTitleText(a),
    txHash: a.txHash,
    blockNumber: a.blockNumber,
    isCellbase: a.isCellbase,
    protocolActions: a.protocolActions,
    typeCalls: a.typeCalls,
    lockCalls: a.lockCalls,
    recognizedTypes: a.recognizedTypes,
    parties: partyIds(a),
    tokens: null,
  });
  const runsOf = (rows: GlobalActivity[]) => foldRuns(rows, (a) => runKey(subject(a)));
  const tokensOf = (a: GlobalActivity) =>
    [
      ...new Set(
        a.participants.flatMap((p) =>
          p.itemDeltas.flatMap((i) => (i.kind === 'token' ? [i.symbol ?? i.typeScriptHash] : []))
        )
      ),
    ].sort();

  it('folds the first page of the whole feed', () => {
    expect(feeds.all).toHaveLength(50);
    const runs = runsOf(feeds.all);
    expect(runs.map((r) => r.length)).toEqual(LIVE_ALL_RUNS);
  });

  // The home feed's join (ruling on ask 3): the same 50 rows, a key one run. Their twelve runs are
  // three keys: the two pairs of Bitcoin SPV Type Lock calls (the page's first rows), the .bit time
  // cells' 36 rows and the 10 CKB transfers between them; each run where its newest row stands.
  it('joins the first page of the whole feed into one run per key', () => {
    const keyOf = (a: GlobalActivity) => runKey(subject(a));
    const runs = foldRuns(feeds.all, keyOf, undefined, { saidOnce: () => true });
    const keys = runs.map((run) => keyOf(run[0]));
    expect(new Set(keys).size).toBe(runs.length);
    expect(runs.flat()).toHaveLength(50);
    for (const run of runs)
      expect(run).toEqual(feeds.all.filter((a) => keyOf(a) === keyOf(run[0])));
    expect(runs.map((run) => feeds.all.indexOf(run[0]))).toEqual(
      [...new Set(feeds.all.map(keyOf))].map((k) => feeds.all.findIndex((a) => keyOf(a) === k))
    );
    expect(runs.map((r) => r.length)).toEqual(LIVE_ALL_JOINED);
  });

  it('folds transfers of different tokens of one standard into one run, naming the standard', () => {
    const runs = runsOf(feeds.token);
    expect(runs.map((r) => r.length)).toEqual(LIVE_TOKEN_RUNS);
    // every row carries one code, sUDT: the run's rows move different tokens
    for (const r of runs)
      expect(new Set(r.map((a) => a.recognizedTypes.map((t) => t.scriptName).join(' · ')))).toEqual(
        new Set(['sUDT'])
      );
    const mixed = runs.find((r) => new Set(r.map((a) => tokensOf(a).join(','))).size > 1)!;
    expect(new Set(mixed.map((a) => tokensOf(a).join(',')))).toEqual(LIVE_TOKEN_MIXED);
  });

  it('names each object, identity and DAO row by the code the indexer classified', () => {
    for (const [feed, name] of [
      ['object', 'Spore'],
      ['identity', '.bit Account'],
      ['dao', 'Nervos DAO'],
    ] as const) {
      expect(feeds[feed]).toHaveLength(50);
      for (const a of feeds[feed])
        expect(a.recognizedTypes.map((t) => t.scriptName)).toEqual([name]);
    }
  });
});

// Lane A6 (the owner's ruling on board 11's ask 1, as recommended): a kind said once counts every
// row of its key among the rows read, so while older rows stand past the read its count is of the
// read's window, which its row now says. The window is a fact of the read, exact: from the oldest
// row's block time to the newest's; never an estimate. Re-pinned on purpose (lane A6's fix round):
// it takes the rows counted and refuses a row timed outside the window. Re-pinned on purpose again
// (lane A6's second fix round): it is the rows' span AND the blocks they lie in (`readWindow`, it
// was `readWindowMs`, the span alone), so a window of no length is said in blocks (`countWindowWords`, lib/figure-window.ts).
describe('readWindow: the window of the rows counted', () => {
  const row = (txHash: string, blockNumber: number | null, timestamp: string | null) => ({
    txHash,
    blockNumber,
    timestamp,
  });

  it('is the newest row’s block time less the oldest’s, to the millisecond, and the blocks they lie in', () => {
    // many blocks
    expect(
      readWindow([
        row('0xnew', 30, '1764460807123'),
        row('0xnew2', 30, '1764460807123'),
        row('0xmid', 29, '1764460000000'),
        row('0xold', 28, String(1764460807123 - 3_367_001)),
      ])
    ).toEqual({ ms: 3_367_001, blocks: 3 });
    // two blocks 8 s apart
    expect(readWindow([row('0xa', 30, '1764460808000'), row('0xb', 29, '1764460800000')])).toEqual({
      ms: 8000,
      blocks: 2,
    });
    // one block: no length
    expect(readWindow([row('0xa', 30, '1764460807123'), row('0xb', 30, '1764460807123')])).toEqual({
      ms: 0,
      blocks: 1,
    });
    // two blocks of one time
    expect(readWindow([row('0xa', 30, '1764460807123'), row('0xb', 29, '1764460807123')])).toEqual({
      ms: 0,
      blocks: 2,
    });
  });

  it('refuses a row with no block time, or no block, naming it', () => {
    expect(() =>
      readWindow([row('0xpool', null, null), row('0xold', 29, '1764460807123')])
    ).toThrow(
      'transaction 0xpool: the newest row read has no block time (null), so the window its count is taken over cannot be said'
    );
    expect(() =>
      readWindow([row('0xnew', 30, '1764460807123'), row('0xodd', 29, '17644e9')])
    ).toThrow('transaction 0xodd: the oldest row read has no block time (17644e9)');
    expect(() =>
      readWindow([row('0xnew', 30, '1764460807123'), row('0xnoblock', null, '1764460800000')])
    ).toThrow(
      'transaction 0xnoblock: a row read has no block, so the window its count is taken over cannot be said'
    );
  });

  // Re-pinned on purpose (lane A6's fourth fix round, READ-A6 A2): CKB accepts a block timed below
  // its parent's (above the median of the last 37); such a block is chain data, not a fault. The
  // window is the span of the counted blocks' times, the earliest to the latest (which is oldest to
  // newest whenever times run forward); no time order is checked, none refused. It refused "an
  // oldest row newer than the newest" and "a row timed outside the window".
  it('is the span of the counted blocks’ times where a middle block is timed below its parent', () => {
    expect(
      readWindow([row('0xa', 30, '3000'), row('0xb', 29, '1000'), row('0xc', 28, '2000')])
    ).toEqual({ ms: 2000, blocks: 3 });
  });

  it('is the span of the counted blocks’ times where the oldest is timed above the next', () => {
    expect(readWindow([row('0xnew', 30, '1000'), row('0xold', 29, '1500')])).toEqual({
      ms: 500,
      blocks: 2,
    });
  });
});

// Lane A6's second fix round wrote a count's window words here (`windowWords`); the fourth (READ-A6
// A5) moved them beside the site's figure-window words, in lib/figure-window.ts, under a name of
// their own (`countWindowWords`): their tests are in __tests__/lib/figure-window.test.tsx.

// Lane A6's fix round (the lead's reading: "193 transactions in 1h 17m" was 1 to 5 short in 42 % of
// reads): the route answers the newest rows in chain order and stops at the count asked, so a full
// read may cut its oldest block. Re-pinned on purpose (lane A6's third fix round, the lead's
// decision: a row that states one fact is drawn wherever it was read; only a count that names a
// window is held to the window): the read is no longer split into rows counted and rows left out,
// nor given a state (it was `countedRead`, "whole blocks" / "inside the cut block"); the rule says
// how many of its rows, from the newest, lie in whole blocks (`wholeBlockRows`). A full read's
// oldest block may be cut, and so is a block before it timed at or before it; a read that is not
// full is whole. Rows out of chain order are refused.
describe('wholeBlockRows: how many of the latest read’s rows lie in whole blocks', () => {
  /** A row at block `b`, place `i` in it, block time `t`. */
  const at = (b: number, i: number, t: number) => ({
    txHash: `0x${b}:${i}`,
    blockNumber: b,
    txIndex: i,
    timestamp: String(t),
  });

  it('counts the rows before a full read’s oldest block, and every row of a read that is not full', () => {
    const read = [
      at(30, 2, 3000),
      at(30, 1, 3000),
      at(29, 4, 2000),
      at(28, 3, 1000),
      at(28, 1, 1000),
    ];
    expect(wholeBlockRows(read, true)).toBe(3);
    expect(wholeBlockRows(read, false)).toBe(5);
  });

  // Re-pinned on purpose (lane A6's fourth fix round, READ-A6 A2): the rule reads block numbers
  // and places only, no time: the cut block alone is left out, whatever its neighbours' times (it
  // left out a block timed at or before the cut block's millisecond too, and called the read inside
  // its cut block where every block shared that time).
  it('leaves out the cut block alone, whatever the times of the blocks before it', () => {
    const read = [at(30, 1, 3000), at(29, 1, 2000), at(28, 2, 1000), at(27, 1, 1000)];
    expect(wholeBlockRows(read, true)).toBe(3);
    expect(wholeBlockRows([at(31, 1, 3000), at(30, 2, 3000), at(30, 1, 3000)], true)).toBe(1);
  });

  it('is none where a full read lies inside its cut block', () => {
    expect(wholeBlockRows([at(30, 3, 3000), at(30, 2, 3000), at(30, 1, 3000)], true)).toBe(0);
  });

  it('refuses a read out of chain order: the rule stands on it', () => {
    expect(() => wholeBlockRows([at(30, 1, 3000), at(30, 2, 3000), at(29, 1, 2000)], true)).toThrow(
      'transaction 0x30:2: the latest read is not in chain order, #30:1 then #30:2'
    );
    expect(() => wholeBlockRows([at(29, 1, 2000), at(30, 1, 3000)], false)).toThrow(
      'transaction 0x30:1: the latest read is not in chain order, #29:1 then #30:1'
    );
  });

  // Re-pinned on purpose (lane A6's fourth fix round): the rule reads no time (it refused a block
  // time that is no time); `readWindow` reads the counted rows' times and refuses a row with none.
  it('reads no block time', () => {
    expect(wholeBlockRows([at(30, 1, 3000), { ...at(29, 1, 0), timestamp: '2e3' }], true)).toBe(1);
  });
});

// Lane A6's third fix round: one rule a kind, in one function. A kind said once with members in
// whole blocks counts those and says their window; one whose every member read lies in the cut
// block counts them "so far", main's words: an open count of the members read.
describe('kindCount: what a kind said once counts, and in which words', () => {
  const inWhole = (row: string) => row.startsWith('w');

  it('counts the members in whole blocks, in the window’s words, where it has any', () => {
    expect(kindCount(['w1', 'w2'], inWhole)).toEqual({ words: 'window', counted: ['w1', 'w2'] });
    expect(kindCount(['w1', 'c1', 'c2'], inWhole)).toEqual({ words: 'window', counted: ['w1'] });
  });

  it('counts every member read "so far" where all lie in the cut block', () => {
    expect(kindCount(['c1', 'c2'], inWhole)).toEqual({ words: 'so far', counted: ['c1', 'c2'] });
  });

  it('refuses a kind of no member, and members in whole blocks after one in the cut block', () => {
    expect(() => kindCount([], inWhole)).toThrow('a kind said once has a member');
    expect(() => kindCount(['w1', 'c1', 'w2'], inWhole)).toThrow(
      'a member in whole blocks after one in the cut block: the members are not newest first'
    );
  });
});
