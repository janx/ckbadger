'use client';
import type { ReactNode } from 'react';
import { formatEpochPosition } from '@/lib/epoch';
import { queryOptions, useQuery } from '@tanstack/react-query';
import type { FirstReads } from '@/lib/first-reads';
import { IdCopyRow } from '@/components/ui/head-id';
import { isAwaited } from '@/lib/query-state';
import Link from '@/components/ui/link';
import { DetailLayout, DetailSection } from '@/components/ui/detail-layout';
import { DetailSkeleton } from '@/components/ui/detail-skeleton';
import { CellMicroscope } from '@/components/cell/cell-microscope';
import { CodeCellBoard } from '@/components/cell/code-cell-board';
import {
  CellScriptGroups,
  CellTransactions,
  startCellTransactionReads,
} from '@/components/cell/cell-transactions';
import { CellInventoryLine, startCellInventoryReads } from '@/components/cell/inventory-line';
import { kindOf } from '@/components/transaction/transaction-cell-tiles';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { parseShannons } from '@/lib/ckb-decimal';
import { api, isNotFoundApiError, type Cell } from '@/lib/api';
import { distinctScriptPairs, scriptLookupKey } from '@/lib/script-pair';
import { isBadRequestApiError } from '@/lib/api-errors';
import { NotFoundPage } from '@/components/not-found-page';
import { ReadFailure } from '@/components/read-failure';
import { useParams } from '@/src/navigation';
import { formatDurationMs } from '@/lib/utils';
import { shortenOutpoint } from '@/lib/shorten';
import { DATA_KEY } from '@/lib/design-tokens';
import { formatBlockNumber } from '@/lib/format-block';
import { formatCount } from '@/lib/format-count';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { BlockLink } from '@/components/ui/block-link';
import { titleHash } from '@/lib/use-document-title';
import { cellPageSeal } from '@/lib/cell-seal';
import { ShortId } from '@/components/ui/short-id';
import { TitleId } from '@/components/ui/title-id';
import { Utc8Age, Utc8DateTime } from '@/components/ui/utc8-date';
import type { StripFact } from '@/components/ui/status-strip';
import { cellLockFacts, lockWords, type LockWords } from '@/components/ui/lock-kind';
import { Facts, LongFact, Separator, unitText } from '@/components/ui/units';
import { daoMarkPartner, daoUnspendable } from '@/lib/dao-unspendable';

/** What `outpointParts` accepts, as the not-an-id page states it. */
const OUTPOINT_RULE =
  'an out point is a transaction hash and an output index: 0x and 64 hex digits, a dash, 0 to 65535.';

function outpointParts(outpoint: string): { hash: string; index: number } | null {
  const match = /^(0x[0-9a-fA-F]{64})-(0|[1-9][0-9]*)$/.exec(outpoint);
  if (!match) return null;
  const index = Number(match[2]);
  return Number.isSafeInteger(index) && index <= 65535 ? { hash: match[1], index } : null;
}

function checkedCapacity(cell: Cell): { capacity: bigint; occupied: bigint } {
  if (
    !/^(0|[1-9][0-9]*)$/.test(cell.capacity) ||
    !/^(0|[1-9][0-9]*)$/.test(cell.commonKnowledgeSize)
  )
    throw new Error(
      `Cell ${cell.txHash}:${cell.outputIndex} has invalid capacity or occupied capacity`
    );
  const capacity = BigInt(cell.capacity);
  const occupied = BigInt(cell.commonKnowledgeSize);
  if (occupied > capacity || occupied === BigInt(0))
    throw new Error(
      `Cell ${cell.txHash}:${cell.outputIndex} occupied capacity exceeds capacity or is zero`
    );
  const breakdown = cell.commonKnowledgeSizeBreakdown;
  if (
    !breakdown ||
    breakdown.capacityFieldBytes +
      breakdown.lockScriptBytes +
      breakdown.typeScriptBytes +
      breakdown.dataBytes !==
      breakdown.totalBytes ||
    BigInt(breakdown.totalBytes) * BigInt(100000000) !== occupied
  )
    throw new Error(
      `Cell ${cell.txHash}:${cell.outputIndex} anatomy differs from indexed occupied capacity`
    );
  return { capacity, occupied };
}

