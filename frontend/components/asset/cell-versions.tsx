'use client';
import { Facts, Separator, unitNode, unitText } from '@/components/ui/units';
import { itemVersionHeadline, type ItemFeedSubject } from '@/lib/feed-headlines';
import { WHEN_BLOCK_PX, WhenBlock } from '@/components/ui/when-block';
import { formatCount } from '@/lib/format-count';
import { FoldToggle } from '@/components/ui/fold-toggle';
import { transactionAtCellHref } from '@/lib/tx-cell-link';
import { useId, useState, type ReactNode, type CSSProperties } from 'react';
import type { ItemCellVersions, ItemCellVersion, ItemCellVersionRow } from '@/lib/api';
import { AppLink } from '@/components/ui/app-link';
import { CellBar } from '@/components/ui/cell-bar';
import { Hash } from '@/components/ui/hash';
import { DetailSection } from '@/components/ui/detail-layout';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { cellOwnerLockPart } from '@/components/ui/lock-kind';
import { cn } from '@/lib/utils';
import { versionFree } from '@/lib/held-point';
import { columnVoice } from '@/lib/column-rule';
import { sameScript, versionChange } from '@/lib/version-change';
import { columnPx, fontPx, textPx } from '@/lib/type-metrics';

/**
 * The last column: "Consumed in transaction →" on one line at the row's 13 px (polish lane M, 4.10:
 * it broke onto two lines in 160 px on every row). Its 25 glyphs are 195 px by the model; Chrome
 * lays the run out at 195.03 px (measured at 1440, DPR 2), so the column keeps one whole pixel
 * spare: 196.
 */
