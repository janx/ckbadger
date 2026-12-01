'use client';

import { useState } from 'react';
import { sentField } from '@/lib/api-fields';
import type { ReactNode } from 'react';
import Link from '@/components/ui/link';
import type { ChartResponse, DaoEvidence, DaoStatistics } from '@/lib/api';
import { formatPercent, parseCkbDecimal, parseShannons } from '@/lib/ckb-decimal';
import { ckbAmountText, type AmountForm } from '@/lib/amount-form';
import { DaoSources } from '@/components/dao/dao-sources';
import {
  DaoHistoryFigure,
  DaoHistoryReading,
  HISTORY_RANGES,
  historySeries,
  type HistoryRange,
} from '@/components/dao/dao-history';
import { RangeSelect } from '@/components/ui/range-select';
import { DaoGrows } from '@/components/dao/dao-grows';
import { usePinnedReadout } from '@/hooks/usePinnedReadout';
import { formatAccumulatedRate } from '@/lib/dao-header';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { formatCapacity, formatDurationMs } from '@/lib/utils';
import { SHORT_FORMS, type ShortSize } from '@/lib/shorten';
import { formatBlockNumber } from '@/lib/format-block';
import { BlockLink } from '@/components/ui/block-link';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { IciclePartition, type IcicleNode } from '@/components/ui/icicle-partition';
import { useElementWidth } from '@/hooks/useElementWidth';
import {
  CLASS_COLORS,
  CLASS_KEYS,
  DAO_ISSUANCE_COLORS,
  DAO_ISSUANCE_KEYS,
} from '@/lib/design-tokens';
import { color, fade, inkOnFill } from '@/lib/palette';
import { useTheme } from '@/hooks/useTheme';
import { ConcentrationBar } from '@/components/ui/concentration-bar';
import { CELL_GAP_PX, ListTable, type ListColumn } from '@/components/ui/list-table';
import { WIDEST_DAO_DEPOSIT_SUMMARY, shortChars } from '@/lib/list-bounds';
import { Prose } from '@/components/ui/prose';
import { DetailSection, DetailTier2 } from '@/components/ui/detail-layout';
import { ReadoutRow } from '@/components/ui/readout-row';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { formatCount } from '@/lib/format-count';
import { ShortId } from '@/components/ui/short-id';
import { HeadId } from '@/components/ui/head-id';
import { Utc8DateTime } from '@/components/ui/utc8-date';
import { decimalPercentFigure, pairPercents, percentOf } from '@/lib/format-unit';
import {
  Facts,
  factList,
  LongFact,
  NoteCount,
  Separator,
  unitNode,
  ProseFact,
} from '@/components/ui/units';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';
import { LockWordsView, rowLock } from '@/components/ui/lock-kind';
import { PartReadError, readPart } from '@/components/read-failure';

/** R8: every chart response carries the FIRST point holding its greatest value (null when empty). */
export interface ChartPeakPoint {
  date: string;
  value: string;
}
/** `/dao/charts/total-deposit`; `peak` is optional in the type only until `ChartResponse` names it. */
export type DaoDepositHistory = ChartResponse & { peak?: ChartPeakPoint | null };

interface Props {
  statistics: DaoStatistics;
  evidence: DaoEvidence;
  depositedHistory?: DaoDepositHistory;
  circulationHistory?: ChartResponse;
  historyError?: boolean;
}

/** A DAO amount in its line's ink, in the form its place names (R5); the line names the unit. */
function Amount({ value, form }: { value: string; form: AmountForm }) {
  return (
    <CkbAmount
      form={form}
      shannons={parseShannons(value, 'DAO amount')}
      signed={false}
      tone="inherit"
      unit={false}
    />
  );
}

/** Header AR integers (×10¹⁶) as the exact rate, the same form the block page decodes. */
function formatAr(raw: string): string {
  if (!/^\d+$/.test(raw)) throw new Error(`DAO AR "${raw}" is not an unsigned integer`);
  return formatAccumulatedRate(BigInt(raw));
}

/**
 * A tier-1 section, its heading a command line (rubbing × Song print, phase 5): the question it
 * answers as the command, what it runs on as the args, 18 px above the evidence. The section is
 * named by its title alone.
 */
function Section({
  title,
  args,
  note,
  children,
}: {
  title: string;
  /** What the section is read at or counts: `at #20,969,560`, `12 ready · 48 waiting`. */
  args?: ReactNode;
  /** Only "Who deposits" keeps a note beside its heading (its link to every depositor). */
  note?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="min-w-0" aria-label={title}>
      {/* The heading's box is its words (w-fit); with a note, PromptHeading's own row puts the
          note at the row's right end. */}
      <div className="mb-[18px]">
        <PromptHeading command={title} args={args} note={note} className="w-fit" />
      </div>
      {children}
    </section>
  );
}

/** One metric of the hero's row (R13): a meta label over a section-size value and its inline note. */
function Metric({
  label,
  children,
  note,
}: {
  label: string;
  children: ReactNode;
  note?: ReactNode;
}) {
  return (
    <div className="min-w-0">
      <dt className="text-text-dim text-meta">{label}</dt>
      <dd className="text-text-bright text-section mt-0.5 tabular-nums">
        <Facts>
          {children}
          {note && (
            <>
              <Separator mark={<span className="text-text-dim text-small">·</span>} />
              <span className="text-text-dim text-small">{note}</span>
            </>
          )}
        </Facts>
      </dd>
    </div>
  );
}

/**
 * The page's one figure (R4, R11): display from 640 up, index below, in the DAO gold — the only
 * gold text in tier 1 — in its summary form (R5: whole CKB, its exact value in the title), the
 * unit body.
 */
function DepositedFigure({ shannons }: { shannons: string }) {
  return (
    <div data-role="deposited" className="text-gold text-index sm:text-display">
      <CkbAmount
        form="summary"
        shannons={parseShannons(shannons, 'DAO deposited')}
        signed={false}
        tone="inherit"
        unit={false}
      />
      {/* The space takes the unit's size, so " CKB" ends inside a 358 px column at 390. */}
      <span className="text-body text-text-dim font-normal"> CKB</span>
    </div>
  );
}

/** The figure's 24 h change, signed in its sign's ink, in the summary form beside it (R5). */
function SignedCkbDecimal({ value }: { value: string }) {
  return <CkbAmount form="summary" shannons={parseCkbDecimal(value)} unit={false} />;
}

/** A signed whole count: "+9", "−9" (U+2212), "0". */
function signedCount(n: number): string {
  const abs = Math.abs(n).toLocaleString('en-US');
  return n > 0 ? `+${abs}` : n < 0 ? `−${abs}` : abs;
}

/** The page title (index step), in the hero's title row and on the page while it loads. */
export function DaoHeading() {
  return <h1 className="text-text-bright text-index font-medium">Nervos DAO</h1>;
}

/** R13: one short sentence (≤ 90 characters) and the way down to the explanation in tier 2. */
export function DaoLede() {
  return (
    <p className="text-text text-body max-w-measure mt-1.5">
      CKB locked in the DAO keeps its share of the supply.{' '}
      {/* a way onward, to a place further down: the link writes its ↓ (lane P4) */}
      <Link href="#evidence" look="onward">
        How it works
      </Link>
    </p>
  );
}

/**
 * The two headline rates' keys, one line each in tier 1 (readability P4: "the DAO page keys its
 * three rates in one line each"; the third, each year's compensation, is keyed under its bars):
 * what each rate is, said where the reader meets it, and once (tier 2 no longer repeats it).
 */