/** A dep group's members: the API sends them with every dep group, so none is a broken read. */
function depGroupItems(cell: Cell): NonNullable<Cell['depGroupItems']> {
  if (!cell.depGroupItems)
    throw new Error(`Cell ${cell.txHash}:${cell.outputIndex} is a dep group without its members`);
  return cell.depGroupItems;
}

/**
 * Where a DAO cell's compensation stands and the block the API read it at (F-9): still accruing
 * (the tip), fixed at the withdrawal request's block, or claimed at the completion's. The API sends
 * the state with every DAO cell, so any other value is a broken read.
 */
function DaoCompensationAt({ cell, dao }: { cell: Cell; dao: NonNullable<Cell['daoInfo']> }) {
  const block = <BlockLink look="inline" number={dao.compensationAtBlock} />;
  switch (dao.compensationState) {
    case 'accruing':
      return <>, at block {block}</>;
    case 'frozen':
      return <>, fixed at the withdrawal request {block}</>;
    case 'claimed':
      return <>, claimed at block {block}</>;
    default:
      throw new Error(
        `DAO cell ${cell.txHash}:${cell.outputIndex} has compensation state ${String(dao.compensationState)}`
      );
  }
}

const TYPE_ID_CODE_HASH = '0x00000000000000000000000000000000000000000000000000545950455f4944';

const isTypeId = (script: { codeHash: string; hashType: string }) =>
  script.codeHash === TYPE_ID_CODE_HASH && script.hashType === 'type';

/** The cell's lock and type, by their pairs (code hash, hash type): lane rd/api-lock-names. */
const cellScriptsOf = (cell: Cell | undefined) =>
  cell
    ? distinctScriptPairs([cell.lock, cell.type].filter((script) => script && !isTypeId(script)))
    : [];

/** The registry's names of the cell's scripts, in one read. */
const cellNamesQuery = (cell: Cell | undefined) =>
  queryOptions({
    queryKey: ['scriptLookup', cellScriptsOf(cell), cell?.txHash] as const,
    queryFn: () => api.lookupScripts(cellScriptsOf(cell), cell!.txHash),
    staleTime: Infinity,
  });

/** Registry names of the cell's lock and type, the way the transaction page names its tiles. */
function useScriptNames(cell: Cell | undefined) {
  const scripts = cellScriptsOf(cell);
  const lookup = useQuery({ ...cellNamesQuery(cell), enabled: scripts.length > 0 });
  const name = (script: { codeHash: string; hashType: string } | null | undefined) => {
    if (!script) return null;
    if (isTypeId(script)) return 'Type ID';
    const found = lookup.data?.[scriptLookupKey(script.codeHash, script.hashType)]?.name;
    return found && found.toLowerCase() !== 'unknown' ? found : null;
  };
  // the hash type the lookup writes beside a name: a pair that runs a family's code by another
  // reference than the registry's (lane rd/api-lock-names)
  const nameBy = (script: { codeHash: string; hashType: string } | null | undefined) =>
    script && name(script) !== null && !isTypeId(script)
      ? (lookup.data?.[scriptLookupKey(script.codeHash, script.hashType)]?.nameBy ?? null)
      : null;
  const typeName = name(cell?.type);
  const typeBy = nameBy(cell?.type);
  return {
    lock: name(cell?.lock),
    lockBy: nameBy(cell?.lock),
    type: typeName === null || typeBy === null ? typeName : `${typeName} · by ${typeBy}`,
    lookup,
  };
}

/** A label word in a fact's second line: quiet, the values beside it in the reading ink. */
function SubLabel({ children }: { children: ReactNode }) {
  return <span className="text-text-dim">{children}</span>;
}

/**
 * One fact of the cell: its label, its value, and a second line of its further values (the args
 * and the owner, the ELF reading, the spending input and the time on chain, the block an age is
 * read at) in the reading ink, their label words quiet (`SubLabel`; BRIEF-roles-rest part A: the
 * line was quiet whole, its address and block links with it).
 */
