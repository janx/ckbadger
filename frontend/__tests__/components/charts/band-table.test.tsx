import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, within } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { stubChartWidth } from '../../utils/chart-width';
import {
  BandTable,
  bandTableAcrossPx,
  bandTableDay,
  bandTableForm,
} from '@/components/charts/band-table';

// Lane T (the closing review's P2-2, E6): the HODL wave's every-band table stood 300 px wide in a
// 1,232 px row. It lies across a row that holds a column per band, each as wide as the wider of
// its name and its share at the small step (0.6 em, 7.8 px a glyph), after the heads' column, 16 px
// apart; down it, as on a phone, where the row does not, and before the box is measured.

const ROWS = [
  { name: '3 years or more', value: '27.37%' },
  { name: '1 to 3 years', value: '24.25%' },
  { name: '6 to 12 months', value: '8.30%' },
  { name: '3 to 6 months', value: '4.11%' },
  { name: '1 to 3 months', value: '10.23%' },
  { name: '1 week to 1 month', value: '21.04%' },
  { name: '1 day to 1 week', value: '1.95%' },
  { name: 'under 1 day', value: '2.71%' },
];

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('the every-band table (lane T, closing P2-2)', () => {
  it('needs the heads’ column, a column per band at its wider text and the gaps: 1,118.6 px', () => {
    // "share, 2026-11-27" (17 glyphs) is the wider head; the names are wider than their shares
    const names = ROWS.reduce((n, row) => n + row.name.length, 0);
    expect(names).toBe(110);
    const need = (17 + names) * 7.8 + 8 * 16;
    expect(bandTableAcrossPx(ROWS, '2026-11-27')).toBeCloseTo(need, 9);
    expect(need).toBeCloseTo(1118.6, 9);
    // a share wider than its name sets its column
    expect(
      bandTableAcrossPx([{ name: 'x', value: '100.00%' }], '2026-11-27') - 17 * 7.8 - 16
    ).toBeCloseTo(7 * 7.8, 9);
    expect(() => bandTableAcrossPx([], '2026-11-27')).toThrow('band table: no band');
  });

  it('lies across from that width, down below it and before the box is measured', () => {
    expect(bandTableForm(1232, ROWS, '2026-11-27')).toBe('across');
    expect(bandTableForm(1118.6, ROWS, '2026-11-27')).toBe('across');
    expect(bandTableForm(1118.5, ROWS, '2026-11-27')).toBe('down');
    expect(bandTableForm(608, ROWS, '2026-11-27')).toBe('down');
    expect(bandTableForm(null, ROWS, '2026-11-27')).toBe('down');
  });

  it('draws the phone’s table down a narrow box, unchanged: a band a row, its share right', () => {
    stubChartWidth(358);
    render(<BandTable label="Bands" rows={ROWS} date="2026-11-27" />);
    const table = screen.getByRole('table', { name: 'Bands' });
    expect(table).toHaveClass('text-small');
    expect(table).not.toHaveClass('w-full');
    const rows = within(table).getAllByRole('row');
    expect(rows.map((row) => row.textContent)).toEqual([
      'bandshare, 2026-11-27',
      ...ROWS.map((row) => row.name + row.value),
    ]);
    expect(rows[1].lastElementChild).toHaveClass('text-right', 'tabular-nums', 'text-text-bright');
    expect(table.parentElement).toHaveClass('mt-5');
  });

  it('draws the bands as the columns of a full-width row across a wide box', () => {
    stubChartWidth(1232);
    render(<BandTable label="Bands" rows={ROWS} date="2026-11-27" />);
    const table = screen.getByRole('table', { name: 'Bands' });
    expect(table).toHaveClass('w-full');
    const [head, body] = within(table).getAllByRole('row');
    expect(
      within(head)
        .getAllByRole('columnheader')
        .map((th) => th.textContent)
    ).toEqual(['band', ...ROWS.map((row) => row.name)]);
    expect(within(body).getByRole('rowheader')).toHaveTextContent('share, 2026-11-27');
    expect(
      within(body)
        .getAllByRole('cell')
        .map((td) => td.textContent)
    ).toEqual(ROWS.map((row) => row.value));
    // names in the reading ink, shares the bright, the heads quiet, as down the row
    expect(within(head).getAllByRole('columnheader')[1]).toHaveClass('text-text');
    expect(within(body).getAllByRole('cell')[0]).toHaveClass('text-text-bright');
    expect(head).toHaveClass('text-text-dim');
  });
});

// Lane T's fix round (READ-T T3): a browser gives every table cell 1 px of padding on each side,
// and this build does not reset it; the across form's budget counts none of it, so the table
// needed 10.09 px more than the form was chosen at (1,128.69 for 1,118.6) and its last figure
// ended on 1335, not the frame's 1336. Every across cell writes `p-0`, a band column its 16 px
// gap as `pl-4` and nothing else, as ListTable's cells do, so the budget is what is drawn.
describe('the across form draws exactly its budget (lane T fix round, READ-T T3)', () => {
  it('resets every cell’s padding: p-0, a band’s gap pl-4 before it', () => {
    stubChartWidth(1232);
    render(<BandTable label="Bands" rows={ROWS} date="2026-11-27" />);
    const table = screen.getByRole('table', { name: 'Bands' });
    const cells = Array.from(table.querySelectorAll<HTMLElement>('th, td'));
    expect(cells).toHaveLength(2 * (ROWS.length + 1));
    for (const cell of cells) expect(cell).toHaveClass('p-0');
    const [head, body] = within(table).getAllByRole('row');
    for (const row of [head, body]) {
      const [first, ...bands] = Array.from(row.children) as HTMLElement[];
      expect(first.className).not.toMatch(/\bp[lrxy]?-[1-9]/);
      for (const band of bands) {
        expect(band).toHaveClass('pl-4');
        expect(band.className).not.toMatch(/\bp[rxy]-|\bp-[1-9]/);
      }
    }
  });
});

// Lane T's fix round (READ-T T7): the chart page handed the table `model.latest?.label ?? ''`, a
// silent default on a value a band table cannot be without (its table is built only from a last
// point). Its absence is an error that names the chart now, never a head reading "share, ".
describe('the day a band table reads its shares on (lane T fix round, READ-T T7)', () => {
  it('is the chart’s last point, and its absence is an error naming the chart', () => {
    expect(bandTableDay({ label: '2026-11-27' }, 'HODL wave')).toBe('2026-11-27');
    expect(() => bandTableDay(null, 'HODL wave')).toThrow(
      'HODL wave: a band table with no last point to read its shares on'
    );
  });
});