function RateKeys() {
  return (
    // each key one line of the measure, 76 characters at most (R4): 70 and 72 here
    <ul aria-label="What the rates are" className="text-small max-w-measure mt-3 space-y-1">
      <li>
        <span className="text-text-dim">Estimated APC:</span>{' '}
        <span className="text-text">a year’s compensation, at today’s issuance and deposits</span>
      </li>
      <li>
        <span className="text-text-dim">Compensation, last 365 days:</span>{' '}
        <span className="text-text">what free capacity in the DAO grew, from AR</span>
      </li>
    </ul>
  );
}

/**
 * The hero (hierarchy board v3, R13): the title row (h1, the DAO charts link, the range),
 * one sentence, then deposited as the page's one gold figure with its 24 h change on its baseline
 * row, and the picture right under it. The picture's reading row and the four metrics in one row
 * follow the hero section. Deposited, deposits and depositors are the evidence anchor's phase-0
 * facts; Estimated APC and the 24 h figures are the statistics anchor's.
 */
function Hero({
  statistics,
  evidence,
  deposited,
  ratio,
  historyError,
}: {
  statistics: DaoStatistics;
  evidence: DaoEvidence;
  deposited?: DaoDepositHistory;
  ratio?: ChartResponse;
  historyError?: boolean;
}) {
  const [range, setRange] = useState<HistoryRange>('All');
  const pin = usePinnedReadout<number>();
  if (deposited && deposited.peak === undefined)
    throw new Error('/dao/charts/total-deposit has no peak (R8 chart contract)');
  if ((statistics.deposits24h === null) !== (statistics.withdrawalRequests24h === null))
    throw new Error(
      `DAO statistics at ${formatBlockNumber(statistics.tipBlockNumber)}: 24 h deposits ${statistics.deposits24h} without its withdrawal-request count`
    );
  const series =
    !historyError && deposited && ratio ? historySeries(deposited, ratio, range) : null;
  const change = statistics.depositChange24h;
  const changeShannons = change === null ? null : parseCkbDecimal(change);
  const year = evidence.ar.year365;
  return (
    <div className="min-w-0">
      <section aria-label="Nervos DAO" className="min-w-0">
        <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-2">
          <DaoHeading />
          <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
            {/* The hero's former "Explore DAO charts →", beside the range of the charts it continues. */}
            <Link href="/charts/total-deposit" look="onward" className="text-small font-mono">
              Explore DAO charts
            </Link>
            {/* The controls board's range, `1 m · 1 y · all`: a new range lets a pinned day go. */}
            {series && (
              <RangeSelect
                label="History range"
                options={HISTORY_RANGES}
                value={range}
                onChange={(next) => {
                  setRange(next);
                  pin.clear();
                }}
              />
            )}
          </div>
        </div>
        <DaoLede />
        <div data-role="figure" className="mt-9 min-w-0">
          <div className="eyebrow text-text-dim text-meta mb-1.5">deposited</div>
          <div className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-2">
            <DepositedFigure shannons={evidence.phase0.capacity} />
            <p className="text-body max-w-measure">
              {changeShannons === null ? (
                <span className="text-text-dim">—</span>
              ) : (
                <span
                  data-role="change24h"
                  className={
                    changeShannons > BigInt(0)
                      ? 'text-positive'
                      : changeShannons < BigInt(0)
                        ? 'text-negative'
                        : 'text-text'
                  }
                >
                  <SignedCkbDecimal value={change!} /> CKB
                </span>
              )}{' '}
              <span className="text-text-dim">
                <Facts>
                  in 24 h
                  {statistics.deposits24h !== null && statistics.withdrawalRequests24h !== null && (
                    <>
                      <Separator /> {plural(statistics.deposits24h, 'deposit')} in,{' '}
                      {plural(statistics.withdrawalRequests24h, 'withdrawal request')} out
                    </>
                  )}
                </Facts>
              </span>
            </p>
          </div>
        </div>
        {historyError ? (
          <div role="alert" className="text-rouge text-small mt-[18px]">
            DAO daily history could not be loaded from indexed snapshots.
          </div>
        ) : series === null ? (
          <div className="text-text text-small mt-[18px]">Loading canonical daily history…</div>
        ) : (
          <DaoHistoryFigure series={series} pin={pin} />
        )}
      </section>
      {series && (
        <div className="mt-2.5">
          <DaoHistoryReading series={series} pin={pin} peak={deposited?.peak ?? null} />
        </div>
      )}
      <dl className="mt-7 grid grid-cols-2 gap-x-8 gap-y-4 lg:grid-cols-4">
        {/* the two rates in one precision (polish lane L, 6.1: "1.98%" stood beside "2.1030%"):
            the one percentage of a decimal the route states */}
        <Metric label="Estimated APC">
          {decimalPercentFigure(statistics.estimatedApc, 'Estimated APC')}%
        </Metric>
        <Metric
          label="Compensation, last 365 days"
          // a metric's note is quiet (R13); its values read (BRIEF-roles-rest part G): the
          // statement why there is no figure, the day's change, the count; their labels quiet
          note={
            year ? undefined : <span className="text-text">the chain is younger than 365 days</span>
          }
        >
          {year
            ? `${decimalPercentFigure(year.observedGrowthPercent, 'Compensation, last 365 days')}%`
            : '—'}
        </Metric>
        <Metric
          label="Depositors"
          note={
            statistics.depositorsChange24h === null ? undefined : (
              <>
                <span className="text-text">{signedCount(statistics.depositorsChange24h)}</span> in
                24 h
              </>
            )
          }
        >
          {evidence.concentration.currentDepositors.toLocaleString('en-US')}
        </Metric>
        <Metric
          label="Deposits"
          note={
            <>
              <NoteCount count={evidence.phase1.count} singular="withdrawal" /> requested
            </>
          }
        >
          {evidence.phase0.count.toLocaleString('en-US')}
        </Metric>
      </dl>
      <RateKeys />
    </div>
  );
}

/** An exact millisecond string from the API as a safe integer for duration display. */
function exactSafeMs(value: string, context: string): number {
  const ms = exactUnsignedInteger(value, context);
  if (ms > BigInt(Number.MAX_SAFE_INTEGER))
    throw new Error(`${context}: ${value} ms is out of range`);
  return Number(ms);
}

/** Hierarchy v3 (board): the icicle's rows — the whole, its three parts, compensation's two. */
const ICICLE_ROWS = { heights: [48, 48, 32], gap: 3 } as const;
/** The claimable part of the requested withdrawals: the DAO gold at this alpha (R12). */
const CLAIMABLE_FILL = 0.45;
/** The capacity-use bar's segments sit 3 px apart. */
const BAR_GAP_PX = 3;

/** A figure the DAO statistics route states for this page; an API older than it sends none. */
function stated<K extends 'liveCellsCount' | 'secondaryIssuance'>(
  statistics: DaoStatistics,
  field: K
): DaoStatistics[K] {
  return sentField(statistics[field], 'DAO statistics', field);
}

/**
 * The parts of secondary issuance since genesis, exact, and their whole and the live cells as the
 * route states them (lane exactness, part A, A5 ii: the page summed both); the parts are checked to make the whole.
 */
function issuanceParts(statistics: DaoStatistics) {
  const mining = parseShannons(statistics.miningReward, 'miningReward');
  const compensation = parseShannons(statistics.depositCompensation, 'depositCompensation');
  const burnt = parseShannons(statistics.burnt, 'burnt');
  const claimed = parseShannons(statistics.totalCompensationPaid, 'totalCompensationPaid');
  const unclaimed = parseShannons(statistics.unclaimedCompensation, 'unclaimedCompensation');
  if (claimed + unclaimed !== compensation)
    throw new Error('DAO compensation parts do not equal total compensation');
  const liveCellsCount = stated(statistics, 'liveCellsCount');
  const total = parseShannons(stated(statistics, 'secondaryIssuance'), 'secondaryIssuance');
  if (mining + compensation + burnt !== total)
    throw new Error(
      `DAO statistics at ${formatBlockNumber(statistics.tipBlockNumber)}: secondary issuance ${total} is not miners ${mining} + compensation ${compensation} + burnt ${burnt}`
    );
  return {
    mining,
    compensation,
    burnt,
    claimed,
    unclaimed,
    total,
    liveCells: formatCount(liveCellsCount, 'live cell'),
  };
}