function Fact({ label, children, sub }: { label: string; children: ReactNode; sub?: ReactNode }) {
  return (
    <div className="min-w-0">
      <div className="text-text-dim">{label}</div>
      <div className="text-body mt-0.5">{children}</div>
      {sub && <div className="text-text mt-0.5">{sub}</div>}
    </div>
  );
}

function ScriptFact({
  label,
  script,
  name,
  byHashType = null,
  owner,
}: {
  label: string;
  script: Cell['lock'];
  name: string | null;
  /** "by <hash type>" after a lock the one decision writes by its code hash (`LockWords`). */
  byHashType?: string | null;
  /** Lane L: the lock's address, the cell's owner, linked under the args (the Lock fact only). */
  owner?: string;
}) {
  if (!script)
    return (
      <Fact label={label}>
        <span className="text-text">none</span>
      </Fact>
    );
  const href =
    script.codeHash === TYPE_ID_CODE_HASH
      ? undefined
      : `/script/${script.codeHash}?hashType=${script.hashType}`;
  // a fact tile's ids at the row size (U-09)
  const text = name ?? <ShortId value={script.codeHash} kind="hash" size="row" />;
  return (
    <Fact
      label={label}
      sub={
        script.args !== '0x' || owner ? (
          <>
            {script.args !== '0x' && (
              <span title={script.args}>
                <SubLabel>args</SubLabel> <ShortId value={script.args} kind="hash" size="row" />
              </span>
            )}
            {owner && (
              <Link
                look="inline"
                href={`/address/${owner}`}
                title={owner}
                className="block [overflow-wrap:anywhere]"
              >
                <ShortId value={owner} kind="address" size="row" />
              </Link>
            )}
          </>
        ) : undefined
      }
    >
      {href ? (
        <Link look="inline" href={href} title={`${script.hashType} ${script.codeHash}`}>
          {text}
        </Link>
      ) : (
        <span title={script.codeHash}>{text}</span>
      )}
      {byHashType && ` by ${byHashType}`}
    </Fact>
  );
}

function CellFacts({
  cell,
  lock,
  typeName,
}: {
  cell: Cell;
  /** The lock's words, the one decision's in a fact (`lockWords`, as a column's: never empty). */
  lock: LockWords | null;
  typeName: string | null;
}) {
  let amounts: { capacity: bigint; occupied: bigint };
  try {
    amounts = checkedCapacity(cell);
  } catch (error) {
    return (
      <p
        role="alert"
        data-testid="cell-capacity-error"
        className="text-rouge text-small max-w-measure"
      >
        {String(error)}
      </p>
    );
  }
  const { capacity, occupied } = amounts;
  const breakdown = cell.commonKnowledgeSizeBreakdown!;
  return (
    <section
      aria-label="Cell facts"
      className="border-base-border text-small flex flex-wrap gap-x-10 gap-y-3.5 border-y py-3.5"
    >
      {/* The capacity, the time and the block it was created in are the status strip's (lane D2):
          these are the cell's other facts, none deleted. */}
      <Fact label="Occupied">
        <Facts>
          <span>{breakdown.totalBytes.toLocaleString('en-US')} B</span>
          <Separator mark={<span className="text-text text-small">·</span>} />
          <span className="text-text text-small">
            {/* no free CKB with its unit too (lane P1, third round; NOTE 5: it read "0 free") */}
            {/* the summary form: the cell's one exact amount is its capacity (ruling 4; polish
              lane L, 6.1) */}
            <CkbAmount form="summary" shannons={capacity - occupied} signed={false} tone="plain" />{' '}
            free
          </span>
        </Facts>
      </Fact>
      <ScriptFact
        label="Lock"
        script={cell.lock}
        name={lock && lock.form !== 'not-indexed' ? lock.name : null}
        byHashType={lock?.form === 'lock' ? lock.byHashType : null}
        owner={cell.address}
      />
      <ScriptFact label="Type" script={cell.type} name={typeName} />
      <Fact
        label="Data"
        sub={
          cell.elf?.status === 'parsed'
            ? 'RISC-V ELF'
            : cell.elf
              ? 'ELF, does not parse'
              : undefined
        }
      >
        <span>{cell.dataSize.toLocaleString('en-US')} B</span>
      </Fact>
      {/* the epoch it was created in (the strip states its block and time) */}
      <Fact label="Epoch">
        {cell.createdEpoch ? (
          // the one written form of an epoch's position, the header's (polish lane L, 6.2)
          unitText(formatEpochPosition(cell.createdEpoch, cell.createdAtBlock))
        ) : (
          <span role="alert" className="text-rouge">
            Cell {cell.txHash}:{cell.outputIndex} has no createdEpoch
          </span>
        )}
      </Fact>
      {cell.status === 'dead' ? (
        <Fact
          label="Spent"
          sub={
            <Facts>
              {cell.spentTimestamp && (
                <Utc8DateTime timestamp={cell.spentTimestamp} dateTime={cell.spentTimestamp} />
              )}
              {cell.consumingInputIndex != null && (
                <>
                  <Separator mark={<SubLabel>·</SubLabel>} />
                  <SubLabel>input</SubLabel> #{cell.consumingInputIndex}
                </>
              )}
              {cell.lifetimeMs != null && (
                <>
                  <Separator mark={<SubLabel>·</SubLabel>} />
                  {formatDurationMs(cell.lifetimeMs)} <SubLabel>on chain</SubLabel>
                </>
              )}
            </Facts>
          }
        >
          {cell.consumedAtBlock != null ? (
            <Link look="key" href={`/blocks/${cell.consumedAtBlock}`}>
              {formatBlockNumber(cell.consumedAtBlock)}
            </Link>
          ) : (
            <span className="text-text">block unavailable</span>
          )}
        </Fact>
      ) : (
        cell.liveAgeMs != null && (
          <Fact
            label="Unspent for"
            sub={
              cell.liveAgeAtBlock != null && (
                <>
                  <SubLabel>as of</SubLabel>{' '}
                  <BlockLink look="inline" number={cell.liveAgeAtBlock} />
                </>
              )
            }
          >
            <span className="text-text-bright">{formatDurationMs(cell.liveAgeMs)}</span>
          </Fact>
        )
      )}
    </section>
  );
}

