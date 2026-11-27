import type { ReactNode } from 'react';
import { PhoneRow, type PhoneLine, type PhoneLineTone } from '@/components/ui/phone-row';
import { PHONE_SHARE_TRACK, ShareBar } from '@/components/ui/share-bar';
import { cn } from '@/lib/utils';

/** One line of a slot row's facts: a fact at its start and, held at its right edge, one at its end. */
export interface SlotLine {
  /** Names the line (`data-line`). */
  key: string;
  start: ReactNode;
  end?: ReactNode;
  /** Its voice; the first fact line is the body's, the rest quiet (PhoneRow's three voices). */
  tone?: Exclude<PhoneLineTone, 'head'>;
  /**
   * The fact that is its column's own value over the rows drawn (ListTable's `common`, the lists'
   * one rule of the quiet; polish 2.6): set back, every word in it the dim ink, as the table's cell.
   */
  back?: 'start' | 'end';
}

/** The list's one bar: its value on the list's scale, on the one track, its figure beside it. */
export interface SlotBar {
  value: number;
  scale: number;
  /** The list's class colour. */
  color: string;
  /**
   * The bar's own number ("8.12%"), in one 7 ch box so it starts at one x on every row; none
   * where the list prints its count as the key figure instead.
   */
  figure?: ReactNode;
  /** The bar's name, after its number's box ("occupied"), quiet: never a value without its name. */
  label?: string;
  /** A fact held at the bar line's right edge ("1 deposit", "848,273 live"). */
  end?: ReactNode;
  /** A line over the bar, the list's axis on its first row (the holders' "0 … 10%"). */
  axis?: ReactNode;
}

/**
 * Where the lines after the first start: after the lead of line 1, so every line keeps one left
 * edge — a rank's 22 px box (two digits at the key's 14 px and a 4 px gap), a class mark's 12 px and
 * its 6 px. Written out, so Tailwind sees each class.
 */
const INDENT = { rank: 'ml-[22px]', mark: 'ml-[18px]', none: '' } as const;

/** Whether a part is drawn: nothing, null and false are none. */
const drawn = (node: ReactNode) => node !== undefined && node !== null && node !== false;

/** The bar's number: one fixed box, 7 ch at 13 px, so it starts at one x on every row. */
const BAR_FIGURE = 'text-text text-small inline-block w-[7ch] text-right';

/**
 * A list's row on a phone, the lists' one (polish 2026-11-26, finding 7.1), taken from the DAO
 * depositors' row (board L5, `HolderPhoneRow`): the name and the key figure, the figure the list
 * sorts by; then lines of fixed facts, each a start and, held at the right edge, an end; then the
 * list's one bar on its one track. Every field has its line and its place on every row, so a
 * reader scans down a column of a phone list as down a table's: a row was a run of facts joined by
 * "·" that broke wherever its strings ran out (`USDC · sUDT · 833 holders / 19,010 transfers`).
 *
 * A fact keeps its own units (a `Labelled` figure is one, never broken inside; words break between
 * them, as in a table's cell) and never runs into its neighbour's place: the start wraps inside its
 * own part beside the end, which is held at the right edge; where the start's widest unit and the
 * end cannot share a line, the end goes under it at the right edge (PhoneRow's `hold`). A bar is always the list's one track,
 * `PHONE_SHARE_TRACK`, the same length on every row (the scripts' bars grew with what their line
 * left them). Built on PhoneRow, so a row is read as every phone row is (`data-line`,
 * `data-part`, the stated first line `head`).
 */
export function SlotRow({
  testId,
  head,
  lead,
  indent = 'none',
  name,
  figure,
  facts,
  bar,
  keys = { name: 'name', bar: 'bar' },
}: {
  testId?: string;
  /** What the name's line and the bar's are called (`data-line`): a holder's are its own. */
  keys?: { name: string; bar: string };
  /** Line 1's width as its list states it (PhoneRow's `head`). */
  head: number;
  /** Before the name on line 1: a rank, a class mark. */
  lead?: ReactNode;
  /** The lead's room, where every line after the first starts. */
  indent?: keyof typeof INDENT;
  name: ReactNode;
  /** The key figure, at line 1's right edge. */
  figure: ReactNode;
  /** One to three lines of facts. */
  facts: readonly SlotLine[];
  bar?: SlotBar;
}) {
  if (facts.length > 3) throw new Error('a slot row holds at most three lines of facts');
  const at = (node: ReactNode) => <span className={cn('inline-flex', INDENT[indent])}>{node}</span>;
  const slot = (node: ReactNode, back = false) => (
    <span data-slot="" className={back ? 'quiet' : undefined}>
      {node}
    </span>
  );
  const lines: PhoneLine[] = [
    {
      key: keys.name,
      tone: 'head',
      left: (
        <>
          {lead}
          {name}
        </>
      ),
      right: <span className="text-text-bright text-body">{figure}</span>,
    },
    ...facts.map(
      (line, i): PhoneLine => ({
        key: line.key,
        tone: line.tone ?? (i === 0 ? 'body' : 'quiet'),
        left: at(slot(line.start, line.back === 'start')),
        right: drawn(line.end) ? slot(line.end, line.back === 'end') : undefined,
        hold: true,
      })
    ),
  ];
  if (bar && drawn(bar.axis))
    lines.push({
      key: 'axis',
      tone: 'quiet',
      left: at(<span className="inline-flex">{bar.axis}</span>),
    });
  if (bar)
    lines.push({
      key: keys.bar,
      tone: 'quiet',
      left: at(
        <span className="inline-flex items-center gap-2.5">
          <ShareBar
            value={bar.value}
            scale={bar.scale}
            color={bar.color}
            track={PHONE_SHARE_TRACK}
          />
          {drawn(bar.figure) && <span className={BAR_FIGURE}>{bar.figure}</span>}
          {bar.label && (
            <>
              {/* a space for a reader; the line's gap draws it */}{' '}
              <span data-role="figure-label" className="text-text-dim text-small -ml-1">
                {bar.label}
              </span>
            </>
          )}
        </span>
      ),
      right: drawn(bar.end) ? slot(bar.end) : undefined,
      hold: true,
    });
  return <PhoneRow testId={testId} head={head} lines={lines} />;
}
