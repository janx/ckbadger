import type { ReactNode } from 'react';
import { cn } from '@/lib/utils';
import { MINUS } from '@/lib/chart-ticks';
import {
  ckbAmountTitle,
  ckbDigits,
  shownSign,
  tokenDigits,
  type AmountDigits,
  type AmountForm,
} from '@/lib/amount-form';
import { closable, closingMark } from '@/components/ui/units';

/**
 * The ink of an amount by its sign, the one table every amount renderer reads. The whole amount,
 * its integer and its decimals, is one ink (readability plan 2026-11-18, ruling R5): a number's
 * significant digits are never quieter than its integer. The ghost is for a column's padding
 * zeros only; the palette pins each ink at text grade on every ground in both themes.
 */
export const AMOUNT_INK = {
  positive: 'text-positive',
  negative: 'text-negative',
  neutral: 'text-text',
} as const;
export type AmountSign = keyof typeof AMOUNT_INK;

/** The sign of an amount (`+`, `−` or none) as an {@link AMOUNT_INK} key. */
export function amountSign(sign: string): AmountSign {
  if (sign === '+') return 'positive';
  if (sign === MINUS) return 'negative';
  if (sign === '') return 'neutral';
  throw new Error(`amount sign "${sign}" is not +, ${MINUS} or none`);
}

/**
 * How an amount is inked: `sign` by its sign (`AMOUNT_INK`), `plain` in the reading ink,
 * `inherit` in its parent's (a display figure in its class colour, a value in a brighter line).
 */
export type AmountTone = 'sign' | 'plain' | 'inherit';

function inkOf(tone: AmountTone, sign: string): string | undefined {
  if (tone === 'inherit') return undefined;
  return AMOUNT_INK[tone === 'sign' ? amountSign(sign) : 'neutral'];
}

/** A column's padding zeros, the one part of an amount in the ghost (R4, R5). */
function Padding({ d }: { d: AmountDigits }) {
  return d.padding ? (
    <span data-ghost className="text-text-ghost">
      {d.padding}
    </span>
  ) : null;
}

/**
 * A CKB amount in the form its context names (`lib/amount-form.ts`: exact, column, summary,
 * compact), in one ink. A shortened figure carries its exact value and unit in `title`, and is
 * never an operand. Zero is "0 CKB" in every form (consistency plan C4): nothing moved, so there
 * are no decimals to read, and that 0 is a datum in the dim ink (R4). Where no sign is written
 * (`signed={false}`) the amount is never negative: one that is fails, as a `TokenAmount` does,
 * rather than read as its absolute value; the rule is the amount module's (`ckbDigits`), which
 * the texts of an amount (`ckbAmountText`, `exactCkbText`, a title) hold to as this does.
 */