/**
 * The cell's status strip (lane D2, PA-13; gate D0′'s strip with the cell's own four facts): its
 * state, live (the data's celadon dot) or spent (the dead ink's), the time it was created on the
 * site's clock with its age, the block that created it and its capacity, exact. A time the API did
 * not send is not passed.
 */
function cellStripFacts(cell: Cell): StripFact[] {
  return [
    {
      label: 'status',
      value: cell.status === 'live' ? 'live' : 'spent',
      dot: cell.status === 'live' ? DATA_KEY : 'text-dim',
    },
    ...(cell.createdTimestamp
      ? [
          {
            label: 'created',
            value: <Utc8DateTime timestamp={cell.createdTimestamp} />,
            note: <Utc8Age timestamp={cell.createdTimestamp} />,
          },
        ]
      : []),
    {
      label: 'block',
      value: (
        <Link look="inline" href={`/blocks/${cell.createdAtBlock}`}>
          {formatBlockNumber(cell.createdAtBlock)}
        </Link>
      ),
    },
    {
      label: 'capacity',
      value: (
        <CkbAmount
          form="exact"
          shannons={parseShannons(
            cell.capacity,
            `cell ${cell.txHash}:${cell.outputIndex} capacity`
          )}
          signed={false}
          tone="inherit"
        />
      ),
    },
  ];
}