const CONSUMED_PX = columnPx(textPx('Consumed in transaction →'.length, fontPx('small')), 1);
export interface CellVersionsProps {
  history: ItemCellVersions;
  subject: string;
  // ── F2 objects (round 2, OB-9 / OB-M7): the Object / Mnft board's "CKB held in its cell" ──
  /**
   * Section title. By default the section is the versions themselves, "Cell versions" run on
   * their count (rubbing × Song print, phase 5, D13); a caller that names it otherwise (the
   * boards' "CKB held") gives the whole heading.
   */
  title?: string;
  actions?: ReactNode;
  intro?: ReactNode;
  /**
   * Label the first cell "At minting" and the live one "Now", draw each bar to scale against the
   * largest cell with its free part, as the Object and Mnft boards do.
   */
  life?: boolean;
  /**
   * In `life` mode, versions that are not one cell handed on (an m-NFT token id issued more than
   * once; re-sync round E, round 7, P2): each is labelled by what made it and its own state, "·
   * live" or "· spent", and compared with nothing: an issue is unrelated to the one before it, so
   * each draws its own bar and owner (fix round, READ-M M4).
   */
  eachByItsState?: boolean;
  /**
   * F2 identities (round 2): what the cell's lock address is to this item. A `.cell` name is held
   * under a lock every name shares; its owner is in the data, so the line says "Lock" there.
   */
  lockAddressLabel?: string;
  /**
   * Whose versions these are, as the item's feed names its rows (fix round, READ-M M4): a version
   * is worded by what made it, the route's `createdBy`, through the feed's own path
   * (`itemVersionHeadline`), so the version and the feed row of one transaction say one thing.
   */
  item: ItemFeedSubject;
  /**
   * The rows' CKB held and free take the list's one rule of the quiet (lib/column-rule.ts, the
   * table's `says`): a pair more than half the versions say steps back into the dim ink, so a
   * version whose CKB changed stands out (polish lane Y, Y2; the closing review's P2-10, "a
   * column that says nothing": every version of a .cell name said "240 CKB · 36 CKB free"). Every
   * row keeps its figures. Asked for by an identity's page.
   */
  commonQuiet?: boolean;
}
export function CellVersions({
  history,
  subject,
  title,
  actions,
  intro,
  life = false,
  eachByItsState = false,
  lockAddressLabel = 'Owner',
  item,
  commonQuiet = false,
}: CellVersionsProps) {
  const [active, setActive] = useState<string | null>(null);
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set());
  const foldId = useId();
  if (history.total !== history.data.length)
    throw new Error(
      `${subject}: incomplete cell-version history (${history.data.length}/${history.total})`
    );
  let previous: ItemCellVersion | undefined;
  for (const v of history.data) {
    const position = `${v.txHash}:${v.outputIndex}`;
    if (
      previous &&
      (v.blockNumber < previous.blockNumber ||
        (v.blockNumber === previous.blockNumber && v.txIndex < previous.txIndex))
    )
      throw new Error(`${subject}: cell versions out of order at ${position}`);
    previous = v;
    if (
      Object.values(v.anatomy).some((n) => !Number.isSafeInteger(n) || n < 0) ||
      v.anatomy.capacityBytes !== 8
    )
      throw new Error(`${position}: invalid cell anatomy`);
    const bytes = Object.values(v.anatomy).reduce((sum, n) => sum + BigInt(n), BigInt(0));
    const occupied = exactUnsignedInteger(v.occupiedCapacity, `${position} occupied`);
    if (bytes * BigInt(100000000) !== occupied)
      throw new Error(`${position}: anatomy does not equal occupied capacity`);
    if (occupied > exactUnsignedInteger(v.capacity, `${position} capacity`))
      throw new Error(`${position}: occupied exceeds capacity`);
  }
  const largest = history.data.reduce(
    (max, v) => (BigInt(v.capacity) > max ? BigInt(v.capacity) : max),
    BigInt(0)
  );
  const scaled = (capacity: string) =>
    largest === BigInt(0)
      ? '0%'
      : `${Number(((BigInt(capacity) * BigInt(200000)) / largest + BigInt(1)) / BigInt(2)) / 1000}%`;
  // a token issued more than once: each issue is its own cell, compared with nothing
  const unrelated = life && eachByItsState;
  // what a row says of its CKB, its held and its free (the route's), for the list's rule
  const saysCkb = (v: ItemCellVersion) =>
    `${v.capacity}:${versionFree(v, `cell version ${v.txHash}:${v.outputIndex}`)}`;
  const commonCkb = commonQuiet ? columnVoice(history.data.map(saysCkb)).common : null;
  // A row leads with what made its version (fix round, READ-M M4: the page compared two versions'
  // fields), the live one "· current", an issue of a token "· live" or "· spent"; an action the
  // vocabulary has no word for is said verbatim, never hidden
  const label = (v: ItemCellVersionRow) => {
    const headline = itemVersionHeadline(v.createdBy, v.txHash, item);
    const words = [headline.text, ...(headline.raw ?? [])].filter(Boolean).join(' · ');
    return unrelated
      ? `${words} · ${v.isLive ? 'live' : 'spent'}`
      : `${words}${v.isLive ? ' · current' : ''}`;
  };
  const row = (v: ItemCellVersionRow, i: number) => {
    const key = `${v.txHash}:${v.outputIndex}`;
    // the version's free part, the route's (lane exactness, part B5: it was capacity − occupied, here)
    const free = versionFree(v, `cell version ${key}`);
    // what changed in the cell, the row's detail (plain words, no event word)
    const change = versionChange(i === 0 || unrelated ? undefined : history.data[i - 1], v, {
      scaled: life,
    });
    return (
      <article
        key={key}
        tabIndex={0}
        onMouseEnter={() => setActive(key)}
        onMouseLeave={() => setActive(null)}
        onFocus={() => setActive(key)}
        onBlur={() => setActive(null)}
        // Polish lane M (4.10): its parts placed, so a phone row is the change and its date beside
        // what the cell holds, then what changed, then where it was spent (it stacked every part,
        // 225 px a row); from sm the three columns, the last as wide as "Consumed in transaction →",
        // which it wrapped onto two lines in 160 px on every row
        className={cn(
          'border-row-rule text-small grid min-w-0 grid-cols-[minmax(0,1fr)_auto] gap-x-3 gap-y-2 border-b py-3 sm:grid-cols-[var(--version-cols)]',
          active && active !== key && 'opacity-35'
        )}
        // the first column at the width of "date · #block" at its widest, so the pair stands on one
        // line (polish lane L's fix round, READ-L L8: at 130 px it broke on every row)
        style={
          {
            '--version-cols': `${WHEN_BLOCK_PX}px minmax(0,1fr) ${CONSUMED_PX}px`,
          } as CSSProperties
        }
      >
        <div className="col-start-1 row-start-1 min-w-0 sm:row-span-2">
          <AppLink look="key" href={`/cell/${v.txHash}-${v.outputIndex}`}>
            {unitNode(label(v))}
          </AppLink>
          {/* when: the date first, the block after it (polish lane L, 6.3: "Issued #6,140,203") */}
          <span className="mt-1 block">
            <WhenBlock timestamp={v.timestamp} block={v.blockNumber} />
          </span>
        </div>
        <div
          data-version-amounts=""
          className={cn(
            'text-text-bright col-start-2 row-start-1 min-w-0 text-right sm:col-start-3',
            commonCkb !== null && saysCkb(v) === commonCkb && 'quiet'
          )}
        >
          {/* a list of versions writes the summary form, exact in its title (R5; ruling 4;
              polish lane L, 6.1: it wrote "228.99997627 CKB" under the head's "228.99") */}
          <CkbAmount
            form="summary"
            shannons={BigInt(v.capacity)}
            signed={false}
            tone="plain"
            wrap
          />
          <div className="text-text-dim text-meta mt-1">
            <CkbAmount form="summary" shannons={free} signed={false} tone="plain" wrap /> free
          </div>
        </div>
        {(change.detail !== null || change.bytes || change.owner) && (
          <div
            data-version-change=""
            className="col-span-2 row-start-2 min-w-0 sm:col-span-1 sm:col-start-2 sm:row-span-2 sm:row-start-1"
          >
            {change.detail !== null && (
              // what changed in the cell, a quiet note as the "free" note beside it is
              <div
                data-version-detail=""
                className={cn(
                  'text-text-dim text-meta',
                  (change.bytes || change.owner) && 'mb-1.5'
                )}
              >
                {change.detail}
              </div>
            )}
            {/* the byte bar where a part of it changed, and on the first version (4.10: the same
                bar and legend on every row) */}
            {change.bytes &&
              (life ? (
                <div data-scaled style={{ width: scaled(v.capacity) }}>
                  <CellBar
                    subject={key}
                    capacity={v.capacity}
                    anatomy={{
                      lock: String(v.anatomy.lockBytes),
                      type: String(v.anatomy.typeBytes),
                      data: String(v.anatomy.dataBytes),
                    }}
                  />
                  <div className="text-text-dim text-meta mt-1.5 flex flex-wrap gap-x-4">
                    <span>capacity 8</span>
                    <span>lock {v.anatomy.lockBytes}</span>
                    <span>type {v.anatomy.typeBytes}</span>
                    <span>data {v.anatomy.dataBytes}</span>
                  </div>
                </div>
              ) : (
                <CellBar
                  subject={key}
                  anatomy={{
                    lock: String(v.anatomy.lockBytes),
                    type: String(v.anatomy.typeBytes),
                    data: String(v.anatomy.dataBytes),
                  }}
                />
              ))}
            {/* Lane P2's third round (item 2): the owner where it changes from the version before
                (the first version names it); a version under the same owner says nothing of it */}
            {change.owner && (
              <div className={cn('flex flex-wrap gap-x-3 gap-y-1', change.bytes && 'mt-2')}>
                {/* the label quiet, the address a link in its look at the row's 13 px (ink and
                    size roles: it was a 12 px link in the label's quiet ink) */}
                <span>
                  <span className="text-text-dim">{lockAddressLabel}</span>{' '}
                  <AppLink look="inline" href={`/address/${v.ownerAddress}`}>
                    <Hash hash={v.ownerAddress} kind="address" size="row" className="text-small" />
                  </AppLink>
                </span>
                {/* the owner's lock by the one decision (lane B4; lane p-assets: it wrote the
                    API's name, "Lock" where it had none, and the code hash): nothing for the
                    default lock */}
                {cellOwnerLockPart(v)}
              </div>
            )}
          </div>
        )}
        {v.consumedByTx && (
          <AppLink
            look="onward"
            // the spending transaction opened at this version's cell, so its fold never hides it
            href={transactionAtCellHref(v.consumedByTx, {
              txHash: v.txHash,
              index: v.outputIndex,
            })}
            className="text-small col-span-2 row-start-3 sm:col-span-1 sm:col-start-3 sm:row-start-2 sm:text-right"
          >
            Consumed in transaction
          </AppLink>
        )}
      </article>
    );
  };
  // Lane P2's third round (item 3): consecutive versions alike in everything a version is fold: the
  // run's first stands, and the current version, and those between them fold under the one fold
  // control, two or more of them; a version that changes anything starts a run of its own and is
  // never folded. Lane P2's fifth round (item 1): everything is the capacity, the lock (its script
  // and the address that spells it), the type script and the data (its hash, as the route sends
  // it): a .cell name's transfer, renewal or relink recreates its cell under the one shared lock at
  // the same capacity and byte counts, its owner in the data, and folded as "the same bytes".
  const alike = (a: ItemCellVersion, b: ItemCellVersion) =>
    a.capacity === b.capacity &&
    a.anatomy.lockBytes === b.anatomy.lockBytes &&
    a.anatomy.typeBytes === b.anatomy.typeBytes &&
    a.anatomy.dataBytes === b.anatomy.dataBytes &&
    a.ownerAddress === b.ownerAddress &&
    sameScript(a.lock, b.lock) &&
    sameScript(a.type, b.type) &&
    a.dataHash === b.dataHash;
  type Segment =
    | { kind: 'row'; v: ItemCellVersionRow; i: number }
    | { kind: 'fold'; id: string; hidden: { v: ItemCellVersionRow; i: number }[] };
  const segments: Segment[] = [];
  for (let i = 0; i < history.data.length; ) {
    let j = i;
    while (j + 1 < history.data.length && alike(history.data[j + 1], history.data[i])) j++;
    const keepLast = j > i && (history.data[j].isLive || j === history.data.length - 1);
    const hidden = history.data
      .slice(i + 1, keepLast ? j : j + 1)
      .map((v, k) => ({ v, i: i + 1 + k }));
    segments.push({ kind: 'row', v: history.data[i], i });
    if (hidden.length >= 2) segments.push({ kind: 'fold', id: `${foldId}-${i}`, hidden });
    else for (const h of hidden) segments.push({ kind: 'row', ...h });
    if (keepLast) segments.push({ kind: 'row', v: history.data[j], i: j });
    i = j + 1;
  }
  return (
    <DetailSection
      title={title ?? 'Cell versions'}
      args={title === undefined ? history.total.toLocaleString('en-US') : undefined}
      actions={
        actions ?? (
          <span className="text-text-dim text-meta">
            <Facts>
              Every canonical cell version
              <Separator /> oldest first
            </Facts>
          </span>
        )
      }
    >
      {intro}
      <div aria-label={`${subject} cell versions`} className="space-y-3">
        {segments.map((segment) =>
          segment.kind === 'row' ? (
            row(segment.v, segment.i)
          ) : (
            <VersionsFold
              key={segment.id}
              id={segment.id}
              hidden={segment.hidden}
              lockAddressLabel={lockAddressLabel}
              open={opened.has(segment.id)}
              onToggle={(open) =>
                setOpened((was) => {
                  const next = new Set(was);
                  if (open) next.add(segment.id);
                  else next.delete(segment.id);
                  return next;
                })
              }
            >
              {segment.hidden.map(({ v, i }) => row(v, i))}
            </VersionsFold>
          )
        )}
        {history.data.length === 0 && (
          <p className="text-text text-small">No canonical cell versions.</p>
        )}
      </div>
    </DetailSection>
  );
}

