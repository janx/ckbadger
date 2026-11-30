import { type Asset } from '@/lib/api';
import { CELL_GAP_PX, ListTable, type ListColumn } from '@/components/ui/list-table';
import { AppLink } from '@/components/ui/app-link';
import { Hash } from '@/components/ui/hash';
import { ClassMark } from '@/components/ui/class-mark';
import { formatStandard } from '@/lib/standard-words';
import { CkbAmount, TokenAmount } from '@/components/ui/ckb-amount';
import { formatTokenBalanceWithRawMarker } from '@/lib/format-asset';
import { exactUnsignedInteger, formatExactDecimal } from '@/lib/exact-integer';
import { ckbAmountText, tokenFigureText } from '@/lib/amount-form';
import { Labelled } from '@/components/ui/phone-row';
import { SLOT_INDENT_PX, SlotRow, type SlotLine } from '@/components/ui/slot-row';
import { RowTag } from '@/components/ui/row-tag';
import {
  getClusterDetailHref,
  getIdentityCollectionHref,
  getMnftClassDetailHref,
  getObjectDetailHref,
  getTokenDetailHref,
} from '@/lib/detail-routes';
import { CompositionBadge } from '@/components/ui/composition-mark';
import { formatCompositionTier } from '@/lib/asset-utils';
import type { CSSProperties, ReactNode } from 'react';
import { COMPOSITION_BADGES } from '@/lib/design-tokens';
import { cn } from '@/lib/utils';
import { eventWord, standardProtocol } from '@/lib/event-words';
import { UNSERVED } from '@/lib/column-rule';
import { percentOf } from '@/lib/format-unit';
import {
  PHONE_PART_GAP_PX,
  columnPx,
  fontPx,
  phoneHead,
  slotLine,
  textPx,
} from '@/lib/type-metrics';
import {
  UNAVAILABLE,
  WIDEST_CKB_HELD,
  WIDEST_COLLECTION_HOLDERS,
  WIDEST_ROW_COUNT,
  WIDEST_TOKEN_HOLDERS,
} from '@/lib/list-bounds';
import { HeldMark, unitNode, closable, closedBy } from '@/components/ui/units';

/**
 * What every inventory column holds, measured at its step (readability F3-e, lib/list-bounds.ts):
 * names at the body step (14 px), cells at the small (13), tags, heads and notes at the meta (12),
 * and the 16 px gap after every column but the last.
 */
const name = (chars: number) => textPx(chars, fontPx('body'));
const cell = (text: string) => textPx(text.length, fontPx('small'));
const meta = (text: string) => textPx(text.length, fontPx('meta'));
/** A row tag (`RowTag`): its words at the meta step, 5 px sides and a 1 px border each side. */
const tag = (text: string) => meta(text) + 2 * 5 + 2 * 1;
/**
 * A name column's least share of the name, 12 characters at 14 px: the column takes what the
 * container gives beyond the table's sum, and a longer name ends in the one ellipsis there, the
 * row's title holding it whole.
 */
const NAME_CHARS = 12;
/** A count (holders, transfers, live, registered), or "Unavailable" before the API derives it. */
const COUNT_PX = columnPx(Math.max(cell(WIDEST_ROW_COUNT), cell(UNAVAILABLE)) + CELL_GAP_PX);
/** The H-multiplier to 2 dp ("×1.64"), or "Unavailable": the last column, no gap after it. */
const H_MULT_PX = columnPx(cell(UNAVAILABLE));