function CellBody({ cell, refreshError }: { cell: Cell; refreshError: Error | null }) {
  const names = useScriptNames(cell);
  const outpoint = `${cell.txHash}:${cell.outputIndex}`;
  // The lock's words, the one decision's (components/ui/lock-kind.tsx; lane P1 follow-up, the
  // lock-words gate): its script and the registry's name of its pair (code hash, hash type; lane
  // rd/api-lock-names), the address the API spells checked against the script. The cell's facts
  // name the default lock too (a column's form); a lock on the default lock's code hash by data is
  // not the default lock, and the default lock's name is not written for it.
  const lock = cell.lock
    ? lockWords(
        cellLockFacts(
          {
            lock: cell.lock,
            name: names.lock,
            nameBy: names.lockBy,
            address: cell.address ?? null,
          },
          `cell ${outpoint}`
        ),
        'column'
      )
    : null;
  if (cell.lock && lock === null)
    throw new Error(`cell ${outpoint}: a column's lock words are never empty`);
  const lockLabel = lock && lock.form !== 'not-indexed' ? lock.name : null;
  // The seals by kind (C3): the cell's own stone, classed by the transaction page's one
  // classifier from the class fields the API serves for it; spent, in the dead ink.
  const seal = cellPageSeal(cell, kindOf);
  // Lane X7: a Nervos DAO-typed cell outside the DAO lifecycle, by the one reading of the answer.
  // An answer that contradicts itself about it is a broken read and fails the page here, naming the
  // cell, as a DAO cell's broken compensation does (F-9; lane X7 fix round, READ-X7 Y8: a catch
  // here drew nothing, and where the kind line names a display's item the refusal was said nowhere)
  const unspendable = daoUnspendable(cell);
  const partner = daoMarkPartner(cell.outputIndex);
  return (
    <>
      <DetailLayout
        // Consistency round C13 + lane U (U3): the page presents a cell, named by its short out
        // point; the kind line before it says "Cell" (seals by kind, C10), the full out point and
        // its copy are the id line, and the transaction it is an output of is said under the plate
        // (no "Transaction … / output N" breadcrumb). The h1 is the out point alone, one unit,
        // at the head size where its measured line holds it and at the row size otherwise (U-09,
        // RESPONSIVE_LAYOUT principle 4; TitleId). Below md it has the full width under the stone at
        // 26 px, 15.08 px a character with the h1's tracking: the head out point (23 to 25
        // characters for an index up to 999) is 346.8 to 377.0 px, so an index under 10 takes the
        // head form in the 358 px line at 390 and every out point takes the row form (19 to 21
        // characters, 286.5 to 316.7 px) in the 328 px line at 360; from md, beside the stone, the
        // head form (400.2 to 435 px at 30 px) fits the plate.
        title={<TitleId form={(size) => shortenOutpoint(cell.txHash, cell.outputIndex, size)} />}
        documentTitle={[`Cell ${titleHash(cell.txHash)}:${cell.outputIndex}`]}
        // The cell's own page seal: its transaction's rim and border, its index in rods, its
        // owner's stone, a bead for each digit of its capacity, its type's class and glyph.
        seal={{ ...seal, kind: 'Cell' }}
        // The status strip under the id line (lane D2, PA-13): its state, when it was created, the
        // block that created it and its capacity; its other facts stay in "Cell facts" below.
        strip={{ label: 'Cell status', facts: cellStripFacts(cell) }}
        // The id line: the full out point and its copy, in the plate's quiet voice (C10 round 2:
        // it was text-body in the bright ink, competing with the h1 above it), its colon in the
        // same ink; it wraps anywhere, as the line does. The id line's one form (IdCopyRow, lane
        // c2-finish rulings round 2): its copy 8 px after it at its first line, its answer under
        // the whole out point; not a HeadId, whose kinds are a hash, an address and a did:ckb.
        identity={
          <IdCopyRow value={outpoint} copy="copy out point">
            <span className="min-w-0">{outpoint}</span>
          </IdCopyRow>
        }
        // Under the stone and the plate, from the page's left edge (C10): one sentence of what the
        // cell is (lane U, U6: the inventory item it is; lane P1: for every kind, by its scripts —
        // the code it holds, which the kind line said, among them). Said once (lane P1): its
        // state, its block and its capacity are the strip's, its transaction the Transactions
        // section's link, and its out point is written whole on the id line and short in the h1
        // (the origin line under them wrote the transaction's hash a third time); what an out
        // point is, in general, is the developer tier's (lane D3).
        lede={
          <CellInventoryLine
            cell={cell}
            typeName={
              cell.type?.codeHash === TYPE_ID_CODE_HASH || names.lookup.isSuccess
                ? names.type
                : undefined
            }
          />
        }
        // The developer tier (lane D3, U-17): what an out point is, the cell's bytes, and the
        // script groups of its transactions, in the transaction page's rows.
        tier2={
          <>
            {/* a sentence that explains: the reading ink at the body step (R3, R4) */}
            <p className="text-text text-body max-w-measure">
              The out point is the cell&apos;s only name: transaction hash and output index. No
              other cell has it, and this one{' '}
              {cell.status === 'dead' && cell.consumedAtBlock != null ? (
                <>
                  existed from block <BlockLink look="inline" number={cell.createdAtBlock} /> until
                  block <BlockLink look="inline" number={cell.consumedAtBlock} /> spent it.
                </>
              ) : unspendable ? (
                // lane X7 fix round: no transaction can spend it, so no spend is awaited
                <>
                  exists from block <BlockLink look="inline" number={cell.createdAtBlock} />.
                </>
              ) : (
                <>
                  exists from block <BlockLink look="inline" number={cell.createdAtBlock} /> until a
                  transaction spends it.
                </>
              )}
            </p>
            {unspendable && (
              // Lane X7: why the chain accepted a Nervos DAO-typed cell outside the DAO lifecycle,
              // in one sentence, with the transaction's own indices where the page has them. A cell
              // of the genesis block (by the block the API states created it) was checked by no
              // script: the node stores block 0 at its init and verifies none of its transactions,
              // and no later cellbase may carry a type script (code review 2026-12-04, U2), so every
              // other such cell's transaction ran the Nervos DAO script and the mark is the cause
              <p
                data-testid="cell-dao-unspendable-why"
                className="text-text text-body max-w-measure"
              >
                {cell.createdAtBlock === 0 ? (
                  "The chain accepted it because the genesis block issued it, and no script runs on the genesis block's transactions."
                ) : (
                  <>
                    The chain accepted it because the Nervos DAO script marks the outputs it has
                    checked with a 32-bit shift, so{' '}
                    {partner === null
                      ? 'an output and the output 32 places from it share a mark.'
                      : `output ${cell.outputIndex} and output ${partner} share a mark.`}
                  </>
                )}
              </p>
            )}
            <CellMicroscope
              key={outpoint}
              cell={cell}
              lockLabel={lockLabel}
              typeName={names.type}
            />
            <CellScriptGroups cell={cell} />
          </>
        }
      >
        {refreshError && (
          <p className="max-w-measure" role="alert">
            Unable to refresh cell: {refreshError.message}. Showing previously loaded data.
          </p>
        )}
        <CellFacts cell={cell} lock={lock} typeName={names.type} />
        {cell.daoInfo && (
          // The command runs on the status the API gives (deposited, withdrawing, withdrawn); the
          // heading says it, so the line under it does not say it again.
          <DetailSection title="Nervos DAO" args={cell.daoInfo.daoStatus}>
            {/* F-9: the API sends every DAO cell's exact compensation (shannons) with its state
                and block; an answer without them is a broken read and fails here, by name. */}
            {/* its deposit block and compensation: values, the reading ink (R3; P1 follow-up) */}
            <p className="text-text text-small max-w-measure">
              <Facts>
                deposit block <BlockLink look="inline" number={cell.daoInfo.depositBlockNumber} />
                <Separator />{' '}
                {/* long (lane C6's fourth fix round, M2): "compensation", its amount and the
                    block it was read at, the amount and the block uncounted by the run */}
                <LongFact>
                  {cell.daoInfo.compensationState === 'accruing' && 'unclaimed '}
                  compensation{' '}
                  {/* the summary form, exact in its title: the cell's one exact amount is its
                    capacity (ruling 4; polish lane L, 6.1) */}
                  <CkbAmount
                    form="summary"
                    shannons={parseShannons(
                      cell.daoInfo.compensation,
                      `DAO cell ${cell.txHash}:${cell.outputIndex} compensation`
                    )}
                    signed={false}
                    tone="plain"
                  />
                  <DaoCompensationAt cell={cell} dao={cell.daoInfo} />
                </LongFact>
              </Facts>
            </p>
          </DetailSection>
        )}
        {unspendable && (
          // Lane X7: a Nervos DAO-typed cell outside the DAO lifecycle (no `daoInfo`), said for every
          // reader in the owner's words (BRIEF-X7-STAGE2, decision 6); "compensation", never
          // interest. A sentence that explains: the reading ink at the body step (R3, R4).
          <DetailSection title="Nervos DAO">
            <p data-testid="cell-dao-unspendable" className="text-text text-body max-w-measure">
              This cell carries the Nervos DAO type script, but its data is{' '}
              {unitText(formatCount(unspendable.dataLength, 'byte'))}. A deposit holds 8 zero bytes;
              a withdrawing cell holds the 8 bytes of its deposit&apos;s block number. This cell is
              neither: it earns no compensation, no Nervos DAO deposit total counts it, and the
              Nervos DAO script will not spend it, so its{' '}
              {/* the summary form, exact in its title: the cell's one exact amount is its capacity,
                  the strip's (ruling 4; polish lane L, 6.1) */}
              <CkbAmount
                form="summary"
                shannons={unspendable.capacity}
                signed={false}
                tone="plain"
              />{' '}
              cannot move again.
            </p>
          </DetailSection>
        )}
        {cell.elf && <CodeCellBoard cell={cell} />}
        {cell.isDepGroup && (
          <DetailSection title="Dep group" args={formatCount(depGroupItems(cell).length, 'item')}>
            <ul className="text-small space-y-2">
              {depGroupItems(cell).map((item) => (
                <li key={`${item.txHash}:${item.outputIndex}`}>
                  <Link href={`/cell/${item.txHash}-${item.outputIndex}`} look="inline">
                    {item.txHash}
                    <OutpointIndex index={item.outputIndex} />
                  </Link>
                </li>
              ))}
            </ul>
          </DetailSection>
        )}
        <CellTransactions cell={cell} lockLabel={lockLabel} typeName={names.type} />
      </DetailLayout>
    </>
  );
}