export function CkbAmount({
  shannons,
  form,
  signed = true,
  tone = 'sign',
  wrap = false,
  unit = true,
  close,
}: {
  shannons: bigint;
  /** The context's form, never a default: see the guidelines' "Amounts". */
  form: AmountForm;
  signed?: boolean;
  tone?: AmountTone;
  /**
   * Allow a line break before the decimal, preserving every digit. The unit stays with the last
   * digits: a number never parts from its unit (U-16).
   */
  wrap?: boolean;
  /**
   * F2 blocks: false when a column header already names the unit ("Reward, CKB", BA-46).
   * `display`: a display figure's unit, the body step in the dim ink (the colour guide's
   * "Amounts"), held with the decimals as every unit is, so a figure that breaks before its
   * decimals keeps its unit with them (lane Y, Y1: an address's exact balance).
   */
  unit?: boolean | 'display';
  /** A run's closing mark, inside the amount's last no-wrap part, after its unit. */
  close?: ReactNode;
}) {
  const closing = close === undefined ? null : closingMark(close);
  // The module's rule: where no sign is written the amount is never negative (`ckbDigits` fails).
  const d = ckbDigits(shannons, form, signed);
  const unitEl = unit && (
    <span
      className={cn(
        'text-text-dim whitespace-pre',
        unit === 'display' ? 'text-body font-normal' : 'text-meta'
      )}
    >
      {' '}
      CKB
    </span>
  );
  if (shannons === BigInt(0))
    return (
      <span data-ckb-amount data-form={form} className="whitespace-nowrap tabular-nums">
        <span data-zero className="text-text-dim">
          0
        </span>
        {unitEl}
        {closing}
      </span>
    );
  return (
    <span
      data-ckb-amount
      data-form={form}
      title={d.shortened ? ckbAmountTitle(shannons, signed) : undefined}
      className={cn(
        // where it may break: a cell's amount, set right, breaks to the right; a display figure
        // stands at its line's start, its decimals' line too (lane Y, Y1)
        wrap
          ? cn(
              'inline-flex max-w-full flex-wrap tabular-nums',
              unit === 'display' ? 'justify-start' : 'justify-end'
            )
          : 'whitespace-nowrap tabular-nums',
        inkOf(tone, d.sign)
      )}
    >
      {/* The sign and the whole part, then (where a line may break, with `wrap`) the decimals, a
          compact unit, a column's padding and the unit after them. */}
      <span className="whitespace-nowrap">
        {signed ? shownSign(d) : ''}
        {d.integer}
      </span>
      <span className="whitespace-nowrap">
        {d.fraction}
        {d.suffix}
        <Padding d={d} />
        {unitEl}
        {closing}
      </span>
    </span>
  );
}

/**
 * A token amount (base units, an integer; a change may be negative) in the form its context
 * names, with the token's own decimals: the same forms as CKB, a summary below 1 keeping four
 * significant digits. Unknown decimals (`null`) are written as the raw integer, whole and marked
 * "(raw)" in every form, never scaled by a guess. A long amount breaks only after a thousands
 * separator. A shortened figure carries its exact value in `title`.
 */
export function TokenAmount({
  amount,
  decimals,
  form,
  signed = false,
  tone = 'inherit',
  wrap = false,
  close,
}: {
  amount: string;
  decimals: number | null;
  form: AmountForm;
  signed?: boolean;
  tone?: AmountTone;
  /** Allow a line break after each thousands separator in every form (a head's figure). */
  wrap?: boolean;
  /** A run's closing mark, inside the amount, after its last characters. */
  close?: ReactNode;
}) {
  if (!/^-?\d+$/.test(amount)) throw new Error(`token amount "${amount}" is not an integer`);
  const value = BigInt(amount);
  if (!signed && value < BigInt(0))
    throw new Error(`token amount ${amount} is negative where a sign is not written`);
  const d = tokenDigits(value, decimals, form);
  // A digit run never breaks by itself. A long form (exact, column) may break after a thousands
  // separator and nowhere else, so a wrapped amount never strands a digit or splits its decimals;
  // a shortened one is short and stays whole, but where its caller lets it wrap (`wrap`: a head's
  // figure, whose column may be narrower than the number; polish lane H fix round, READ-F F5: a raw
  // supply's summary is the whole integer, 56 glyphs on mainnet, and was cut inside its groups).
  const groups = form === 'exact' || form === 'column' || wrap ? d.integer.split(',') : [d.integer];
  return (
    <span
      data-token-amount
      data-form={form}
      title={d.shortened ? `${signed ? d.sign : ''}${d.exact}` : undefined}
      className={cn('tabular-nums', inkOf(tone, d.sign))}
    >
      {signed ? shownSign(d) : ''}
      {groups.flatMap((group, i) =>
        i < groups.length - 1 ? [`${group},`, <wbr key={i} />] : [group]
      )}
      {d.fraction}
      {d.suffix}
      <Padding d={d} />
      {decimals === null && ' (raw)'}
      {close !== undefined && closingMark(close)}
    </span>
  );
}

// a closing mark after it goes inside its last box (`close`; lane C6's second fix round, T2)
closable(CkbAmount);
closable(TokenAmount);
