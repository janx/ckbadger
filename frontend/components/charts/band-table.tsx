'use client';

import { useElementWidth } from '@/hooks/useElementWidth';
import { unitText } from '@/components/ui/units';
import { CELL_GAP_PX } from '@/components/ui/list-table';
import { fontPx, textPx } from '@/lib/type-metrics';

export interface BandRow {
  name: string;
  value: string;
}

/** The table's two heads: what a column names, and what its figures are. */
const BAND_HEAD = 'band';
const shareHead = (date: string) => `share, ${date}`;

/** A text of the table at its step, the small one (13 px): 0.6 em a glyph. */
const cellPx = (text: string) => textPx(text.length, fontPx('small'));

/**
 * The width the table needs to lie across its row (lane T, the closing review's P2-2): a column
 * of the two heads, then a column per band, each as wide as the wider of its name and its figure,
 * every one on one line, with the 16 px gap of a list's columns between them. The across cells
 * reset the browser's 1 px of padding (`p-0`, the gap `pl-4`), so this is what is drawn (lane T's
 * fix round, READ-T T3: the ten pixels it did not count put the last figure on 1335).
 */
export function bandTableAcrossPx(rows: readonly BandRow[], date: string): number {
  if (!rows.length) throw new Error('band table: no band to lay out');
  const sum = rows.reduce(
    (px, row) => px + CELL_GAP_PX + Math.max(cellPx(row.name), cellPx(row.value)),
    Math.max(cellPx(BAND_HEAD), cellPx(shareHead(date)))
  );
  // to the hundredth, as a column's budget is: a sum of glyph advances is not exact in binary
  return Math.round(sum * 100) / 100;
}

/**
 * The day a band table reads its shares on: the chart's last point, which a band table cannot be
 * without (its rows are read from it). Its absence is an error naming the chart, never an empty
 * head (lane T's fix round, READ-T T7: the call wrote `?? ''`).
 */
export function bandTableDay(latest: { label: string } | null, chart: string): string {
  if (!latest) throw new Error(`${chart}: a band table with no last point to read its shares on`);
  return latest.label;
}

export type BandTableForm = 'across' | 'down';

/**
 * Its form, by the measured width alone (docs/RESPONSIVE_LAYOUT.md principle 4): across the row,
 * a band a column, where the row holds every column whole; down it, a band a row (the phone's
 * form, and the form before the box is measured), where it does not. A table of two short columns
 * kept down a desktop row stood 300 px wide in 1,232 (principle 6).
 */
export function bandTableForm(
  width: number | null,
  rows: readonly BandRow[],
  date: string
): BandTableForm {
  return width !== null && width >= bandTableAcrossPx(rows, date) ? 'across' : 'down';
}

/**
 * Every band a stack merges, at the last point, in a table under the chart (the chart-hero board,
 * rule 5): the band's name and its share on the day the chart ends. Across a desktop row the bands
 * are its columns, their names over their shares, right-aligned on the figures, the last on the
 * frame's edge; down a narrower one, as on a phone, a band a row.
 */
export function BandTable({
  label,
  rows,
  date,
}: {
  label: string;
  rows: readonly BandRow[];
  /** The day the shares are read on, the chart's last point. */
  date: string;
}) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  const form = bandTableForm(width, rows, date);
  return (
    <div ref={ref} data-band-form={form} className="mt-5 min-w-0">
      {form === 'across' ? (
        <table aria-label={label} className="text-small w-full">
          <thead>
            <tr className="text-text-dim">
              <th scope="col" className="whitespace-nowrap p-0 text-left font-normal">
                {BAND_HEAD}
              </th>
              {rows.map((row) => (
                <th
                  key={row.name}
                  scope="col"
                  className="text-text whitespace-nowrap p-0 pl-4 text-right font-normal"
                >
                  {unitText(row.name)}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row" className="text-text-dim whitespace-nowrap p-0 text-left font-normal">
                {shareHead(date)}
              </th>
              {rows.map((row) => (
                <td
                  key={row.name}
                  className="text-text-bright whitespace-nowrap p-0 pl-4 text-right tabular-nums"
                >
                  {row.value}
                </td>
              ))}
            </tr>
          </tbody>
        </table>
      ) : (
        <table aria-label={label} className="text-small">
          <thead>
            <tr className="text-text-dim">
              <th className="pr-8 text-left font-normal">{BAND_HEAD}</th>
              <th className="text-right font-normal">{unitText(shareHead(date))}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.name}>
                <td className="text-text pr-8">{unitText(row.name)}</td>
                <td className="text-text-bright text-right tabular-nums">{row.value}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
