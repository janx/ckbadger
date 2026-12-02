'use client';
import { withNameBy } from '@/lib/lock-words';
import Link from '@/components/ui/link';
import {
  isItemDisplay,
  TransactionCellContent,
} from '@/components/transaction/transaction-cell-content';
import type { CellTileData } from '@/components/ui/cell-tile';
import type {
  DaoPhase,
  TransactionDetail,
  TransactionCellDisplay,
  ScriptLookupResponse,
} from '@/lib/api';
import { DAO_UNSPENDABLE_KIND_SHORT } from '@/lib/dao-unspendable';
import { Dotted } from '@/components/ui/phone-row';
import { scriptLookupKey } from '@/lib/script-pair';
import {
  inputSealState,
  outputSealState,
  transactionCellSealId,
  transactionScriptHashes,
} from '@/lib/cell-seal';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { cellLockFacts, lockWords, lockWordsText } from '@/components/ui/lock-kind';
import { ShortId } from '@/components/ui/short-id';
import { PartReadError, readPart } from '@/components/read-failure';
function required<T>(value: T | null | undefined, hash: string, field: string): T {
  if (value === null || value === undefined)
    throw new Error(`Transaction ${hash} missing required field "${field}"`);
  return value;
}
/**
 * The class a cell is drawn in (its tile, its seal, its group mark): the class its display names,
 * else its type's class. Whether a cell is an item is the display, the API's verdict (the
 * indexer's one read of the cell, re-sync round C): an item protocol's cell with none is a typed
 * cell, whatever script guards it, and a readable cluster or m-NFT class (a `collection` display)
 * is the typed cell it always was. A token cell is classed by its display, which the API gives
 * every cell of a token standard (round 2, R4); DAO, which has no display, by its type.
 */
export function kindOf(cell: {
  /** `null` is the API's: a cellbase's null-out-point input has no cell, so no type. */
  type?: { codeHash: string } | null;
  cellType?: string | null;
  display?: TransactionCellDisplay | null;
}): CellTileData['kind'] {
  if (cell.display) {
    const kinds = {
      token: 'tokens',
      object: 'objects',
      identity: 'identities',
      collection: 'other',
      file: 'other',
    } as const;
    return kinds[cell.display.kind];
  }
  switch (cell.cellType) {
    case 'nervos-dao':
      return 'dao';
    default:
      return cell.type ? 'other' : 'ckb';
  }
}

/**
 * A script's name in the script registry, by its pair (code hash, hash type), the one rule for
 * every writer of one: the lookup's name, unless the registry has none ('unknown' is its word for
 * none). The same code hash by another hash type is another script.
 */
export function registeredName(
  lookup: ScriptLookupResponse | undefined,
  codeHash: string,
  hashType: string
): string | null {
  const name = lookup?.[scriptLookupKey(codeHash, hashType)]?.name;
  return name && name.toLowerCase() !== 'unknown' ? name : null;
}

/**
 * The hash type the lookup writes beside a pair's name (`nameBy`, lane rd/api-lock-names, the fix
 * round's ruling): the named pair runs a registered family's code but is not the registry's
 * reference for it. Null where it is that reference or has no name.
 */
export function registeredNameBy(
  lookup: ScriptLookupResponse | undefined,
  codeHash: string,
  hashType: string
): string | null {
  return lookup?.[scriptLookupKey(codeHash, hashType)]?.nameBy ?? null;
}

/** An output's state once a later transaction spent it (lane P1): the widest state a tile writes. */
export const OUTPUT_SPENT = 'spent later';

/** A cell's fixed bytes beside its lock's args: its capacity field (8), its lock's code hash (32) and hash type (1). */
const CAPACITY_AND_LOCK_BYTES = BigInt(8 + 32 + 1);