/**
 * "Where secondary issuance goes" (hierarchy v3, R12): the icicle names each part and its share
 * inside its box; every exact amount is one quiet line under it (a list at phone width, where the
 * boxes are too narrow for words); one caption. How every block splits its issuance — capacity
 * use — and the protocol notes are tier 2 ("How the Nervos DAO works").
 */
function Issuance({ statistics }: Pick<Props, 'statistics'>) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  const { mining, compensation, burnt, claimed, unclaimed, total, liveCells } =
    issuanceParts(statistics);
  const issuanceEmpty = total === BigInt(0);
  // the issuance three ways, each the cut, claiming no sum; the compensation two ways, a pair that
  // reads as 100, claimed first as the page names it (polish lane L, 6.1; `issuanceParts` refuses
  // parts that are not their wholes)
  const shares = () => {
    const [claimedShare, unclaimedShare] = pairPercents(
      claimed,
      unclaimed,
      compensation,
      'Compensation for depositors'
    );
    return {
      miners: percentOf(mining, total),
      depositors: percentOf(compensation, total),
      burnt: percentOf(burnt, total),
      claimed: claimedShare,
      unclaimed: unclaimedShare,
    };
  };
  const root: IcicleNode | null = issuanceEmpty
    ? null
    : ((share) => ({
        key: 'total',
        label: 'Secondary issuance since genesis',
        value: total,
        tone: 'ckb',
        fill: DAO_ISSUANCE_KEYS.total,
        opacity: 0.55,
        // The board's root label: the whole as a whole number of CKB (cut, not rounded); the
        // exact parts are the line under the icicle.
        boxLabel: {
          name: 'secondary issuance since genesis',
          share: ckbAmountText(total, 'summary'),
          unit: 'CKB',
        },
        children: [
          {
            key: 'miners',
            label: 'to miners',
            value: mining,
            tone: 'ckb',
            fill: DAO_ISSUANCE_KEYS.miners,
            opacity: 1,
            boxLabel: { name: 'miners', share: share.miners },
          },
          {
            key: 'compensation',
            label: 'compensation for depositors',
            value: compensation,
            tone: 'dao',
            opacity: 1,
            boxLabel: { name: 'depositors', share: share.depositors },
            children: [
              // claimed and unclaimed, the words the Supply and secondary-issuance charts use for
              // these two amounts (lane exactness, part A, A7: they were "paid out" and "still owed")
              {
                key: 'paid',
                label: 'claimed',
                value: claimed,
                tone: 'dao',
                opacity: 1,
                boxLabel: { name: 'claimed', share: share.claimed },
              },
              {
                key: 'owed',
                label: 'unclaimed',
                value: unclaimed,
                tone: 'dao',
                opacity: 0.4,
                boxLabel: { name: 'unclaimed', share: share.unclaimed },
              },
            ],
          },
          {
            key: 'burnt',
            label: 'burnt',
            value: burnt,
            tone: 'other',
            fill: DAO_ISSUANCE_KEYS.burnt,
            opacity: 1,
            boxLabel: { name: 'burnt', share: share.burnt, note: 'no cell can ever claim it' },
          },
        ],
      }))(shares());
  return (
    <Section
      title="Where secondary issuance goes"
      args={
        <>
          at <BlockLink number={statistics.tipBlockNumber} look="inline" />
        </>
      }
    >
      <div ref={ref} className="min-w-0">
        {root === null ? (
          <div className="text-text text-small max-w-measure">
            No secondary issuance has accrued at this indexed block; allocation shares are
            undefined.
          </div>
        ) : (
          width !== null && (
            // every part named in place at every width (lane P4): inside its box where its name
            // and share fit, else on a line of its own under the icicle, at its box
            <IciclePartition
              root={root}
              label="Secondary issuance since genesis, split three ways: to miners, compensation for depositors, burnt; the compensation is claimed, or unclaimed in live deposits"
              formatValue={(v) => ckbAmountText(v, 'summary')}
              width={width}
              rows={ICICLE_ROWS}
            />
          )
        )}
      </div>
      {root !== null && width !== null && (
        // The amounts under the icicle, one line of facts (each its own item, so a narrower column
        // wraps between them), in the summary form, whole CKB, each titled with its exact value
        // (R5, lane P4: they were every decimal, padded): the labels quiet, the amounts read.
        <p data-role="amounts" className="text-small text-text mt-3">
          {/* one separated run of three facts, each whole where it fits, its dot closing it (wave
              A's ask 5, lane C6's fix round); the depositors' fact holds its own parenthetical
              run, its brackets inside its first and last items */}
          <Facts>
            <span className="text-text-dim">to miners</span>{' '}
            <Amount form="summary" value={mining.toString()} />
            <Separator mark={<span className="text-text-dim">·</span>} />
            <span className="text-text-dim">for depositors</span>{' '}
            <Amount form="summary" value={compensation.toString()} />{' '}
            <Facts>
              <span className="text-text-dim">(claimed</span>{' '}
              <Amount form="summary" value={claimed.toString()} />
              <Separator mark={<span className="text-text-dim">·</span>} />
              {/* long (lane C6's fourth fix round, M2): its amount and its count of cells, the
                  amount uncounted by the run ("unclaimed 849,338,876 in 22,315 live cells)") */}
              <LongFact>
                <span className="text-text-dim">unclaimed</span>{' '}
                <Amount form="summary" value={unclaimed.toString()} />{' '}
                <span className="text-text-dim">in {liveCells})</span>
              </LongFact>
            </Facts>
            <Separator mark={<span className="text-text-dim">·</span>} />
            <span className="text-text-dim">burnt</span>{' '}
            <Amount form="summary" value={burnt.toString()} />{' '}
            <span className="text-text-dim">CKB</span>
          </Facts>
        </p>
      )}
      <p className="text-text text-body max-w-measure mt-3.5">
        1.344 billion CKB a year, split in every block by how CKB is used: a deposit keeps its
        share, free CKB outside the DAO has its share burnt.
      </p>
    </Section>
  );
}

/** A mechanism tile (the "Two names for the same script" chain's tile, `script-byte-map.tsx`). */
function MechanismTile({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="text-small text-text-dim border-base-border-subtle min-w-0 flex-1 border px-3 py-2.5">
      <b className="text-text-bright mb-0.5 block font-medium">{title}</b>
      {children}
    </div>
  );
}

function MechanismArrow() {
  return (
    <span aria-hidden="true" className="text-text-ghost text-center sm:w-5 sm:self-center">
      <span className="sm:hidden">↓</span>
      <span className="hidden sm:inline">→</span>
    </span>
  );
}

/**
 * Material pass v2 (7): the first mechanism, drawn. Each block's secondary issuance s fans out
 * three ways, by how all CKB is used at that block; the words are the explanation's own.
 */