/**
 * Versions alike folded (lane P2's third round, item 3): one row saying how many and what they
 * share, "2 more versions alike: 500 CKB held, the same owner, type and data", and the one fold
 * control, "all 2 versions ↓" / "fewer ↑", which opens them in place, the button kept and its focus
 * with it. Its words say what was compared and no more (lane P2's fifth round, item 1): the
 * capacity, then the lock address by the rows' own word for it ("owner"; "lock" on a .cell name,
 * whose lock every name shares, its owner in the data), the type and the data.
 */
function VersionsFold({
  id,
  hidden,
  lockAddressLabel,
  open,
  onToggle,
  children,
}: {
  id: string;
  hidden: readonly { v: ItemCellVersion; i: number }[];
  lockAddressLabel: string;
  open: boolean;
  onToggle: (open: boolean) => void;
  children: ReactNode;
}) {
  const shared = hidden[0].v;
  return (
    <div data-versions-fold="" className="border-row-rule text-small min-w-0 border-b py-3">
      <p className="text-text max-w-measure">
        {unitText(formatCount(hidden.length, 'more version', 'more versions'))} alike:{' '}
        <CkbAmount form="summary" shannons={BigInt(shared.capacity)} signed={false} tone="plain" />{' '}
        held, the same {lockAddressLabel.toLowerCase()}, type and data
      </p>
      <div id={id} className="space-y-3">
        {open && children}
      </div>
      <FoldToggle
        open={open}
        count={hidden.length}
        singular="version"
        controls={id}
        onToggle={onToggle}
      />
    </div>
  );
}