/**
 * Lane U, U2 (board 10, ask 4; the owner's ruling of 2026-11-29): the one rule of which cells a
 * sheet draws as one group, here as the key of everything a plain CKB cell's tile says beside its
 * own stone, label, out point and capacity: its owner (the lock, by its hash), the lock's words
 * ("change" too, where the API marks one), its occupied bytes and its state. Cells of one sheet
 * with one key, side by side in the transaction's order, are one group (`sheetItems`); a cell
 * with no key keeps its tile. Null for every cell that is not plain CKB: one with a type script
 * (a Nervos DAO cell, a token, an object, any typed cell), with a display or a code binary, or
 * with data. An input's `since` is no part of it: it is how the input is spent, not what the cell
 * is, and a tile says none (the API's `since` is drawn on no tile), so a group hides none; a key
 * that left such a cell out would break its run with nothing on the page to say why.
 *
 * The data, and why "what a cell occupies" may be said once: the API states no data length for a
 * transaction's cell, but its occupied bytes, and a cell with no type script occupies its capacity
 * field (8 bytes), its lock (a 32-byte code hash, a 1-byte hash type and its args) and its data.
 * Its data is empty exactly where its occupied bytes are 41 and its args' bytes, so cells of one
 * lock with no type and no data occupy the same bytes, the figure the group says once (and checks
 * of each of its cells before it says it, `CellGroup`). Fewer bytes than that is no cell the chain
 * holds: refused, with the cell named.
 */
export function plainCkbKey(
  cell: {
    lock: { codeHash: string; hashType: string; args: string };
    type?: unknown;
    display: TransactionCellDisplay | null;
    codeCell?: unknown;
  },
  tile: Pick<CellTileData, 'seal' | 'lockKind' | 'occupiedBytes' | 'state'>,
  where: string
): string | null {
  if (cell.type || cell.display || cell.codeCell) return null;
  const args = cell.lock.args;
  if (!/^0x([0-9a-f]{2})*$/i.test(args))
    throw new Error(`${where}: lock args ${JSON.stringify(args)} are not whole bytes of hex`);
  const lockOnly = CAPACITY_AND_LOCK_BYTES + BigInt((args.length - 2) / 2);
  const occupied = exactUnsignedInteger(tile.occupiedBytes, `${where}: occupied bytes`);
  if (occupied < lockOnly)
    throw new Error(
      `${where}: occupies ${occupied} bytes, fewer than its capacity field and its lock, ${lockOnly}`
    );
  if (occupied > lockOnly) return null;
  return [tile.seal.id.lock, tile.lockKind ?? '', occupied.toString(), tile.state].join('\u0000');
}

