'use client';
import { useState, type ReactNode } from 'react';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { exactUnsignedInteger } from '@/lib/exact-integer';
import { DATA_COLOR, CLASS_COLORS } from '@/lib/design-tokens';
import { partitionShares } from '@/lib/format-unit';

export interface CapacityPartitionProps {
  subject: string;
  /** All values are exact shannons supplied by the owning API calculation. */
  total: string;
  occupied: string;
  free: string;
  daoFree?: string;
  className?: string;
  showTotal?: boolean;
  /**
   * F2 blocks (BA-31): keep every non-zero part visible — each at least this many px, 2 px
   * apart, on a 10 px rounded bar; a zero part is left out of the bar (its figure stays).
   */
  minSegmentWidth?: number;
  /** F2 blocks (BA-37): what the DAO free part is, e.g. "free part of 5 deposits". */
  daoFreeNote?: ReactNode;
  /**
   * False where a figure above already states the amounts (an identity's "CKB held in its cell"
   * fact; polish lane H, 2.3): the partition is the split to scale alone — the bar, each part's
   * name and its share — and writes no amount and no total.
   */
  figures?: boolean;
}
export function CapacityPartition({
  subject,
  total,
  occupied,
  free,
  daoFree,
  className,
  showTotal = true,
  minSegmentWidth,
  daoFreeNote,
  figures = true,
}: CapacityPartitionProps) {
  const [active, setActive] = useState<string | null>(null);
  const sum = exactUnsignedInteger(total, `${subject}: total`);
  const parts = [
    {
      label: 'occupied',
      value: exactUnsignedInteger(occupied, `${subject}: occupied`),
      color: DATA_COLOR,
    },
    {
      label: 'free',
      value: exactUnsignedInteger(free, `${subject}: free`),
      color: CLASS_COLORS.ckb,
    },
    ...(daoFree === undefined
      ? []
      : [
          {
            label: 'DAO free',
            value: exactUnsignedInteger(daoFree, `${subject}: DAO free`),
            color: CLASS_COLORS.dao,
          },
        ]),
  ];
  if (parts.reduce((s, p) => s + p.value, BigInt(0)) !== sum)
    throw new Error(`${subject}: capacity partition does not equal total ${total}`);
  // a legend of figures, not a table column: the summary form, exact in its title (R5); occupied
  // and free are a pair and read as 100, occupied first; with DAO free, three parts, each the cut
  // (polish lane L, 6.1; `partitionShares`)
  const shares =
    sum > BigInt(0)
      ? partitionShares(
          parts.map((p) => p.value),
          sum,
          `${subject} capacity partition`
        )
      : [];
  return (
    <div className={className} aria-label={`${subject} capacity partition`}>
      {showTotal && figures && (
        <div className="text-small mb-3 flex flex-wrap justify-between gap-2">
          {/* a label: quiet (R3) */}
          <span className="text-text-dim">CKB held</span>
          <CkbAmount form="summary" shannons={sum} signed={false} tone="plain" />
        </div>
      )}
      {sum > BigInt(0) && minSegmentWidth !== undefined && (
        <div
          className="bg-base-surface flex h-2.5 w-full gap-0.5 overflow-hidden"
          aria-hidden="true"
        >
          {parts
            .filter((p) => p.value > BigInt(0))
            .map((p) => (
              <div
                key={p.label}
                data-part={p.label}
                className="scan-fill"
                style={{
                  flexGrow: Number(p.value) / Number(sum),
                  flexBasis: 0,
                  minWidth: `${minSegmentWidth}px`,
                  backgroundColor: p.color,
                  opacity: active && active !== p.label ? 0.25 : 1,
                }}
              />
            ))}
        </div>
      )}
      {sum > BigInt(0) && minSegmentWidth === undefined && (
        <div className="flex h-2 w-full" aria-hidden="true">
          {parts.map((p) => (
            <div
              key={p.label}
              data-part={p.label}
              className="scan-fill"
              style={{
                width: `${(Number(p.value) / Number(sum)) * 100}%`,
                backgroundColor: p.color,
                opacity: active && active !== p.label ? 0.25 : 1,
              }}
            />
          ))}
        </div>
      )}
      <dl className="text-small mt-3 flex flex-wrap gap-x-6 gap-y-3">
        {parts.map((p) => (
          <div
            key={p.label}
            tabIndex={0}
            onMouseEnter={() => setActive(p.label)}
            onMouseLeave={() => setActive(null)}
            onFocus={() => setActive(p.label)}
            onBlur={() => setActive(null)}
          >
            {/* R3: the part's name is a label and its note a note, quiet; its share a number */}
            <dt className="text-text-dim">{p.label}</dt>
            <dd>
              {figures && (
                <CkbAmount form="summary" shannons={p.value} signed={false} tone="plain" />
              )}
              {sum > BigInt(0) && (
                <span className={figures ? 'text-text ml-2' : 'text-text'}>
                  {shares[parts.indexOf(p)]}
                </span>
              )}
              {p.label === 'DAO free' && daoFreeNote && (
                <span className="text-text-dim"> · {daoFreeNote}</span>
              )}
            </dd>
          </div>
        ))}
      </dl>
    </div>
  );
}