function IssuanceSplit() {
  return (
    <div
      role="group"
      aria-label="How each block's secondary issuance is split"
      className="mt-3.5 flex flex-col gap-1.5 sm:flex-row sm:items-stretch"
    >
      <MechanismTile title="secondary issuance s">
        of each block: 1.344 billion CKB a year, split by how all CKB issued is used at that block
      </MechanismTile>
      <MechanismArrow />
      <ul className="flex min-w-0 flex-col gap-1.5 sm:flex-[2]">
        <li className="flex">
          <MechanismTile title="miners">
            the occupied share, s × U ÷ C, paid in the cellbase
          </MechanismTile>
        </li>
        <li className="flex">
          <MechanismTile title="depositors">
            the deposits&apos; share, compensation accrued via AR, claimed at withdrawal
          </MechanismTile>
        </li>
        <li className="flex">
          <MechanismTile title="burnt">everything else; no cell can ever claim it</MechanismTile>
        </li>
      </ul>
    </div>
  );
}

/**
 * Material pass v2 (7): the second mechanism, drawn. A deposit's life in three cells, with where
 * its compensation stops and when it can leave; the words are the explanation's own.
 */
function DepositLife() {
  return (
    <ol
      aria-label="A deposit's life"
      className="mt-3.5 flex flex-col gap-1.5 sm:flex-row sm:items-stretch"
    >
      <li className="flex min-w-0 sm:flex-1">
        <MechanismTile title="deposit">
          a DAO cell; its 180-epoch cycle is counted from the epoch it was made
        </MechanismTile>
      </li>
      <li className="flex min-w-0 flex-col gap-1.5 sm:flex-1 sm:flex-row">
        <MechanismArrow />
        <MechanismTile title="withdrawal request">
          spends the deposit; its compensation stops growing here, at this AR
        </MechanismTile>
      </li>
      <li className="flex min-w-0 flex-col gap-1.5 sm:flex-1 sm:flex-row">
        <MechanismArrow />
        <MechanismTile title="withdrawal">
          at the end of the current cycle, about 30 days: the deposit and its compensation leave the
          DAO
        </MechanismTile>
      </li>
    </ol>
  );
}

/**
 * Capacity use at the statistics block (tier 2 since hierarchy v3): how all CKB issued so far is
 * used, the proportions every block splits its secondary issuance by — an 18 px bar with each share
 * inside the segments that fit (R9), a legend, and the line naming the block.
 */
function CapacityUse({ statistics }: { statistics: DaoStatistics }) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  const issued = parseShannons(statistics.tipTotalIssuance, 'DAO C at statistics anchor');
  const occupied = parseShannons(
    statistics.tipProtocolOccupiedCapacity,
    'DAO U at statistics anchor'
  );
  const depositorWeight = parseShannons(
    statistics.depositorAllocationWeight,
    'depositorAllocationWeight'
  );
  const other = issued - occupied - depositorWeight;
  if (
    issued <= BigInt(0) ||
    occupied < BigInt(0) ||
    depositorWeight < BigInt(0) ||
    other < BigInt(0)
  ) {
    throw new Error(
      `invalid DAO capacity-use partition at statistics block ${statistics.tipBlockNumber}`
    );
  }
  const use = [
    { key: 'occupied', title: 'Occupied', value: occupied, color: DAO_ISSUANCE_COLORS.miners },
    {
      key: 'depositors',
      title: 'DAO depositors',
      value: depositorWeight,
      color: DAO_ISSUANCE_COLORS.compensation,
    },
    { key: 'other', title: 'Everything else', value: other, color: DAO_ISSUANCE_COLORS.burnt },
  ];
  // all CKB issued three ways: each the cut, claiming no sum (polish lane L, 6.1)
  const useShares = use.map((u) => percentOf(u.value, issued));
  return (
    <div ref={ref} className="mt-3.5 flex min-w-0 flex-col">
      {/* the bar's caption, a sentence over the figure, on the measure (R4): the reading ink at
          13 px, its block a link inside it (lane cd-fixes-controls, the ink and size round: it was
          quiet at 12 px) */}
      <div className="text-text text-small max-w-measure">
        <Facts>
          How all{' '}
          <span className="text-text">
            <Amount form="summary" value={issued.toString()} />
          </span>{' '}
          CKB issued so far is used at block{' '}
          <BlockLink number={statistics.tipBlockNumber} look="inline" />
          <Separator /> every block splits its issuance in these proportions
        </Facts>
      </div>
      <div
        className="text-meta mt-1.5 flex h-[18px] w-full gap-[3px] overflow-hidden"
        aria-label="Current capacity use partition"
      >
        {use.map((part, i) => {
          const percent = formatPercent(part.value, issued, 4);
          const label =
            part.key === 'other' ? `everything else ${useShares[i]} → burnt` : useShares[i];
          // R9: a share is written inside its segment only where it fits (padding included).
          const segmentPx =
            width === null ? 0 : ((width - BAR_GAP_PX * (use.length - 1)) * Number(percent)) / 100;
          const fits = segmentPx >= textPx(label.length, fontPx('meta')) + 16;
          return (
            <div
              key={part.key}
              title={`${part.title}: ${formatCapacity(part.value)}`}
              className={`flex min-w-0 items-center overflow-hidden whitespace-nowrap ${part.key === 'other' ? 'text-text flex-1 px-2.5' : 'text-base-bg shrink-0 justify-center'}`}
              style={{
                width: part.key === 'other' ? undefined : `${percent}%`,
                background: part.color,
              }}
            >
              {fits ? label : ''}
            </div>
          );
        })}
      </div>
      {/* The bar's key: each part's name and its share read in the reading ink at 13 px, the swatch
          as it was (the ink and size round's follow-up, the lead's ruling, as for a chart card's
          key; it was quiet at 12). The widest part, the depositors', is 70 glyphs (546 px and the
          swatch's 15): one line from a 561 px column, its words wrapping inside it below that, as
          they did at 12 px (504 px and 15) */}
      <div className="text-text text-small mt-1.5 flex flex-wrap gap-x-6 gap-y-1">
        <span>
          <Swatch color={DAO_ISSUANCE_COLORS.miners} />
          occupied by cells <span className="text-text">{useShares[0]}</span> → miners
        </span>
        <span>
          <Swatch color={DAO_ISSUANCE_COLORS.compensation} />
          DAO deposits, free capacity + compensation accrued{' '}
          <span className="text-text">{useShares[1]}</span> → depositors
        </span>
        <span>
          <Swatch color={DAO_ISSUANCE_COLORS.burnt} />
          everything else <span className="text-text">{useShares[2]}</span> → burnt
        </span>
      </div>
    </div>
  );
}

function Swatch({ color }: { color: string }) {
  return (
    <span
      aria-hidden="true"
      className="mr-1.5 inline-block h-[9px] w-[9px] align-middle"
      style={{ background: color }}
    />
  );
}

function plural(count: number, word: string): string {
  return formatCount(count, word);
}

/**
 * "When deposits can leave" (hierarchy v3, V4): 200 px bars of the CKB whose cycle ends on each of
 * the next 30 days, named inside the plot, one axis line and one reading row; the requested
 * withdrawals as one 28 px bar with the claimable amount inside it; one caption. How to read the
 * bars, the indexed epoch and the epoch-lock caveat are tier 2.
 */