export function cellTiles(
  tx: TransactionDetail,
  lookup: ScriptLookupResponse | undefined
): { inputs: CellTileData[]; outputs: CellTileData[] } {
  const inputs = required(tx.inputs, tx.hash, 'inputs');
  const outputs = required(tx.outputs, tx.hash, 'outputs');
  // A cell's seal (the seals by kind): its lock and type hash from the transaction's script
  // groups, read once here (the API always sends them, the groups that did not run too).
  const scripts = transactionScriptHashes(
    tx.hash,
    required(tx.scriptGroups, tx.hash, 'scriptGroups')
  );
  // A tile is drawn for a cell (an input that is one: never the cellbase's null out point, whose
  // address and lock the API serves as null and which gets no tile), and its owner and its lock
  // are that one cell's (lane B4 second fix round). One path: the lock is the cell's script, and
  // its words are the one decision's (`lockWords`: the default lock is not named; the registry's
  // name, else "lock <code hash>"); the address is that lock spelled, and every lock has one (RFC
  // 0021 sets no length limit), so a cell with no lock, a cell with no address, or an address that
  // spells another lock, is refused with the transaction and the cell named.
  const ownerOf = (
    cell: {
      lock?: { codeHash: string; hashType: string; args: string } | null;
      address?: string | null;
    },
    side: 'input' | 'output',
    i: number
  ) => {
    const context = `${side} ${i}`;
    const lock = required(cell.lock ?? undefined, tx.hash, `${context}.lock`);
    const address = required(cell.address ?? undefined, tx.hash, `${context}.address`);
    const words = lockWords(
      cellLockFacts(
        {
          lock,
          name: registeredName(lookup, lock.codeHash, lock.hashType),
          nameBy: registeredNameBy(lookup, lock.codeHash, lock.hashType),
          address,
        },
        `Transaction ${tx.hash} ${context}`
      ),
      'inline'
    );
    return {
      owner: (
        // the row size, as the summary, the balances and What moved write the same party (R9): a
        // tile's text column is 215 px at its narrowest (1024; 343 at 1280, 246 at 360), where
        // the address, 13 characters at 12 px (93.6 px), stands whole, its lock wrapping under it;
        // an address of any length is these 13 characters, the whole address in the link
        <Link look="inline" href={`/address/${address}`}>
          <ShortId value={address} kind="address" size="row" />
        </Link>
      ),
      lockKind: words && lockWordsText(words, 'row'),
      lock,
    };
  };
  const content = (
    cell: {
      type?: { codeHash: string; hashType: string } | null;
      cellType?: string | null;
      daoPhase?: DaoPhase;
    },
    side: 'input' | 'output',
    i: number
  ) => {
    switch (cell.daoPhase?.phase) {
      case undefined:
      case 'deposit':
      case 'withdrawing':
        break;
      // Lane X7: a Nervos DAO-typed cell outside the DAO lifecycle says what the cell page's kind
      // line says, short, its parts the one separator-joined list. The DAO script will not spend
      // one, so an input in this phase is no transaction the chain holds: refused, the cell named.
      case 'unspendable':
        if (side === 'input')
          throw new Error(
            `Transaction ${tx.hash} input ${i}: a Nervos DAO cell of ${cell.daoPhase.dataLength} data bytes, which the chain cannot spend`
          );
        return <Dotted parts={DAO_UNSPENDABLE_KIND_SHORT} />;
    }
    const kind = kindOf(cell);
    const name = cell.type ? registeredName(lookup, cell.type.codeHash, cell.type.hashType) : null;
    return name !== null
      ? withNameBy(name, registeredNameBy(lookup, cell.type!.codeHash, cell.type!.hashType))
      : kind === 'ckb'
        ? 'CKB'
        : kind === 'tokens'
          ? 'Token'
          : kind === 'objects'
            ? 'Object'
            : kind === 'identities'
              ? 'Identity'
              : kind === 'dao'
                ? 'Nervos DAO'
                : 'Type script';
  };
  // each tile with its plain key (U2): the rule's verdict on the cell and what its tile says
  const keyed = (
    tile: Omit<CellTileData, 'plainKey'>,
    cell: Parameters<typeof plainCkbKey>[0],
    side: 'input' | 'output',
    i: number
  ): CellTileData => ({
    ...tile,
    plainKey: plainCkbKey(cell, tile, `Transaction ${tx.hash} ${side} ${i}`),
  });
  return {
    inputs: tx.isCellbase
      ? []
      : inputs.map((cell, i) => {
          const out = required(cell.previousOutput, tx.hash, `input ${i} outpoint`);
          const kind = kindOf(cell);
          const capacity = required(cell.capacity, tx.hash, `input ${i} capacity`);
          const { owner, lockKind, lock } = ownerOf(cell, 'input', i);
          const tile = {
            id: `in:${i}`,
            testId: `tx-io-input-${i}`,
            href: `/cell/${out.txHash}-${out.index}`,
            outPoint: { txHash: out.txHash, index: out.index },
            label: `input ${i}`,
            owner,
            lockKind,
            kind,
            seal: {
              id: transactionCellSealId(scripts, 'input', i, {
                outPoint: out,
                cls: kind,
                capacity,
              }),
              state: inputSealState(tx.status),
            },
            content: isItemDisplay(cell.display) ? (
              <TransactionCellContent
                display={cell.display}
                cellHref={`/cell/${out.txHash}-${out.index}`}
                size="row"
              />
            ) : (
              content(cell, 'input', i)
            ),
            capacity,
            occupiedBytes: exactUnsignedInteger(
              required(cell.commonKnowledgeSize, tx.hash, `input ${i} occupied`),
              `${tx.hash}: input ${i} occupied bytes`
            ).toString(),
            state: 'consumed',
          };
          return keyed(tile, { ...cell, lock }, 'input', i);
        }),
    outputs: outputs.map((cell, i) => {
      const outPoint = { txHash: tx.hash, index: i };
      const kind = kindOf(cell);
      const status = required(cell.status, tx.hash, `output ${i} status`);
      const { owner, lockKind, lock } = ownerOf(cell, 'output', i);
      const tile = {
        id: `out:${i}`,
        testId: `tx-io-output-${i}`,
        href: `/cell/${tx.hash}-${i}`,
        outPoint,
        label: `output ${i}`,
        owner,
        // F2-tx (R2b-a 40, TX-22): the API marks change outputs; the tile says so beside the lock.
        lockKind: changeMarked(lockKind, cell.isChange),
        kind,
        seal: {
          id: transactionCellSealId(scripts, 'output', i, {
            outPoint,
            cls: kind,
            capacity: cell.capacity,
          }),
          state: outputSealState(status),
        },
        content: isItemDisplay(cell.display) ? (
          <TransactionCellContent
            display={cell.display}
            cellHref={`/cell/${tx.hash}-${i}`}
            size="row"
          />
        ) : cell.codeCell ? (
          <CodeCellContent codeCell={cell.codeCell} />
        ) : (
          content(cell, 'output', i)
        ),
        capacity: cell.capacity,
        occupiedBytes: exactUnsignedInteger(
          cell.commonKnowledgeSize,
          `${tx.hash}: output ${i} occupied bytes`
        ).toString(),
        // lane P1 (the plan's P1 paragraph): an output spent since was spent by a later
        // transaction, "spent later"; "consumed" is its input neighbours' word, consumed here
        state: status === 'consumed' ? OUTPUT_SPENT : status,
      };
      return keyed(tile, { ...cell, lock }, 'output', i);
    }),
  };
}

