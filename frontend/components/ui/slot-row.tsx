import type { ReactNode } from 'react';
import { Labelled, PhoneRow, type PhoneLine, type PhoneLineTone } from '@/components/ui/phone-row';
import { PHONE_SHARE_TRACK, ShareBar } from '@/components/ui/share-bar';
import { cn } from '@/lib/utils';

/** One line of a slot row's facts: a fact at its start and, held at its right edge, one at its end. */
export interface SlotLine {
  /** Names the line (`data-line`). */
  key: string;
  start: ReactNode;
  end?: ReactNode;
  /**
   * The line's width at the widest values its list can show, where it holds an end (`slotLine`,
   * lib/type-metrics.ts; I2, READ-E E4): two parts that do not share a 360 px phone's line at their
   * widest are two lines on every row, so where the end lands never depends on a row's strings. A
   * line of one part held to one line states it too (the blocks' reward, polish lane H2).
   * Written on the line (`data-budget-px`), so a test reads what the row draws against it.
   */
  budget?: number;
  /** Its voice; the first fact line is the body's, the rest quiet (PhoneRow's three voices). */
  tone?: Exclude<PhoneLineTone, 'head'>;
  /** The start takes the room the end leaves it (a cell's anatomy bar beside its bytes). */
  grow?: boolean;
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
  /**
   * What the bar measures, after its number on every row ("61.00% occupied"): the owner's rule, a
   * bar says what it measures where it stands; an axis over the first row does not name the
   * twentieth (I2, READ-E E3).
   */
  name?: string;
  /** The bar's accessible name ("61.00% occupied"): the track is an image of its number. */
  label?: string;
  /**
   * A line over the bar, the list's axis on its first row (the holders' "0 … 10%", the scripts'
   * "0 … 100%"): the scale every row's bar is drawn on.
   */
  axis?: ReactNode;
}

/**
 * Where the lines after the first start: after the lead of line 1, so every line keeps one left
 * edge — a rank's 22 px box (two digits at the key's 14 px and a 4 px gap), a class mark's 12 px and
 * its 6 px. Written out, so Tailwind sees each class.
 */
const INDENT = { rank: 'ml-[22px]', mark: 'ml-[18px]', none: '' } as const;

/** The px of each indent, for a list's budgets (`INDENT`). */
export const SLOT_INDENT_PX = { rank: 22, mark: 18, none: 0 } as const;

/** Whether a part is drawn: nothing, null and false are none. */
const drawn = (node: ReactNode) => node !== undefined && node !== null && node !== false;

/** The bar's number: one fixed box, 7 ch at 13 px, so it starts at one x on every row. */
const BAR_FIGURE = 'text-text text-small inline-block w-[7ch] text-right';

/**
 * The most fact lines a row holds: the pool's what it does, received, fee, fee rate and cells, and
 * from 560 px its bytes and cycles, where no two of them share a 360 px phone's line at their widest.
 */
const MOST_FACT_LINES = 6;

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
 * own part beside the end, which is held at the right edge. A line that holds an end states its
 * width at its list's widest values (`budget`, I2: READ-E E4), within a 360 px phone's line, so
 * the end never drops under the start on some rows and not on others; a line with nothing to say
 * on a row (no lock to name) is not drawn. A bar is always the list's one track, `PHONE_SHARE_TRACK`,
 * the same length on every row, its number and its name after it. Built on PhoneRow, so a row is
 * read as every phone row is (`data-line`, `data-part`, the stated first line `head`).
 */
export function SlotRow({
  testId,
  head,
  mark,
  lead,
  indent = 'none',
  name,
  figure,
  figureVoice = 'key',
  facts,
  bar,
  keys = { name: 'name', bar: 'bar' },
}: {
  testId?: string;
  /**
   * The row's stone, a column of its own beside every line (PhoneRow's `mark`): every line keeps
   * one left edge after it, and a list's budgets count its footprint (ROW_SEAL).
   */
  mark?: ReactNode;
  /**
   * The key figure's voice: the key's step in the bright ink, or the line's own (a block and its
   * age, which a transaction's row writes where a list writes its sorted figure).
   */
  figureVoice?: 'key' | 'line';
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
  /** Up to six lines of facts. */
  facts: readonly SlotLine[];
  bar?: SlotBar;
}) {
  if (facts.length > MOST_FACT_LINES)
    throw new Error(`a slot row holds at most ${MOST_FACT_LINES} lines of facts`);
  for (const line of facts)
    if (drawn(line.end) && line.budget === undefined)
      throw new Error(
        `slot row line "${line.key}" holds two parts and states no budget (lib/type-metrics.ts slotLine)`
      );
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
      right:
        figureVoice === 'key' ? (
          <span className="text-text-bright text-body">{figure}</span>
        ) : (
          figure
        ),
    },
    ...facts
      .filter((line) => drawn(line.start) || drawn(line.end))
      .map(
        (line, i): PhoneLine => ({
          key: line.key,
          tone: line.tone ?? (i === 0 ? 'body' : 'quiet'),
          left: drawn(line.start) ? at(slot(line.start, line.back === 'start')) : null,
          right: drawn(line.end) ? slot(line.end, line.back === 'end') : undefined,
          hold: true,
          grow: line.grow,
          budget: line.budget,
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
            label={bar.label}
          />
          {drawn(bar.figure) &&
            (bar.name === undefined ? (
              <span className={BAR_FIGURE}>{bar.figure}</span>
            ) : (
              // the number and what it measures, one labelled figure (PA-09)
              <Labelled label={bar.name} after>
                <span className={BAR_FIGURE}>{bar.figure}</span>
              </Labelled>
            ))}
        </span>
      ),
    });
  return <PhoneRow testId={testId} head={head} mark={mark} lines={lines} />;
}