function Windows({ evidence }: { evidence: DaoEvidence }) {
  const [selectedDay, setSelectedDay] = useState<number | null>(null);
  const [barRef, barWidth] = useElementWidth<HTMLDivElement>(1);
  const max = evidence.windows.reduce((largest, row) => {
    const value = parseShannons(row.capacity, 'window capacity');
    return value > largest ? value : largest;
  }, BigInt(0));
  const first = evidence.windows[0];
  if (!first || first.nominalDay !== 1)
    throw new Error(
      `DAO evidence at ${formatBlockNumber(evidence.tipBlockNumber)} has no first-day cycle window`
    );
  const ready = evidence.phase1ReadyByEpochLock;
  const waiting = evidence.phase1WaitingForEpochLock;
  const readyShannons = parseShannons(ready.capacity, 'phase-1 ready capacity');
  const waitingShannons = parseShannons(waiting.capacity, 'phase-1 waiting capacity');
  const requested = parseShannons(evidence.phase1.capacity, 'phase-1 capacity');
  if (
    readyShannons + waitingShannons !== requested ||
    ready.count + waiting.count !== evidence.phase1.count
  )
    throw new Error(
      `DAO phase-1 readiness does not partition the requests at ${formatBlockNumber(evidence.tipBlockNumber)}`
    );
  const { resolved: theme } = useTheme();
  // DY-03: inside its gold segment the words take the one ink the fill's luminance calls for;
  // under the bar, on the page ground, they keep the line's inks.
  const claimableInk = color(inkOnFill(theme, CLASS_KEYS.dao, CLAIMABLE_FILL).ink);
  const claimable = (onFill: boolean) => (
    <Facts>
      claimable now{' '}
      <span className={onFill ? undefined : 'text-text-bright'}>
        <Amount form="summary" value={ready.capacity} /> CKB
      </span>
      <Separator />
      <span>{plural(ready.count, 'cell')}</span>
    </Facts>
  );
  // R12: the claimable words sit inside their segment where they fit (text-small, 12 px padding),
  // measured as `claimable` draws them: the amount in the summary form `Amount` writes (polish lane
  // L's fix round, READ-L L9: it measured the exact form, up to nine glyphs wider).
  const readyPercent = requested > BigInt(0) ? formatPercent(readyShannons, requested, 4) : '0';
  const claimableChars =
    `claimable now ${ckbAmountText(readyShannons, 'summary')} CKB · ${plural(ready.count, 'cell')}`
      .length;
  const claimableInside =
    barWidth !== null &&
    ((barWidth - 2) * Number(readyPercent)) / 100 >= textPx(claimableChars, fontPx('small')) + 24;
  return (
    <Section
      title="When deposits can leave"
      args={`${ready.count.toLocaleString('en-US')} ready · ${waiting.count.toLocaleString('en-US')} waiting`}
    >
      {/* The plot's name and its scale (lane P4: a chart that shows amounts carries values): the
          tallest bar reaches the rule over the bars, and its amount is written at the rule's
          right end, in the summary form, titled exactly; on a narrow column the scale takes a
          line of its own under the name. */}
      <div className="text-meta mb-1 flex flex-wrap items-baseline justify-between gap-x-4">
        <span className="text-text-dim">CKB whose 180-epoch cycle ends in the next 30 days</span>
        <span className="whitespace-nowrap">
          <span className="text-text-dim">top line </span>
          <span data-role="window-scale" className="text-text">
            <Amount form="summary" value={max.toString()} /> CKB
          </span>
        </span>
      </div>
      <div className="border-row-rule relative border-t">
        <div
          className="grid grid-cols-[repeat(30,minmax(0,1fr))] gap-[3px]"
          role="list"
          aria-label="Phase-0 cycle boundaries"
        >
          {evidence.windows.map((row) => {
            const value = parseShannons(row.capacity, 'window capacity');
            const height = max === BigInt(0) ? 0 : Number((value * BigInt(100)) / max);
            return (
              <div
                key={row.nominalDay}
                role="listitem"
                tabIndex={0}
                aria-label={`Nominal day ${row.nominalDay}, epochs +${row.fromEpochOffset} to +${row.throughEpochOffset}: ${formatCount(row.count, 'deposit')}, ${row.capacity} shannons`}
                onFocus={() => setSelectedDay(row.nominalDay)}
                onMouseEnter={() => setSelectedDay(row.nominalDay)}
                className="focus:outline-interactive group flex h-[200px] flex-col justify-end focus:outline"
                title={`Nominal day ${row.nominalDay}, epochs +${row.fromEpochOffset} to +${row.throughEpochOffset}: ${formatCount(row.count, 'deposit')}, ${row.capacity} shannons`}
              >
                <div
                  data-window-bar
                  className={`bg-gold w-full transition-opacity group-hover:opacity-100 ${row.nominalDay === 1 ? 'opacity-90' : 'opacity-50'}`}
                  style={{ height: `${height}%` }}
                />
              </div>
            );
          })}
        </div>
      </div>
      <div aria-hidden="true" className="text-text-dim text-meta mt-1 flex justify-between">
        <span>in a day</span>
        <span>day 10</span>
        <span>day 20</span>
        <span>day 30</span>
      </div>
      {/* Hierarchy D5 / v3: one readout row under the bars, opening on the next day's cycle end. */}
      <div className="mt-2.5">
        <ReadoutRow
          label="Cycle reading"
          pinned={false}
          idle={
            <>
              <span className="text-text-bright">
                <Amount form="summary" value={first.capacity} /> CKB
              </span>{' '}
              in {plural(first.count, 'deposit')} ends its cycle within a day
            </>
          }
        >
          {selectedDay === null
            ? null
            : (() => {
                const row = evidence.windows[selectedDay - 1];
                // each fact whole with the dot that closes it (lane C6's fix round, item 1)
                return (
                  <span className="text-text-bright">
                    {factList([
                      `Nominal day ${selectedDay}`,
                      `epochs +${row.fromEpochOffset} through +${row.throughEpochOffset}`,
                      <>
                        <Amount form="summary" value={row.capacity} /> CKB in{' '}
                        {unitNode(formatCount(row.count, 'deposit'))}
                      </>,
                    ])}
                  </span>
                );
              })()}
        </ReadoutRow>
      </div>
      <div className="mt-5 flex flex-col">
        <div className="text-text-dim text-meta">
          <Facts>
            withdrawals already requested
            <Separator /> {plural(evidence.phase1.count, 'cell')}
          </Facts>
        </div>
        {requested > BigInt(0) && (
          <div ref={barRef} className="mt-1.5 min-w-0">
            <div
              role="img"
              aria-label={`Withdrawal requests: past the window ${formatCapacity(readyShannons)}, waiting ${formatCapacity(waitingShannons)}`}
              className="text-small flex h-[28px] w-full gap-0.5 overflow-hidden"
            >
              <span
                className="flex items-center overflow-hidden whitespace-nowrap px-3"
                style={{
                  width: `${readyPercent}%`,
                  backgroundColor: fade(CLASS_COLORS.dao, CLAIMABLE_FILL),
                  color: claimableInk,
                }}
              >
                {/* One flex item, so the spaces between its words stay. */}
                {claimableInside ? <span>{claimable(true)}</span> : null}
              </span>
              <span
                className="bg-gold"
                style={{ width: `${formatPercent(waitingShannons, requested, 4)}%` }}
              />
            </div>
            <div
              className={`text-text text-small mt-1 flex flex-wrap gap-x-6 gap-y-0.5 ${claimableInside ? 'justify-end text-right' : 'justify-between'}`}
            >
              {!claimableInside && <span>{claimable(false)}</span>}
              <span>
                <Facts>
                  waiting for its window{' '}
                  <span className="text-text">
                    <Amount form="summary" value={waiting.capacity} /> CKB
                  </span>
                  <Separator /> {plural(waiting.count, 'cell')}
                </Facts>
              </span>
            </div>
          </div>
        )}
      </div>
      <p className="text-text text-body max-w-measure mt-3.5">
        A withdrawal completes only at the end of a 180-epoch cycle, about 30 days.
      </p>
    </Section>
  );
}

type Owner = DaoEvidence['concentration']['owners'][number];

/** Hierarchy R8: rows of a list on a topic page; the list page behind its link has them all. */
const TOPIC_ROWS = 5;

/**
 * The ranked groups of the concentration bar from the evidence's exact top-1 / 10 / 100 sums:
 * largest · next 9 · next 90 · the rest, naming only groups that have members.
 */