export function AssetCount({
  value,
  close,
}: {
  value: number | string | null | undefined;
  /** A run's closing mark, inside it, held to its last characters (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  const closed = (words: string) => (close === undefined ? words : closedBy(words, close, true));
  // a cell's content, the reading ink (BRIEF-ink-size-roles item 1: it was quiet)
  if (value === null || value === undefined) return <span>{closed('Unavailable')}</span>;
  if (typeof value === 'number' && (!Number.isSafeInteger(value) || value < 0))
    throw new Error(`Invalid asset count ${value}`);
  return <>{closed(exactUnsignedInteger(String(value), 'asset count').toLocaleString('en-US'))}</>;
}
export function assetHref(asset: Asset) {
  if (asset.assetType === 'token') return getTokenDetailHref(asset.id);
  if (asset.assetType === 'identity') return getIdentityCollectionHref(asset.standard, asset.id);
  if (asset.standard === 'spore') return getClusterDetailHref(asset.clusterId ?? asset.id);
  if (asset.standard === 'm-nft') return getMnftClassDetailHref(asset.id);
  return getObjectDetailHref(asset.id);
}
export interface InventoryRowsProps {
  rows: readonly Asset[];
  assetType: Asset['assetType'];
}
// ── F2 objects (round 2): the Inventory board's rows ──
/**
 * Occupied capacity in a row: the summary form (R5), whole CKB from 1,000 up (it is bytes, so
 * mostly whole), an amount with a fraction cut and titled with its exact value (IV-06).
 */
function OccupiedCkb({ shannons }: { shannons: bigint }) {
  return (
    <CkbAmount form="summary" shannons={shannons} signed={false} tone="inherit" unit={false} />
  );
}
/** The thumbnail frame of a collection row: crystal / copper for the fully on-chain tiers (IV-10). */
function thumbFrame(tier: Asset['compositionTier']): CSSProperties | undefined {
  if (tier !== 'pure_ckb' && tier !== 'btc_ckb') return undefined;
  return {
    backgroundImage: COMPOSITION_BADGES[tier].frame,
    backgroundClip: 'padding-box, border-box',
    backgroundOrigin: 'padding-box, border-box',
    border: '1px solid transparent',
  };
}
/** The occupied CKB of a phone row's quiet line, with its share of what the cells hold. */
function occupiedPart(a: Asset): ReactNode {
  const { held, occupied } = heldAndOccupied(a);
  if (occupied === null) return 'occupied unavailable';
  return (
    <span key="occupied" className="whitespace-nowrap">
      <Labelled label="occupied" after>
        <CkbAmount form="summary" shannons={occupied} signed={false} tone="plain" />
      </Labelled>
      {held !== null && held > BigInt(0) && ` (${percentOf(occupied, held)})`}
    </span>
  );
}

/** An exact count and its noun, singular for one ("1 holder", "93 objects"): a named figure. */
function Counted({
  value,
  noun,
  one = noun,
}: {
  value: number | string | null | undefined;
  noun: string;
  one?: string;
}) {
  return (
    <Labelled label={value === 1 || value === '1' ? one : noun} after>
      <AssetCount value={value} />
    </Labelled>
  );
}

/** The H-multiplier, named, to 2 dp and grouped as the table writes it (PA-09). */
function hMultiplierPart(a: Asset): ReactNode {
  return (
    <Labelled key="hm" label="CKB held ÷ occupied">
      <HMultiplier value={a.hMultiplier} />
    </Labelled>
  );
}

/**
 * Line 1 of an inventory row on a phone (the phone-rows board's head(): 287 of 328 px there for
 * "Wrapped CKB" and its tag beside "30,879,240 CKB"): the class's mark and its 6 px (18), a name of
 * 18 characters at the key's 14 px (151.2), the 12 px between the parts and the widest CKB a row's
 * cells hold at the key's step, "99,999,999,999" (WIDEST_CKB_HELD, 117.6) and " CKB" at the unit's
 * 12 px (28.8): 327.6 of a 360 px phone's 328 px line, 357.6 at 390 leaving 21 characters. The
 * tags stand on line 2, where the board drew the symbol's beside the name: beside the widest figure
 * a name and its tags would have 18 characters between them. A longer name drops the widest figure
 * under it, whole and right-aligned (PhoneRow's rule).
 */
const INVENTORY_PHONE_HEAD_PX = phoneHead(
  'inventory',
  12 +
    6 +
    textPx(18, fontPx('body')) +
    PHONE_PART_GAP_PX +
    textPx(WIDEST_CKB_HELD.length, fontPx('body')) +
    textPx(' CKB'.length, fontPx('meta'))
);

const INVENTORY_MARK = { token: 'tokens', object: 'objects', identity: 'identities' } as const;

/*
 * The held lines of an inventory row on a phone, each at its widest (I2, READ-E E4; `slotLine`):
 * the mark's indent (18), the start, the 12 px between the parts and the end, every figure and its
 * name at the line's 13 px, a tag at its 12 px with its 5 px sides and 1 px border. Two facts that
 * do not share a 360 px phone's 328 px line at their widest are two lines on every row: a
 * collection's live objects (of the minted, "99,999,999 of 99,999,999 objects", 249.6) and the
 * ratio ("CKB held ÷ occupied" and its widest, as wide as "Unavailable", 241.8) stand alone.
 */
const at13 = (text: string) => textPx([...text].length, fontPx('small'));
const tagPx = (words: string) => textPx([...words].length, fontPx('meta')) + 2 * 5 + 2 * 1;
const counted = (count: string, noun: string) => at13(`${count} ${noun}`);
/** A count as wide as its widest value or "Unavailable", which it writes before the API derives it. */
const widest = (count: string) => (count.length > UNAVAILABLE.length ? count : UNAVAILABLE);
/** "CKB held ÷ occupied" and the ratio, as wide as "Unavailable" (its column's bound, H_MULT_PX). */
const RATIO_PX = at13(`CKB held ÷ occupied ${UNAVAILABLE}`);
const held = (line: string, start: number, end: number) =>
  slotLine('inventory', line, SLOT_INDENT_PX.mark + start + PHONE_PART_GAP_PX + end);
/** 999,999 holders | Unavailable transfers: 310.8 px. */
const TOKEN_COUNTS_PX = held(
  'token counts',
  counted(WIDEST_TOKEN_HOLDERS, 'holders'),
  counted(UNAVAILABLE, 'transfers')
);
/** The ratio | sUDT, the one standard a token row tags: 312.6 px. */
const TOKEN_RATIO_PX = held('token ratio', RATIO_PX, tagPx(formatStandard('sudt')));
/** Spore or m-NFT | its composition, at its widest "Composition unavailable": 257.4 px. */
const OBJECT_KIND_PX = held(
  'object kind',
  Math.max(...['spore', 'm-nft'].map((s) => tagPx(formatStandard(s)))),
  at13('Composition unavailable')
);
/** 99,999 holders | 99,999,999 activities: 303 px. */
const OBJECT_COUNTS_PX = held(
  'object counts',
  counted(WIDEST_COLLECTION_HOLDERS, 'holders'),
  counted(WIDEST_ROW_COUNT, 'activities')
);
/** Unavailable live | 99,999,999 holders: 295.2 px. */
const IDENTITY_COUNTS_PX = held(
  'identity counts',
  counted(widest(WIDEST_ROW_COUNT), 'live'),
  counted(WIDEST_ROW_COUNT, 'holders')
);
/**
 * An identity system's count of all it ever made, in its own word (polish lane L's fix round,
 * READ-L L2: every system said "ever registered", a did:ckb identity is created, a .bit Cell
 * minted): "ever registered", "ever created", "ever minted" from the one vocabulary.
 */
const IDENTITY_STANDARDS = ['dotbit', 'bit_cell', 'dotcell', 'did_ckb'] as const;
const everMade = (standard: string) => `ever ${eventWord(standardProtocol(standard), 'create')}`;
/** Unavailable ever registered (the widest word) | its standard, at its widest ".bit Cell": 317.4 px. */
const IDENTITY_REGISTERED_PX = held(
  'identity registered',
  Math.max(...IDENTITY_STANDARDS.map((s) => counted(widest(WIDEST_ROW_COUNT), everMade(s)))),
  Math.max(...IDENTITY_STANDARDS.map((s) => tagPx(formatStandard(s))))
);

/**
 * An inventory row on a phone: the lists' one slot row (components/ui/slot-row.tsx; polish
 * 2026-11-26, finding 7.1), every column of the table on its line and in its place, on every row:
 * the class's mark, the name and the CKB its cells hold, the figure the list sorts by; then the
 * class's facts, each line a start and an end held at its right edge. It was a run of named figures
 * joined by "·" that wrapped where its strings ran out, its break points different on every row.
 *
 * - a token: its holders | its transfers; its supply (in its symbol: the symbol's tag said it a
 *   second time); CKB held ÷ occupied | its standard where it is not xUDT;
 * - an object collection: its standard | its composition chip (the owner's rule: on every row of an
 *   object list, held at the right edge as it was); its live objects, of the minted where they
 *   differ; its holders | its activities, where the indexer has counted them; CKB held ÷ occupied;
 * - an identity system: live | holders; ever registered | its standard where it is not its name;
 *   the CKB its cells occupy.
 *
 * Each held line is budgeted at its widest (above); a supply, in the token's own decimals and
 * symbol, has no widest and holds no end.
 *
 * What a row leaves (a token's occupied CKB, the transfers of the last 24 h) is its title, as the
 * table's row's.
 */
function InventoryPhoneRow({
  asset: a,
  common,
}: {
  asset: Asset;
  /** ListTable's rule: whether the row's value of a column is that column's own (polish 2.6). */
  common: (key: string) => boolean;
}) {
  const standard = formatStandard(a.standard);
  const { held } = heldAndOccupied(a);
  const row = (facts: SlotLine[]) => (
    <SlotRow
      testId="inventory-row-mobile"
      head={INVENTORY_PHONE_HEAD_PX}
      keys={{ name: 'identity', bar: 'bar' }}
      // its 12 px written as a class too, so the first line's measure reads it
      lead={<ClassMark kind={INVENTORY_MARK[a.assetType]} size={12} className="mr-1.5 h-3 w-3" />}
      indent="mark"
      name={
        <AppLink href={assetHref(a)} look="key" className="font-medium">
          {(a.assetType === 'token' ? (a.name ?? a.symbol) : a.name) || (
            <Hash hash={a.id} size="tight" className="text-small" />
          )}
        </AppLink>
      }
      figure={
        held === null ? (
          'CKB held unavailable'
        ) : (
          <CkbAmount form="summary" shannons={held} signed={false} tone="plain" />
        )
      }
      facts={facts}
    />
  );
  if (a.assetType === 'token')
    return row([
      {
        key: 'counts',
        start: <Counted value={a.holdersCount} noun="holders" one="holder" />,
        end: <Counted value={a.transfersCount} noun="transfers" one="transfer" />,
        budget: TOKEN_COUNTS_PX,
      },
      {
        key: 'supply',
        start: (
          <Labelled label="supply">
            {a.totalSupply === null ? (
              'unavailable'
            ) : (
              <TokenAmount form="summary" amount={a.totalSupply} decimals={a.decimals} />
            )}
            {a.symbol && ` ${a.symbol}`}
          </Labelled>
        ),
      },
      {
        key: 'ratio',
        start: hMultiplierPart(a),
        back: common('hm') ? 'start' : undefined,
        end: a.standard !== 'xudt' && a.standard !== 'xudt_compatible' && (
          <RowTag>{standard}</RowTag>
        ),
        budget: TOKEN_RATIO_PX,
      },
    ]);
  if (a.assetType === 'object')
    return row([
      {
        key: 'kind',
        start: <RowTag>{standard}</RowTag>,
        end: a.compositionTier ? (
          <CompositionBadge tier={a.compositionTier} size="sm" />
        ) : (
          // the row's composition, its state where unread: the row's ink (BRIEF-ink-size-roles item 1)
          <span>Composition unavailable</span>
        ),
        budget: OBJECT_KIND_PX,
      },
      { key: 'objects', tone: 'body', start: <LiveObjects asset={a} /> },
      {
        key: 'counts',
        start: <Counted value={a.holdersCount} noun="holders" one="holder" />,
        // Round 3 (contracts L2): a count the indexer has not derived yet says nothing.
        end: a.activitiesCount !== null && (
          <Counted value={a.activitiesCount} noun="activities" one="activity" />
        ),
        budget: OBJECT_COUNTS_PX,
      },
      { key: 'ratio', start: hMultiplierPart(a), back: common('hm') ? 'start' : undefined },
    ]);
  return row([
    {
      key: 'counts',
      start: <Counted value={a.liveCount} noun="live" />,
      end: <Counted value={a.holdersCount} noun="holders" one="holder" />,
      budget: IDENTITY_COUNTS_PX,
    },
    {
      key: 'registered',
      start: <Counted value={a.totalSupply} noun={everMade(a.standard)} />,
      end: a.name !== standard && <RowTag>{standard}</RowTag>,
      budget: IDENTITY_REGISTERED_PX,
    },
    { key: 'occupied', start: occupiedPart(a) },
  ]);
}

/** A collection's live objects, of the minted where they differ ("2,712 of 2,811 objects"). */
function LiveObjects({ asset: a }: { asset: Asset }) {
  const differs =
    a.liveCount !== null && a.totalSupply !== null && String(a.liveCount) !== a.totalSupply;
  if (!differs) return <Counted value={a.liveCount} noun="objects" one="object" />;
  return (
    <Labelled label="objects" after>
      <AssetCount value={a.liveCount} /> of <AssetCount value={a.totalSupply} />
    </Labelled>
  );
}

/**
 * Each plain column head as its words in an inline box (a bar column keeps its scale head). The
 * page is unchanged; the table survey then measures the words, not the whole head cell.
 */
export function wordHeads<T>(columns: readonly ListColumn<T>[]): ListColumn<T>[] {
  return columns.map((c) =>
    c.header === undefined ? { ...c, header: <span>{unitNode(c.label)}</span> } : c
  );
}

// ── Table-rows round, lane L2 (board Lists.dc.html): one 40 px line per row, one bright name;
// what leaves the row is in its title and on the detail page. ──

/** CKB held and occupied, parsed once; occupied above held is an upstream bug. */
function heldAndOccupied(a: Asset): { held: bigint | null; occupied: bigint | null } {
  const held =
    a.ownedCapacity === null ? null : exactUnsignedInteger(a.ownedCapacity, `${a.id} capacity`);
  const occupied =
    a.ownedKnowledge === null ? null : exactUnsignedInteger(a.ownedKnowledge, `${a.id} occupied`);
  if (held !== null && occupied !== null && occupied > held)
    throw new Error(`${a.id}: occupied capacity exceeds held capacity`);
  return { held, occupied };
}

/** "100.00000001 CKB held · 61 CKB occupied (61.0%)" for a row's title. */
function heldTitle(a: Asset): string {
  const { held, occupied } = heldAndOccupied(a);
  const parts = [
    held === null ? 'CKB held unavailable' : `${ckbAmountText(held, 'exact')} CKB held`,
  ];
  if (occupied === null) parts.push('occupied unavailable');
  else
    parts.push(
      `${ckbAmountText(occupied, 'exact')} CKB occupied${held !== null && held > BigInt(0) ? ` (${percentOf(occupied, held)})` : ''}`
    );
  return parts.join(' · ');
}

const countText = (value: number | string | null | undefined, one: string, many: string) =>
  value === null || value === undefined
    ? `${many} unavailable`
    : `${exactUnsignedInteger(String(value), many).toLocaleString('en-US')} ${value === 1 || value === '1' ? one : many}`;

/**
 * The H-multiplier as the route states it (`hMultiplier`, cut at two places by the route: part A2,
 * S5), "×" and its whole part grouped, in the row and its title alike (lane exactness, part B5:
 * the page read it into a ratio and cut it a second time, formatHMultiplier, and its title wrote
 * the value bare). A value not at two places is no figure of the route's, refused by name.
 */
function hMultiplierText(value: string): string {
  if (!/^(0|[1-9]\d*)\.\d{2}$/.test(value))
    throw new Error(
      `H-multiplier ${JSON.stringify(value)} is not the route’s figure, cut at two places`
    );
  return `×${formatExactDecimal(value, 'H-multiplier')}`;
}

/** The H-multiplier for the row (`hMultiplierText`), or "Unavailable" where the route has none. */
function HMultiplier({ value }: { value: string | null }) {
  if (value === null) return <span>Unavailable</span>;
  return <span>{hMultiplierText(value)}</span>;
}

/**
 * The CKB-held column: the amount in its summary form (cut, never rounded, its exact value in its
 * title; readability R5), right aligned under its own head (readability B5,
 * plan §7.6: a bar on a linear scale to the page's largest holding was a 1–3 px stub on most rows,
 * and its head stood over the bar, not over the sorted figure). The figure shows the magnitude.
 * Its head, "CKB held in its cells" (21 characters at 12 px, 151.2), is wider than the widest
 * amount, "99,999,999,999" (14 at 13 px, 109.2); with the 16 px gap, 168 px.
 */
const HELD_LABEL = 'CKB held in its cells';
export const HELD_COLUMN: ListColumn<Asset> = {
  key: 'capacity',
  label: HELD_LABEL,
  // the head at the meta step, wider than the widest amount, and the gap
  minWidth: columnPx(Math.max(meta(HELD_LABEL), cell(WIDEST_CKB_HELD)) + CELL_GAP_PX),
  numeric: true,
  render: (a) => {
    const { held } = heldAndOccupied(a);
    if (held === null) return <span>Unavailable</span>;
    return <CkbAmount form="summary" shannons={held} signed={false} tone="inherit" unit={false} />;
  },
};

/**
 * CKB held ÷ occupied, a token's and a collection's: a figure in a cell, the reading ink
 * (BRIEF-ink-size-roles item 1: the column was quiet). It says its figure, so the table's one rule
 * (lib/column-rule.ts, polish 2.6) sets back the value most rows of the page say, the `×1.00` of a
 * cell that holds no CKB beyond what it occupies, and the rows that hold more stand out.
 */
const RATIO_COLUMN: ListColumn<Asset> = {
  key: 'hm',
  label: 'CKB held ÷ occupied',
  minWidth: H_MULT_PX,
  numeric: true,
  // a ratio the route did not serve is never the column's own value (I2, READ-E E10)
  says: (a) => (a.hMultiplier === null ? UNSERVED : hMultiplierText(a.hMultiplier)),
  render: (a) => <HMultiplier value={a.hMultiplier} />,
};

/**
 * The symbol a token row tags beside its name: none where the token has no name (its symbol is the
 * name the row writes) or where the symbol is the name (polish lane O, 6.4: 26 of 50 rows drew
 * `Seal [Seal]`, the chip saying the name again).
 */
function symbolTag(a: Asset): string | null {
  if (!a.name || !a.symbol) return null;
  return a.symbol.trim() === a.name.trim() ? null : a.symbol;
}

/** Board tokens row: 16 px mark, the name bright, the symbol a tag, a set-back tag for sUDT. */
function TokenName({ asset: a }: { asset: Asset }) {
  const symbol = symbolTag(a);
  return (
    <span className="flex min-w-0 items-center gap-2">
      <ClassMark kind="tokens" size={16} />
      <AppLink look="key" href={assetHref(a)} className="text-body leading-row min-w-0 truncate">
        {a.name ?? a.symbol ?? <Hash hash={a.id} size="row" className="text-small" />}
      </AppLink>
      {symbol !== null && <RowTag>{symbol}</RowTag>}
      {a.standard !== 'xudt' && a.standard !== 'xudt_compatible' && (
        <RowTag className="text-text-dim">{formatStandard(a.standard)}</RowTag>
      )}
    </span>
  );
}

function tokenTitle(a: Asset): string {
  const symbol = symbolTag(a);
  return [
    a.name ?? a.symbol ?? a.id,
    ...(symbol === null ? [] : [symbol]),
    formatStandard(a.standard),
    `${countText(a.transfers24h, 'transfer', 'transfers')} in 24 h`,
    heldTitle(a),
    a.totalSupply === null
      ? 'supply unavailable'
      : `supply ${formatTokenBalanceWithRawMarker(a.totalSupply, a.decimals)}${a.symbol ? ` ${a.symbol}` : ''}`,
    a.hMultiplier === null
      ? 'CKB held ÷ occupied unavailable'
      : `CKB held ÷ occupied ${hMultiplierText(a.hMultiplier)}`,
  ].join(' · ');
}

/**
 * The supply column's width: 19 characters of a supply, "100,000,000,000,000" (a hundred trillion
 * whole units, 148.2 at 13 px), or the widest supply the page shows as it is written, and the gap
 * (polish lane O, 6.4: a supply wider than the column ended in an ellipsis, "10,096,027,612,331…",
 * beside a name column with room to spare; a number takes room from its neighbour, never an
 * ellipsis, and the name column is the flexible one).
 */
/**
 * The supply column's bound (READ-O O12): a 27-character figure, nine groups. A raw supply is
 * written whole with " (raw)" (a u128 at its largest, 57 characters), and the unbounded column let
 * one such row push its page's table past a 1280 window's container into phone rows. Bounded, one
 * row adds at most 62.4 px to the table's minimum over the 19-character floor, which moves no
 * standard viewport's form; a longer figure breaks after a thousands separator (`TokenAmount`'s
 * `wrap`, the cell `!whitespace-normal`), every digit kept, the other rows unaffected.
 */
const SUPPLY_BOUND = '100,000,000,000,000,000,000';

function supplyColumnPx(rows: readonly Asset[]): number {
  const widest = Math.max(
    cell('100,000,000,000,000'),
    ...rows.map((a) =>
      cell(
        a.totalSupply === null
          ? 'Unavailable'
          : tokenFigureText(a.totalSupply, a.decimals, 'summary')
      )
    )
  );
  return columnPx(Math.min(widest, cell(SUPPLY_BOUND)) + CELL_GAP_PX);
}

function tokenColumns(rows: readonly Asset[]): ListColumn<Asset>[] {
  return [
    {
      key: 'identity',
      label: 'Token',
      // The flexible column: the 16 px mark, a name (NAME_CHARS), the symbol's tag (a symbol of 8
      // characters) and the "sUDT" tag, 8 px apart, and the gap: 267.2. It was 240.
      minWidth: columnPx(
        16 + 8 + name(NAME_CHARS) + 8 + tag('x'.repeat(8)) + 8 + tag('sUDT') + CELL_GAP_PX
      ),
      width: 'auto',
      render: (a) => <TokenName asset={a} />,
    },
    {
      key: 'holders',
      label: 'Holders',
      minWidth: COUNT_PX,
      numeric: true,
      render: (a) => (
        <span>
          <AssetCount value={a.holdersCount} />
        </span>
      ),
    },
    {
      key: 'activity',
      label: 'Transfers',
      minWidth: COUNT_PX,
      numeric: true,
      render: (a) => (
        <span>
          <AssetCount value={a.transfersCount} />
        </span>
      ),
    },
    {
      key: 'supply',
      label: 'Supply',
      minWidth: supplyColumnPx(rows),
      numeric: true,
      // Every digit: on one line up to the column's bound (the column is as wide as its widest
      // supply under it), past it broken after a thousands separator (READ-O O12); its exact value
      // in its title where the summary form shortened it. A figure in a cell, the reading ink
      // (BRIEF-ink-size-roles item 1: the column was quiet).
      className: '!whitespace-normal',
      render: (a) =>
        a.totalSupply === null ? (
          <span>Unavailable</span>
        ) : (
          <span>
            <TokenAmount form="summary" amount={a.totalSupply} decimals={a.decimals} wrap />
          </span>
        ),
    },
    HELD_COLUMN,
    RATIO_COLUMN,
  ];
}

/** A count column of one inventory table: exact, right-aligned, in its own inline box. */
function countColumn(
  key: string,
  label: string,
  value: (a: Asset) => number | string | null | undefined
): ListColumn<Asset> {
  return {
    key,
    label,
    minWidth: COUNT_PX,
    numeric: true,
    render: (a) => (
      <span>
        <AssetCount value={value(a)} />
      </span>
    ),
  };
}

/**
 * Board objects row: a 24 px mark in the collection's frame (crystal / copper for the fully
 * on-chain tiers, IV-10), the name bright, then the standard as a tag and the composition: a fully
 * on-chain tier as the site's one composition badge (IV-24), 18 px tall as a tag is, an off-chain
 * tier as a tag. The mark overhangs the 18 px line by 3 px each way, so the row stays 41 px.
 */
function CollectionName({ asset: a }: { asset: Asset }) {
  const frame = thumbFrame(a.compositionTier);
  return (
    <span className="flex min-w-0 items-center gap-2">
      <span
        data-thumb-frame={frame ? (a.compositionTier ?? undefined) : undefined}
        className={cn(
          '-my-[3px] flex h-6 w-6 shrink-0 items-center justify-center',
          !frame && 'border-base-border border'
        )}
        style={frame}
      >
        <ClassMark kind="objects" size={12} />
      </span>
      <AppLink look="key" href={assetHref(a)} className="text-body leading-row min-w-0 truncate">
        {a.name || <Hash hash={a.id} size="row" className="text-small" />}
      </AppLink>
      <RowTag>{formatStandard(a.standard)}</RowTag>
      {a.compositionTier === 'pure_ckb' || a.compositionTier === 'btc_ckb' ? (
        // One class, one hue (readability 2026-11-18): the frame and ink of COMPOSITION_BADGES, as
        // the filter chip above the list and the phone row draw it; the accent row tag drew
        // BTC+CKB in Pure CKB's jade.
        <CompositionBadge tier={a.compositionTier} size="sm" />
      ) : a.compositionTier ? (
        <RowTag>{formatCompositionTier(a.compositionTier)}</RowTag>
      ) : (
        <RowTag>Composition unavailable</RowTag>
      )}
    </span>
  );
}

/** Live items, and a dim "/ N" only when minted differs from live (board objects). */
function LiveOfMinted({ asset: a }: { asset: Asset }) {
  const differs =
    a.liveCount !== null && a.totalSupply !== null && String(a.liveCount) !== a.totalSupply;
  return (
    <span>
      <AssetCount value={a.liveCount} />
      {/* the minted figure, a figure in a cell: the reading ink at the cell's 13 px, the slash
          between the two quiet (BRIEF-ink-size-roles items 1 and 2: " / N" was quiet at 12 px) */}
      {differs && (
        <span data-role="minted">
          <HeldMark mark={<span className="text-text-dim">/</span>} />{' '}
          <AssetCount value={a.totalSupply} />
        </span>
      )}
    </span>
  );
}

function objectTitle(a: Asset): string {
  return [
    a.name || a.id,
    formatStandard(a.standard),
    a.id,
    // its items' making in their own word: a Spore cluster's minted, an m-NFT class's issued
    `${countText(a.liveCount, 'live', 'live')} of ${countText(a.totalSupply, eventWord(standardProtocol(a.standard), 'create'), eventWord(standardProtocol(a.standard), 'create'))}`,
    heldTitle(a),
    a.hMultiplier === null
      ? 'CKB held ÷ occupied unavailable'
      : `CKB held ÷ occupied ${hMultiplierText(a.hMultiplier)}`,
  ].join(' · ');
}

function objectColumns(): ListColumn<Asset>[] {
  return [
    {
      key: 'identity',
      label: 'Collection',
      // The flexible column: the 24 px framed thumb, the name's first 10 characters, the
      // standard's tag ("m-NFT", "Spore") and the widest composition tag, "Composition
      // unavailable", 8 px apart, and the gap: 373.6. Ten, not NAME_CHARS' 12: beside the widest
      // tags the table keeps its form at a 1024 px window (976 px of content; 984 with 12). It was
      // 300, which the tags alone could fill.
      minWidth: columnPx(
        24 + 8 + name(10) + 8 + tag('m-NFT') + 8 + tag('Composition unavailable') + CELL_GAP_PX
      ),
      width: 'auto',
      render: (a) => <CollectionName asset={a} />,
    },
    {
      key: 'live',
      label: 'Live items',
      // Six digits live and " / 999,999" minted beside them (the largest collections hold
      // thousands), both at the cell's 13 px, and the gap: 54.6 + 78 + 16 = 148.6. It was 142.6,
      // the minted figure at the meta step (BRIEF-ink-size-roles item 2); the table's sum, 973, is
      // within a 1024 px window's 976.
      minWidth: columnPx(cell('999,999') + cell(' / 999,999') + CELL_GAP_PX),
      numeric: true,
      render: (a) => <LiveOfMinted asset={a} />,
    },
    countColumn('holders', 'Holders', (a) => a.holdersCount),
    {
      key: 'activity',
      label: 'Activity',
      // Eight digits (a count not derived yet says nothing, never "Unavailable") and the gap.
      minWidth: columnPx(cell(WIDEST_ROW_COUNT) + CELL_GAP_PX),
      numeric: true,
      // Round 3 (contracts L2): a collection's count is null (unknown) on the cached list until
      // the indexer has derived it — say nothing rather than a stand-in.
      render: (a) =>
        a.activitiesCount === null ? null : (
          <span>
            <AssetCount value={a.activitiesCount} />
          </span>
        ),
    },
    HELD_COLUMN,
    RATIO_COLUMN,
  ];
}

/** An identity system's name, bright, with its standard as a tag when the name is not it. */
function SystemName({ asset: a }: { asset: Asset }) {
  const standard = formatStandard(a.standard);
  return (
    <span className="flex min-w-0 items-center gap-2">
      <ClassMark kind="identities" size={16} />
      <AppLink look="key" href={assetHref(a)} className="text-body leading-row min-w-0 truncate">
        {a.name || <Hash hash={a.id} size="row" className="text-small" />}
      </AppLink>
      {a.name !== standard && <RowTag>{standard}</RowTag>}
    </span>
  );
}

function identityTitle(a: Asset): string {
  const standard = formatStandard(a.standard);
  return [
    a.name || a.id,
    ...(a.name === standard ? [] : [standard]),
    countText(a.liveCount, 'live', 'live'),
    countText(a.totalSupply, everMade(a.standard), everMade(a.standard)),
    countText(a.holdersCount, 'holder', 'holders'),
    heldTitle(a),
  ].join(' · ');
}

function identityColumns(): ListColumn<Asset>[] {
  return [
    {
      key: 'identity',
      label: 'System',
      // The flexible column: the 16 px mark, a name (NAME_CHARS) and the widest standard's tag,
      // ".bit Cell", 8 px apart, and the gap: 225.6. It was 200.
      minWidth: columnPx(16 + 8 + name(NAME_CHARS) + 8 + tag('.bit Cell') + CELL_GAP_PX),
      width: 'auto',
      render: (a) => <SystemName asset={a} />,
    },
    countColumn('live', 'Live now', (a) => a.liveCount),
    // a column of four systems, each with its own word for being made: its label is none of them
    // (polish lane L's fix round, READ-L L2); each row's title says its own ("656 ever minted")
    countColumn('minted', 'All time', (a) => a.totalSupply),
    countColumn('holders', 'Holders', (a) => a.holdersCount),
    HELD_COLUMN,
    {
      key: 'occupied',
      label: 'Occupied',
      // Occupied CKB whole from 1,000 up, "99,999,999,999" (wider than "Unavailable"); the last
      // column, no gap after it. It was 130.
      minWidth: columnPx(Math.max(cell(WIDEST_CKB_HELD), cell(UNAVAILABLE))),
      numeric: true,
      // a figure in a cell, the reading ink (BRIEF-ink-size-roles item 1: the column was quiet)
      render: (a) => {
        const { occupied } = heldAndOccupied(a);
        return (
          <span>{occupied === null ? 'Unavailable' : <OccupiedCkb shannons={occupied} />}</span>
        );
      },
    },
  ];
}

export function InventoryRows({ rows, assetType }: InventoryRowsProps) {
  if (assetType === 'token')
    return (
      <ListTable
        label="Tokens"
        columns={wordHeads(tokenColumns(rows))}
        rows={rows}
        rowKey={(a) => a.id}
        empty="No tokens."
        density="row"
        rowTitle={tokenTitle}
        mobileRow={(a, _wide, common) => <InventoryPhoneRow asset={a} common={common} />}
      />
    );
  if (assetType === 'object')
    return (
      <ListTable
        label="Object collections"
        columns={wordHeads(objectColumns())}
        rows={rows}
        rowKey={(a) => a.id}
        empty="No objects."
        density="row"
        rowTitle={objectTitle}
        mobileRow={(a, _wide, common) => <InventoryPhoneRow asset={a} common={common} />}
      />
    );
  return (
    <ListTable
      label="Identity systems"
      columns={wordHeads(identityColumns())}
      rows={rows}
      rowKey={(a) => a.id}
      empty="No identities."
      density="row"
      rowTitle={identityTitle}
      mobileRow={(a, _wide, common) => <InventoryPhoneRow asset={a} common={common} />}
    />
  );
}

// a closing mark after it goes inside it, held to its last characters (`close`; lane C6's second
// fix round, T2)
closable(AssetCount);
