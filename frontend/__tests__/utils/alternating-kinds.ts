import { seededAddress } from '@/__tests__/utils/ckb-address';
import { activityRead } from '@/__tests__/utils/activity-read';
import type { GlobalActivity, ParticipantInfo } from '@/lib/api';

/**
 * A read of the latest 64 activities whose kinds alternate, as mainnet's do (polish 2026-11-27, the
 * owner's ruling on ask 3, lane F2): the .bit time oracles' routine call and plain CKB transfers take
 * turns, and seven other script calls come once in a while. Built in blocks of eight rows, block
 * b = 0 … 7 (row 8b + i):
 *
 *     oracle, oracle, transfer, oracle, oracle, oracle, script call (code b % 7 + 1), transfer
 *
 * So its consecutive runs are 2, 1, 3, 1, 1 rows in every block (40 runs, `ALTERNATING_RUNS`), and
 * its run keys are nine: the oracle's 40 rows (three oracles take turns, three senders), the 16
 * transfers (each from its own sender), code 1's two rows (6 and 62) and codes 2 to 7 once each
 * (rows 14, 22, 30, 38, 46 and 54). Row n is block 21,000,000 − n, (n + 1) × 8 s before `now`.
 */
export function alternatingKinds(now: number): GlobalActivity[] {
  return kindsRead(now, 'OOTOOOCT'.repeat(8));
}

/**
 * A read spelled one row a letter, newest first: `O` an oracle's call (the three oracles in turn,
 * by the row's place), `T` a plain CKB transfer (each from its own sender to its own payee), `C` a
 * call of one of seven other scripts (the k-th `C` calls code k % 7 + 1). Row n is block
 * 21,000,000 − n, (n + 1) × 8 s before `now`.
 */
export function kindsRead(now: number, letters: string): GlobalActivity[] {
  let calls = 0;
  return [...letters].map((letter, n) => {
    if (letter === 'O') return oracleCall(n, now);
    if (letter === 'T') return transfer(n, now);
    if (letter === 'C') return scriptCall(n, (calls++ % 7) + 1, now);
    throw new Error(`row ${n}: no kind is spelled ${letter}`);
  });
}

/** The consecutive runs of `alternatingKinds`, in rows: 2, 1, 3, 1, 1 in each of its 8 blocks. */
export const ALTERNATING_RUNS: readonly number[] = Array.from({ length: 8 }, () => [
  2, 1, 3, 1, 1,
]).flat();

const txHash = (n: number) => `0x${(0xa1700 + n).toString(16).padStart(64, '0')}`;

/** A party that spent one of its own cells (`sent`): it pays the fee. */
function sender(seed: string, ckbDelta: string): ParticipantInfo {
  return {
    address: seededAddress(seed),
    lockHash: `0x${[...seed]
      .map((c) => c.charCodeAt(0).toString(16).padStart(2, '0'))
      .join('')
      .padStart(64, '0')}`,
    lockHashPrefix: null,
    roles: [],
    tags: 0,
    sent: true,
    ckbDelta,
    usedDelta: '0',
    itemDeltas: [],
  };
}

/** One of the three .bit time oracles writing its next cell (args 0x00, 0x01, 0x02). */
function oracleCall(n: number, now: number): GlobalActivity {
  const args = `0x0${n % 3}`;
  const call = (scriptName: string, code: string) => ({
    typeCodeHash: `0x${code.repeat(32)}`,
    typeHashType: 'type',
    typeArgs: args,
    scriptHash: `0x${code.repeat(31)}${args.slice(2)}`,
    scriptName,
  });
  return activityRead({
    txHash: txHash(n),
    blockNumber: 21_000_000 - n,
    txIndex: 1,
    timestamp: String(now - (n + 1) * 8000),
    isCellbase: false,
    protocolActions: [],
    typeCalls: [call('.bit Time Index State', '3a'), call('.bit Time Info', '9e')],
    lockCalls: [],
    recognizedTypes: [],
    participants: [sender(`oracle${n % 3}`, '-30000')],
  });
}

/** A plain CKB transfer, each from its own sender to its own payee. */
function transfer(n: number, now: number): GlobalActivity {
  return activityRead({
    txHash: txHash(n),
    blockNumber: 21_000_000 - n,
    txIndex: 2,
    timestamp: String(now - (n + 1) * 8000),
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [],
    participants: [
      sender(`sendr${n}`, '-100000000000'),
      { ...sender(`payee${n}`, '99999990000'), sent: false },
    ],
  });
}

/** A call of one of seven other scripts (codes 0xc1… to 0xc7…), the indexer recognises none. */
function scriptCall(n: number, code: number, now: number): GlobalActivity {
  return activityRead({
    txHash: txHash(n),
    blockNumber: 21_000_000 - n,
    txIndex: 3,
    timestamp: String(now - (n + 1) * 8000),
    isCellbase: false,
    protocolActions: [],
    typeCalls: [
      {
        typeCodeHash: `0x${`c${code}`.repeat(32)}`,
        typeHashType: 'type',
        typeArgs: '0x',
        scriptHash: `0x${`d${code}`.repeat(32)}`,
        scriptName: `Script ${code}`,
      },
    ],
    lockCalls: [],
    recognizedTypes: [],
    participants: [sender(`caller${code}`, '-50000')],
  });
}