function concentrationGroups(evidence: DaoEvidence) {
  const c = evidence.concentration;
  const n = c.currentDepositors;
  const total = parseShannons(evidence.phase0.capacity, 'phase-0 capacity');
  const top = [
    parseShannons(c.top1Capacity, 'top1Capacity'),
    parseShannons(c.top10Capacity, 'top10Capacity'),
    parseShannons(c.top100Capacity, 'top100Capacity'),
    total,
  ];
  const bounds = [1, 10, 100, n];
  const groups: { label: string; value: bigint }[] = [];
  let before = 0;
  let previous = BigInt(0);
  bounds.forEach((bound, i) => {
    const members = Math.min(bound, n) - before;
    const value = top[i] - previous;
    if (members > 0) {
      const label =
        i === 0
          ? 'largest'
          : i === 3
            ? `the other ${members.toLocaleString('en-US')}`
            : `next ${members.toLocaleString('en-US')}`;
      groups.push({ label, value });
    } else if (value !== BigInt(0)) {
      throw new Error(
        `DAO concentration at ${formatBlockNumber(evidence.tipBlockNumber)}: ${value} shannons in an empty rank group`
      );
    }
    before = Math.max(before, Math.min(bound, n));
    previous = top[i];
  });
  return { total, groups };
}

/** A depositor's address at the form's size (U-09): row in the table, tight in the phone row. */
function ownerLink(owner: Owner, size: ShortSize) {
  return (
    <Link href={`/address/${owner.address}`} look="key">
      <ShortId value={owner.address} kind="address" size={size} />
    </Link>
  );
}

/**
 * A depositor's lock by the one decision (B4 second fix round), read off its address and the hash
 * type it sends (`lockHashType`, B4 third round: the address, which every depositor has, must
 * spell it): in the Lock column every row is named (the default lock by its name, or
 * "lock 0x…" where the API names none); beside the party on a phone row the default lock is not,
 * and the part is left out. A lock the decision refuses fails its cell in place (D7), said with
 * the depositor.
 */
function ownerLock(owner: Owner, place: 'column' | 'inline', size: ShortSize): ReactNode {
  const read = readPart(() =>
    rowLock(
      {
        lockKind: owner.lockKind,
        lockCodeHash: owner.lockCodeHash,
        lockHashType: owner.lockHashType,
        address: owner.address,
      },
      place
    )
  );
  if (read.error !== undefined)
    return (
      <PartReadError
        what="the depositor’s lock"
        where={`depositor ${owner.lockScriptHash}`}
        error={read.error}
      />
    );
  return read.value && <LockWordsView words={read.value} size={size} />;
}

/**
 * Board v2: depositor rows read at body (13 px) under 12 px column heads, as the board sets them;
 * v3 (R15): 6 px above and below the line, rows of 32–34 px.
 */
const OWNER_CELL = 'text-body py-1.5';

/** Board v3: the column heads at meta (11 px), under which the rows read at body. */
const ownerHead = (label: string) => <span className="text-meta">{label}</span>;

/**
 * The largest depositors' columns, each budgeted from the widest value it holds (readability F3-e)
 * at the rows' body step (14 px), a head at the meta step (12) and the gap after every column but
 * the last.
 */
const ownerCell = (chars: number) => textPx(chars, fontPx('body'));

/**
 * The columns for the rows the topic page shows. A depositor's deposits are no consensus count (a
 * lock may hold any number of DAO cells across blocks; PAGE-LANE-NOTES: WIDEST_COUNT, a block's or
 * a transaction's count, was reused for them), and the topic page shows five known rows: the
 * Deposits column is budgeted from the widest count those rows hold (lane P4).
 */
const ownerColumns = (rows: readonly Owner[]): ListColumn<Owner>[] => [
  {
    key: 'rank',
    className: OWNER_CELL,
    label: '#',
    header: ownerHead('#'),
    // a rank of the topic page's five (one digit, 8.4) and the gap; it was 40
    minWidth: columnPx(ownerCell(String(TOPIC_ROWS).length) + CELL_GAP_PX),
    render: (o) => o.rank,
  },
  {
    key: 'depositor',
    label: 'Depositor',
    header: ownerHead('Depositor'),
    // an address at the row size (13 characters, 109.2) and the gap; it was 190
    minWidth: columnPx(ownerCell(shortChars(SHORT_FORMS.row.address)) + CELL_GAP_PX),
    className: OWNER_CELL,
    render: (o) => ownerLink(o, 'row'),
  },
  {
    key: 'lock',
    label: 'Lock',
    header: ownerHead('Lock'),
    // The flexible column (a lock's name has no bound): at its minimum the words the decision
    // writes for a lock the API names none of, "lock " and its code hash at the row size (22
    // characters, 184.8) and the gap (B4 second fix round: it was the code hash alone), the rest of
    // the container beyond the sum. A lock on the default code hash by another hash type adds
    // " by data1" (9 more): words after the unit that a line may break before (`LockWordsView`),
    // so where the column has no room for them they wrap under "lock 0x…", inside the column.
    minWidth: columnPx(ownerCell('lock '.length + shortChars(SHORT_FORMS.row.hash)) + CELL_GAP_PX),
    width: 'auto',
    className: OWNER_CELL,
    render: (o) => ownerLock(o, 'column', 'row'),
  },
  {
    key: 'deposits',
    className: OWNER_CELL,
    label: 'Deposits',
    header: ownerHead('Deposits'),
    // the head's "Deposits" (57.6 at 12 px) or the widest count the rows hold, and the gap; it was
    // the head against four digits, "9,999" (42), and 80 before that
    minWidth: columnPx(
      Math.max(
        textPx('Deposits'.length, fontPx('meta')),
        ...rows.map((o) => ownerCell(o.depositCount.toLocaleString('en-US').length))
      ) + CELL_GAP_PX
    ),
    numeric: true,
    render: (o) => o.depositCount.toLocaleString('en-US'),
  },
  {
    key: 'capacity',
    className: OWNER_CELL,
    label: 'CKB deposited',
    header: ownerHead('CKB deposited'),
    // A list column, so the summary form (R5, lane P4: it was every decimal, padded): one
    // depositor's CKB under ten billion, whole, "9,999,999,999" (13 characters, 109.2), and the
    // gap; it was 22 characters (184.8), and 210 before that
    minWidth: columnPx(ownerCell(WIDEST_DAO_DEPOSIT_SUMMARY.length) + CELL_GAP_PX),
    numeric: true,
    render: (o) => <Amount form="summary" value={o.capacity} />,
  },
  {
    key: 'share',
    className: OWNER_CELL,
    label: 'Share',
    header: ownerHead('Share'),
    // "100.00%" (58.8); the last column, no gap. It was 70.
    minWidth: columnPx(ownerCell('100.00%'.length)),
    numeric: true,
    render: (o) => `${o.sharePercent}%`,
  },
];