/**
 * A transaction's tiles as a part of a page (review of phases C and D, SHOULD 7; the rules' third
 * round): the one read the transaction page and the cell page's embed both make, so a cell the
 * lock decision refuses (`cellTiles` throws, naming the transaction and the cell) fails the part
 * that draws the tiles, in its place (`CellTilesError`), never the page.
 */
export function readCellTiles(tx: TransactionDetail, lookup: ScriptLookupResponse | undefined) {
  return readPart(() => cellTiles(tx, lookup));
}

/** The part's error where the tiles stand: what could not be drawn, of which transaction, why. */
export function CellTilesError({ tx, error }: { tx: TransactionDetail; error: Error }) {
  return <PartReadError what="the cells" where={`transaction ${tx.hash}`} error={error} />;
}

/**
 * The two sheets' totals (seals by kind, C11): the API's exact sums of the capacity a transaction
 * consumed and created (`inputsCapacity`, `outputsCapacity`), never summed from the tiles. The
 * detail endpoint serves both for every transaction it describes — indexed, in the pool, or
 * committed but not indexed yet; a cellbase's consumed sum is 0 — so a missing one is an error,
 * raised with the transaction named.
 */
export function sheetTotals(tx: TransactionDetail): {
  consumedCapacity: string;
  createdCapacity: string;
} {
  return {
    consumedCapacity: required(tx.inputsCapacity, tx.hash, 'inputsCapacity'),
    createdCapacity: required(tx.outputsCapacity, tx.hash, 'outputsCapacity'),
  };
}

/**
 * Round 3 (contracts R-B · R-9, SC-K5): an output whose data is a registry script's binary, as
 * the CellCode board's tiles say it ("code JoyID v5"). `version` is the API's first-deployment
 * place; null means no indexed code cell carries this binary yet (a pending deployment).
 */
function CodeCellContent({
  codeCell,
}: {
  codeCell: NonNullable<NonNullable<TransactionDetail['outputs']>[number]['codeCell']>;
}) {
  return (
    <span title={codeCell.versionHash}>
      code{' '}
      <span className="text-text-dim">
        {codeCell.version === null
          ? // the chain's fact (polish lane H2, 2.4): a binary no known version is; "not indexed
            // yet" said the indexer's delay
            `${codeCell.scriptName}, new version`
          : `${codeCell.scriptName} v${codeCell.version}`}
      </span>
    </span>
  );
}

// F2-tx (TX-22): a change output says so beside its lock, "JoyID · change", and alone where its
// lock is not named (the default lock): "change".
function changeMarked(lockKind: string | null, isChange: boolean): string | null {
  if (!isChange) return lockKind;
  return lockKind ? `${lockKind} · change` : 'change';
}