/** The cell at an out point: the page's head. */
const cellQuery = (parts: { hash: string; index: number } | null) =>
  queryOptions({
    queryKey: ['cell', parts?.hash, parts?.index] as const,
    queryFn: () => api.getCell(parts!.hash, parts!.index),
  });

/**
 * The read the page's first draw waits for, warmed by its route (lane A3), and the first screen's
 * other reads, started beside it (READ-D D6): the scripts' names, the inventory line's item, the
 * cell's transactions (the one that created it, the one that spent it).
 */
export const firstReads: FirstReads = async ({ outpoint }, warm) => {
  const parts = outpoint === undefined ? null : outpointParts(outpoint);
  if (parts === null) return;
  const cell = await warm.ask(cellQuery(parts));
  if (cell === undefined) return;
  if (cellScriptsOf(cell).length > 0) warm.start(cellNamesQuery(cell));
  startCellInventoryReads(cell, warm);
  startCellTransactionReads(cell, warm);
};

export default function CellDetailPage() {
  const { outpoint } = useParams();
  const parts = typeof outpoint === 'string' ? outpointParts(outpoint) : null;
  const query = useQuery({ ...cellQuery(parts), enabled: parts !== null });
  if (parts && !query.data && isNotFoundApiError(query.error)) {
    return (
      <NotFoundPage
        entity={{
          kind: 'cell',
          identifier: `${parts.hash}-${parts.index}`,
          checkedEndpoint: `/cells/${parts.hash}/${parts.index}`,
        }}
      />
    );
  }
  if (!parts) return <NotFoundPage notAnId={{ kind: 'cell', reason: OUTPOINT_RULE }} />;
  if (!query.data && isBadRequestApiError(query.error))
    return <NotFoundPage notAnId={{ kind: 'cell', reason: query.error.apiMessage }} />;
  const body = isAwaited(query) ? (
    <DetailSkeleton />
  ) : query.error && !query.data ? (
    <ReadFailure what="cell" error={query.error} />
  ) : !query.data ? (
    <DetailLayout title="Cell data unavailable">
      <p role="alert" className="text-rouge text-small">
        Cell response was empty.
      </p>
    </DetailLayout>
  ) : (
    <CellBody cell={query.data} refreshError={query.error} />
  );
  return (
    <div className="min-h-screen">
      <main className="container mx-auto py-8">{body}</main>
    </div>
  );
}