function Owners({ evidence }: { evidence: DaoEvidence }) {
  const { total, groups } = concentrationGroups(evidence);
  return (
    <Section
      title="Who deposits"
      note={
        <Link href="/dao/depositors" look="onward" className="text-small">
          All {evidence.concentration.currentDepositors.toLocaleString('en-US')} depositors
        </Link>
      }
    >
      {total > BigInt(0) && (
        <div className="mb-4">
          {/* R15: 28 px, the group names inside their segments, no legend row where they fit. */}
          <ConcentrationBar
            label="Share of deposits"
            assetClass="dao"
            total={total}
            groups={groups}
            labelsInside
          />
        </div>
      )}
      {/* R8: a topic page lists five rows; "All N depositors →" ranks every one. */}
      <ListTable
        label="Largest depositors"
        rows={evidence.concentration.owners.slice(0, TOPIC_ROWS)}
        columns={ownerColumns(evidence.concentration.owners.slice(0, TOPIC_ROWS))}
        rowKey={(o) => o.lockScriptHash}
        empty="No live deposits at this indexed tip."
        mobileRow={(o) => (
          <div className="text-small space-y-1">
            <div className="flex items-baseline justify-between gap-3">
              <span className="min-w-0">
                <span className="mr-2">{o.rank}</span>
                {ownerLink(o, 'tight')}
              </span>
              <span className="shrink-0">{o.sharePercent}%</span>
            </div>
            <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
              {ownerLock(o, 'inline', 'tight')}
              <span className="text-text-bright">
                <Facts>
                  <Amount form="summary" value={o.capacity} /> CKB
                  <Separator mark={<span className="text-text-dim">·</span>} />
                  <NoteCount count={o.depositCount} singular="deposit" />
                </Facts>
              </span>
            </div>
          </div>
        )}
      />
    </Section>
  );
}

/** contracts W5-3: the block the statistics row was computed at; it must be the row's own tip. */
function statisticsAnchor(statistics: DaoStatistics): DaoStatistics['anchor'] {
  const { anchor } = statistics;
  if (!anchor || anchor.blockNumber !== statistics.tipBlockNumber)
    throw new Error(
      `DAO statistics at ${formatBlockNumber(statistics.tipBlockNumber)}: anchor ${anchor ? formatBlockNumber(anchor.blockNumber) : 'missing'} is not the block the row was computed at`
    );
  if (!/^0x[0-9a-f]{64}$/.test(anchor.blockHash))
    throw new Error(
      `DAO statistics anchor ${formatBlockNumber(anchor.blockNumber)}: ${anchor.blockHash} is not a block hash`
    );
  return anchor;
}

/**
 * Tier 2 (board V63): the header's DAO field read in CKB with AR as its exact rate, and the DAO
 * script's rules. S = unclaimed + burnt is stated only when the statistics and the header are the
 * same block; across two blocks it would compare two different states (DAO-16).
 */
function RawEvidence({
  evidence,
  statistics,
}: {
  evidence: DaoEvidence;
  statistics: DaoStatistics;
}) {
  const header = evidence.header;
  // DAO-16 (R2b-a 44): S, unclaimed and burnt from ONE statistics row at ONE block, so the
  // identity is stated whatever block the header table below comes from; contracts W5-3: that
  // block, number and hash, is the row's own `anchor`.
  const anchor = statisticsAnchor(statistics);
  const statsS = parseShannons(statistics.tipSecondaryPool, 'tipSecondaryPool');
  const owed = parseShannons(statistics.unclaimedCompensation, 'unclaimedCompensation');
  const burnt = parseShannons(statistics.burnt, 'burnt');
  if (owed + burnt !== statsS)
    throw new Error(
      `DAO statistics at ${formatBlockNumber(statistics.tipBlockNumber)}: S ${statsS} is not unclaimed + burnt ${owed + burnt}`
    );
  const fields = [
    {
      key: 'C',
      bytes: '0..8',
      value: (
        <>
          <Amount form="exact" value={header.c} /> CKB issued in total
        </>
      ),
    },
    {
      key: 'AR',
      bytes: '8..16',
      value: <>{formatAr(header.ar)} accumulated rate (genesis 1.0)</>,
    },
    {
      key: 'S',
      bytes: '16..24',
      value: (
        <>
          <Amount form="exact" value={header.s} /> CKB: the compensation live deposits have not
          claimed + the burnt share, which no cell can ever claim
        </>
      ),
    },
    {
      key: 'U',
      bytes: '24..32',
      value: (
        <>
          <Amount form="exact" value={header.u} /> CKB occupied (incl. genesis virtual occupied)
        </>
      ),
    },
  ];
  const headerField = (
    <DetailSection
      title={
        <Facts>
          The DAO field in every block header
          <Separator /> <BlockLink number={header.blockNumber} look="inline" />
        </Facts>
      }
    >
      <div className="text-small">
        {/* lane exactness, part A (A6): an exact amount does not break and is never cut to fit, so below sm a
            field's value stands under its label on the row's whole line (at 320 px the three
            columns left it 124 px of 288, and C, 23 glyphs at 13 px, is 179.4); from sm it stands
            beside its label */}
        {fields.map((field) => (
          <div
            key={field.key}
            data-dao-field={field.key}
            className="border-row-rule grid grid-cols-[44px_96px] gap-x-3 gap-y-0.5 border-t py-1.5 sm:grid-cols-[44px_96px_minmax(0,1fr)]"
          >
            <span className="text-text-bright">{field.key}</span>
            <span className="text-text-dim">bytes {field.bytes}</span>
            <span data-role="field-value" className="col-span-2 min-w-0 sm:col-span-1">
              {field.value}
            </span>
          </div>
        ))}
      </div>
      {/* The field's 32 bytes, a value: the reading ink at 13 px (the ink and size round's
          follow-up; it was quiet at 12). 66 glyphs are 514.8 px, wider than the column at every
          width the page has, so they break anywhere inside the box: 60 + 6 glyphs in the 470.4 px
          column at 1280 (65 + 1 at 12 px), 45 + 21 at 390, 42 + 24 at 360, 36 + 30 at 320 */}
      <div className="text-text text-small mt-3 break-all font-mono">{header.daoHex}</div>
      {/* Board v3: the explanation reads at the body step, as tier 2's other prose: in the reading
          ink, on the measure (readability R3, R4). */}
      <p className="text-text text-body max-w-measure mt-3">
        AR, in every block header, is the DAO&apos;s growth index. Since genesis, AR grew from{' '}
        {formatAr(evidence.ar.genesisAr)} at genesis to {formatAr(evidence.ar.tipAr)} at block{' '}
        <BlockLink number={evidence.tipBlockNumber} look="inline" />: free capacity deposited in
        block 0 would have grown by +{evidence.ar.sinceGenesisGrowthPercent}
        %. A deposit grows on the capacity it does not occupy; the curve flattens as more CKB
        exists. The deposit reading under &ldquo;How a deposit grows&rdquo; is the API
        calculator&apos;s for 10,000 CKB in a standard deposit cell: compensation accrues on its
        free capacity, the CKB the cell does not occupy. Compensation freezes at the withdrawal
        request AR. At block{' '}
        <Link href={`/blocks/${anchor.blockNumber}`} look="inline">
          {formatBlockNumber(anchor.blockNumber)}
        </Link>{' '}
        (
        <span title={anchor.blockHash}>
          <ShortId value={anchor.blockHash} kind="hash" size="row" />
        </span>
        ), S (
        <Amount form="exact" value={statsS.toString()} /> CKB) equals the unclaimed compensation (
        <Amount form="exact" value={owed.toString()} />) plus the burnt share (
        <Amount form="exact" value={burnt.toString()} />) to the shannon: S only counts the burnt
        share, it does not hold it for anyone. Claimed + unclaimed compensation equals the
        depositors’ share.
      </p>
      {evidence.ar.year365 && (
        // the anchor's values and what they are, a sentence: the reading ink at 13 px (lane
        // cd-fixes-controls, the ink and size round: it was quiet at 12 px)
        <div className="text-text text-small max-w-measure mt-2 font-mono">
          <Facts>
            365-day anchor: block{' '}
            <BlockLink number={evidence.ar.year365.anchorBlockNumber} look="inline" />
            <Separator /> chain time{' '}
            <Utc8DateTime timestamp={evidence.ar.year365.anchorChainTimeMs} />
            <Separator /> AR {formatAr(evidence.ar.year365.anchorAr)}
            <Separator /> observed span{' '}
            {formatDurationMs(
              exactSafeMs(evidence.ar.year365.elapsedChainTimeMs, 'DAO 365-day observed span')
            )}
            <Separator /> {/* prose (lane C6's second fix round, T3) */}
            <ProseFact>
              the last canonical block at or before the 365-day chain-time cutoff, behind
              &ldquo;Compensation, last 365 days&rdquo;
            </ProseFact>
          </Facts>
        </div>
      )}
      <Link
        href={`/blocks/${header.blockNumber}`}
        look="onward"
        className="text-small mt-2 inline-block"
      >
        Open source block
      </Link>
    </DetailSection>
  );
  return (
    // "How it works ↓" in the hero lands on the evidence boundary (hierarchy D1, D8).
    <div id="evidence" className="scroll-mt-4">
      {/* The explanation column is the wider one, so its body prose keeps tier 2 short. */}
      <DetailTier2 className="grid items-start gap-x-14 gap-y-10 space-y-0 lg:grid-cols-[minmax(0,1.5fr)_minmax(0,1fr)]">
        <div className="flex min-w-0 flex-col gap-8">
          <HowItWorks statistics={statistics} evidence={evidence} />
          <DetailSection title="The DAO script">
            <dl className="text-small flex flex-col gap-2.5">
              <div>
                <dt className="text-text-dim">
                  <Facts>
                    Type script
                    <Separator /> type
                  </Facts>
                </dt>
                <dd className="mt-0.5">
                  {/* the whole code hash in designed lines, never broken where the browser
                      pleases (lane P4) */}
                  <Link
                    href="/script/0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e?hashType=type&kind=type"
                    look="key"
                  >
                    <HeadId
                      value="0x82d76d1b75fe2fd9a27dfbaa65a039221a380d76c926f378d3f81cf3e7e13f2e"
                      kind="hash"
                    />
                  </Link>
                </dd>
                <dd className="text-text-dim mt-0.5">
                  deployed in the genesis block; its code cell can never be spent
                </dd>
              </div>
              <div>
                <dt className="text-text-dim">Cell data, 8 bytes</dt>
                <dd className="max-w-measure mt-0.5">
                  <Facts>
                    0 for a deposit
                    <Separator /> the deposit&apos;s block number (u64 LE) for a withdrawal request
                  </Facts>
                </dd>
              </div>
              <div>
                <dt className="text-text-dim">Withdrawing</dt>
                <dd className="max-w-measure mt-0.5 leading-relaxed">
                  <Facts>
                    header deps: the deposit block and the request block
                    <Separator /> input since: the epoch where the cycle ends
                    <Separator /> paid out: (capacity − occupied) × AR(request) ÷ AR(deposit) +
                    occupied
                  </Facts>
                </dd>
              </div>
              <div>
                <dt className="text-text-dim">A standard deposit cell</dt>
                <dd className="mt-0.5">
                  102 bytes occupied with a secp256k1 lock: 8 + 53 + 33 + 8
                </dd>
              </div>
            </dl>
          </DetailSection>
        </div>
        {headerField}
      </DetailTier2>
    </div>
  );
}

/**
 * Tier 2, left column (hierarchy D8): what tier 1 states as figures, in words — the concept the
 * hero used to open with, how each block splits its issuance, how to read the sections' charts, and
 * every protocol caveat, then the statistics anchor block to verify against.
 */
function HowItWorks({
  statistics,
  evidence,
}: {
  statistics: DaoStatistics;
  evidence: DaoEvidence;
}) {
  return (
    <DetailSection title="How the Nervos DAO works">
      {/* R1 roles: the explanation and the protocol notes are prose (body, as the v3 board).
          Material pass v2 (7): the former two paragraphs are four, one topic each, and the two
          mechanisms are drawn as tiles between them; every sentence is kept, in its order. Set in
          the tier-2 Prose piece (material pass v2 leftovers): 14 px on a 1.7 line, on the measure. */}
      <Prose className="flex flex-col">
        <p>
          CKB locked in the Nervos DAO keeps its share of the supply. Secondary issuance, 1.344
          billion CKB a year, is split by how CKB is used: depositors are compensated with the share
          their deposits make up, miners get the share that is occupied, and the rest is burnt.
          Every block splits its share the same way: the proportions are simply how all CKB issued
          by that block is used right then. So a deposit keeps its share of all CKB through
          secondary issuance, while free CKB outside the DAO receives nothing. The depositors&apos;
          share counts phase-0 deposits, free capacity + compensation already accrued; withdrawal
          requests take no share, since a request&apos;s compensation stopped growing at the
          request.
        </p>
        <IssuanceSplit />
        {/* Hierarchy v3 (V7): how every block splits its issuance, moved from tier 1. */}
        <CapacityUse statistics={statistics} />
        <p className="mt-3.5">
          A deposit runs in cycles of 180 epochs, about 30 days, counted from the epoch it was made.
          In &ldquo;When deposits can leave&rdquo;, each bar is the CKB whose current cycle ends
          that day: six exact epochs from the indexed tip, epoch ranges rather than predicted
          calendar dates. Epoch-lock readiness alone does not prove a complete withdraw transaction;
          the required input, headers, witnesses and script execution still apply.
        </p>
        <DepositLife />
        <p className="mt-3.5">
          Protocol occupied (U) includes the genesis virtual occupied baseline; it is not the real
          occupied size of live cells. The miners&apos; share is s × U ÷ C of each block&apos;s
          secondary issuance s, paid in cellbases; the depositors&apos; share accrues via AR and is
          claimed at withdrawals. No cell can ever claim the burnt share. A hardfork could only put
          future secondary issuance to use; what is burnt stays burnt.
        </p>
        <p>
          {/* what the two headline rates are is said once, in their keys in tier 1 (lane P4) */}
          Statistics are exact to the shannon at block{' '}
          <BlockLink number={statistics.tipBlockNumber} look="inline" />; the indexed epoch is{' '}
          {evidence.tipEpoch.display}. &ldquo;Recent DAO activity&rdquo; lists deposits, withdrawal
          requests and withdrawals, newest first.
        </p>
      </Prose>
      <Link
        href={`/blocks/${statistics.tipBlockNumber}`}
        look="onward"
        className="text-small mt-2.5 inline-block"
      >
        Verify statistics anchor block {formatBlockNumber(statistics.tipBlockNumber)}
      </Link>
    </DetailSection>
  );
}

export function DaoBoard({
  statistics,
  evidence,
  depositedHistory,
  circulationHistory,
  historyError,
}: Props) {
  if (
    evidence.phase0.capacity !== statistics.totalDeposited &&
    evidence.tipBlockNumber === statistics.tipBlockNumber
  ) {
    throw new Error(
      `DAO phase-0 capacity disagrees with indexed statistics at block ${evidence.tipBlockNumber}`
    );
  }
  return (
    <div>
      {/* Hierarchy R6 / D9: hero → first section 64 px, sections 72 px apart, columns 56 px. */}
      <div data-tier="1" className="min-w-0">
        <Hero
          statistics={statistics}
          evidence={evidence}
          deposited={depositedHistory}
          ratio={circulationHistory}
          historyError={historyError}
        />
        <div className="mt-16 min-w-0">
          <Issuance statistics={statistics} />
        </div>
        <div className="mt-[72px] grid min-w-0 items-start gap-y-[72px] lg:grid-cols-2 lg:gap-x-14">
          <DaoGrows evidence={evidence} />
          <Windows evidence={evidence} />
        </div>
        <div className="mt-[72px] min-w-0">
          <Owners evidence={evidence} />
        </div>
        <div className="mt-[72px] min-w-0">
          <DaoSources />
        </div>
      </div>
      <RawEvidence evidence={evidence} statistics={statistics} />
    </div>
  );
}
