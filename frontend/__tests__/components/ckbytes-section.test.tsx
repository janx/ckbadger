// Re-pinned on purpose (lists lane P3: the three DAO figures of the home page each say what they
// count): the allocation's DAO part is "DAO free", the DAO cells' free CKB, beside "in all DAO
// cells" (it was "Nervos DAO" and "locked"); the DAO block's figure is "in deposit cells".
// Re-pinned on purpose again (polish lane V, V2: the owner's ruling on board 8's ask 6): the part
// is "Free in the DAO" (beside "Free", "DAO free" read as "free of the DAO"; capitalised as its
// siblings "Knowledge" and "Free", lane V's fix round), its note "… in DAO cells, … of it
// withdrawing", so the deposit cells' figure below reads as the rest. The bar's accessible name
// and the allocation's error name the three parts by their labels.
// Re-pinned on purpose again (lane A6, A6-2: the owner's ruling on board 11's ask 2, as
// recommended): the note says the two kinds of DAO cell, "… in deposit cells, … in withdrawing
// cells" (the DAO cells' whole capacity cut like their free part on most days, the same figure
// twice in one line); the deposit cells' figure is the DAO block's below, cut.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { act, fireEvent, render, screen, waitFor, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { server } from '@/__tests__/msw/server';
import {
  ckbytesAllocation,
  daoStatistics,
  knowledgeSizeChart,
  totalDepositChart,
} from '@/__tests__/msw/fixtures/home';
import { CkbytesSection, changeView } from '@/components/home/ckbytes-section';
import { fontPx, textPx } from '@/lib/type-metrics';
import type { TypeStep } from '@/lib/type-scale';
import { containerContentPx } from '@/__tests__/utils/tailwind-box';
import { sectionsWithManyHints } from '@/__tests__/utils/hints';
import { MINUS } from '@/lib/chart-ticks';
import type { ChartResponse, CkbytesAllocation } from '@/lib/api';
import { PAGE_COLUMNS, PAGE_COLUMNS_XL, SMALL_MULTIPLES_CLASS } from '@/components/home/section';

const API = '/api/:network/v1';

/**
 * The "Free" legend item's accessible name, not its sibling "Free in the DAO" (re-pinned on purpose,
 * lane V's fix round: the DAO part's label begins with "Free" too, so /^Free/ matched both).
 */
const FREE_ITEM = /^Free(?! in the DAO)/;

function serveAllocation(allocation: CkbytesAllocation) {
  server.use(http.get(`${API}/statistics/ckbytes-allocation`, () => HttpResponse.json(allocation)));
}

describe('CkbytesSection', () => {
  beforeEach(() => {
    stubChartWidth(280);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  // C10: the two daily-change figures share the section's one "tap or hover", by the heading.
  it('says "tap or hover" once for the section, by the heading', async () => {
    const { container } = render(<CkbytesSection />);
    await waitFor(() =>
      expect(screen.getAllByRole('status', { name: /readout$/ }).length).toBeGreaterThanOrEqual(2)
    );
    expect(sectionsWithManyHints(container)).toEqual([]);
    const hint = container.querySelector('[data-hint="tap-or-hover"]')!;
    expect(hint.parentElement).toContainElement(screen.getByRole('heading', { level: 2 }));
  });

  it("prints the allocation's circulation exactly, decimals and unit dim, at its block", async () => {
    render(<CkbytesSection />);
    const total = await screen.findByTestId('ckbytes-circulating');
    expect(total).toHaveTextContent(/^49,868,783,034\.50933125 CKB/);
    expect(within(total).getByText('.50933125')).toHaveClass('text-text-dim');
    // what the figure is, quiet beside it, where "at #N" stood (the board's label)
    const label = within(total).getByTestId('ckbytes-label');
    expect(label).toHaveTextContent(/^in circulation$/);
    // at its own tracking (not the display figure's); re-pinned (A4 Chrome F1): no margin of its
    // own (the row's gap stands between the two), and no nowrap — as an item of a wrapping row it
    // moves under the figure whole
    expect(label).toHaveClass('text-text-dim', 'text-small', 'tracking-normal');
    expect(label.className).not.toMatch(/(^|\s)m[lx]?-/);
    expect(total.lastElementChild).toBe(label);
    expect(screen.getByTestId('ckbytes-block')).toHaveTextContent('at #20,820,045');
    // Lane L: the block the total is exact at is a link.
    const block = within(screen.getByTestId('ckbytes-block')).getByRole('link', {
      name: '#20,820,045',
    });
    expect(block).toHaveAttribute('href', '/mainnet/blocks/20820045');
    // BRIEF-roles-rest part A: the block is a value, a link in the reading ink inside the note's
    // quiet "at" (it took the right prompt's quiet ink)
    expect(block.parentElement).toHaveClass('text-text');
    // BRIEF-roles-rest part B: a link is never 12 px; it took the note's text-meta
    expect(block.parentElement).toHaveClass('text-small');
    expect(screen.getByRole('link', { name: 'supply' })).toHaveAttribute(
      'href',
      '/mainnet/charts/total-supply'
    );
  });

  // PA-19 (UI review 2026-11-14): at 390 the supply figure filled the line and its "CKB" went to
  // the caption's line, 3 px off its baseline; at 360 the figure itself, 23 characters at 26 px
  // (355.2 px with its −0.01 em tracking), could break inside (overflow-wrap: anywhere). The same
  // rule as the scripts pages: below 640 the decimals are 13 px, so the integer (214.76 px), the
  // decimals (67.86) and " CKB" at 13 px (30.16) take 312.78 px of the 328 at 360, and the figure
  // and its unit are one unbreakable unit; "in circulation" moves under it whole.
  // re-pinned on purpose (the lead's final round, item 5): at 320 the figure and its unit ran 14 px
  // past the window (main 9): a 320 px window's line is 288 px, the figure alone 282.62 (the
  // integer 214.76 and the decimals 67.86) and with " CKB" 312.78. The figure stays one unbreakable
  // run, exact to the shannon; its unit goes under it where they cannot share the line, as a chart
  // head's unit does on a phone, and beside it where they can (312.78 in a 360 px window's 328).
  it('keeps the supply figure whole and lets its unit go under it where the line cannot hold both (PA-19)', async () => {
    render(<CkbytesSection />);
    const total = await screen.findByTestId('ckbytes-circulating');
    expect(total).not.toHaveClass('[overflow-wrap:anywhere]');
    expect(total.children).toHaveLength(2);
    const pair = total.firstElementChild as HTMLElement;
    expect(pair).not.toHaveClass('whitespace-nowrap');
    expect(pair).toHaveTextContent(/^49,868,783,034\.50933125 CKB$/);
    const [figure, unit] = [...pair.children] as HTMLElement[];
    expect(figure).toHaveClass('whitespace-nowrap');
    expect(figure).toHaveTextContent(/^49,868,783,034\.50933125$/);
    // re-pinned on purpose (the third read's T NOTE-6): the decimals are small below 640, so the
    // figure alone holds a 320 px window's line (at body, 14 px, it was 288.02 px in 288)
    expect(within(figure).getByText('.50933125')).toHaveClass('text-text-dim', 'max-sm:text-small');
    // the one break of the pair is the space before its unit
    expect(unit.textContent).toBe(' CKB');
    expect(unit).toHaveClass('text-text-dim', 'text-[0.5em]');
    expect(unit).not.toHaveClass('whitespace-nowrap');
    expect(total.lastElementChild).toBe(within(total).getByTestId('ckbytes-label'));
    // the arithmetic below 640, read from the component's classes and the type scale (the third
    // read's T NOTE-6: it computed its own 26 px and 13 px, so it could not fail when the page
    // changed): the row's step below 640 and its tracking, an em of the row's size inherited as a
    // length by every glyph; the decimals' step below 640; the unit's em of the row's size
    const step = (classes: string, pattern: RegExp) => {
      const found = classes
        .split(/\s+/)
        .map((c) => pattern.exec(c)?.[1])
        .find(Boolean);
      if (!found) throw new Error(`no ${pattern} in "${classes}"`);
      return found;
    };
    const rowPx = fontPx(step(total.className, /^text-(\w+)$/) as TypeStep);
    const track = Number(step(total.className, /^tracking-\[(-?[\d.]+)em\]$/)) * rowPx;
    const decimals = within(figure).getByText('.50933125');
    const decimalsPx = fontPx(step(decimals.className, /^max-sm:text-(\w+)$/) as TypeStep);
    const unitPx = Number(step(unit.className, /^text-\[([\d.]+)em\]$/)) * rowPx;
    const run = (text: string, px: number) => textPx(text.length, px) + text.length * track;
    const alone = run('49,868,783,034', rowPx) + run('.50933125', decimalsPx);
    const withUnit = alone + run(' CKB', unitPx);
    expect(Math.round(alone * 100) / 100).toBe(282.62);
    expect(Math.round(withUnit * 100) / 100).toBe(312.78);
    expect(alone).toBeLessThanOrEqual(containerContentPx(320));
    expect(withUnit).toBeGreaterThan(containerContentPx(320));
    expect(withUnit).toBeLessThanOrEqual(containerContentPx(360));
  });

  // A4 Chrome F1: the figure (nowrap) and the label (nowrap) followed each other with no
  // whitespace between, so the line had no break between two unbreakable units and the label ran
  // off the page (+52 px at 390, +56 at 640). The two are items of a wrapping row: the label goes
  // to the next line when the figure's line cannot hold both, starting it with no indent; neither
  // sits in a nowrap parent that holds both.
  it('sets the figure and its label as two items of a wrapping row (A4 Chrome F1)', async () => {
    render(<CkbytesSection />);
    const total = await screen.findByTestId('ckbytes-circulating');
    expect(total).toHaveClass('flex', 'flex-wrap', 'gap-x-3');
    expect(total).not.toHaveClass('whitespace-nowrap');
    const [pair, label] = [...total.children] as HTMLElement[];
    // re-pinned on purpose (the lead's final round, item 5): the figure inside its pair is nowrap
    expect(pair.firstElementChild).toHaveClass('whitespace-nowrap');
    expect(label).toBe(within(total).getByTestId('ckbytes-label'));
    expect(pair).not.toContainElement(label);
    // nothing between the row and the page lays the two out on one unbreakable line
    for (let el: HTMLElement | null = total; el; el = el.parentElement)
      expect(el).not.toHaveClass('whitespace-nowrap');
  });

  // Rubbing × Song print, phase 5 (H3, the Main board): `■ supply`, the block the allocation was
  // read at as the heading row's note — moved up from the figure, so the block is said once.
  it('heads the section as supply, the block it is read at as the note, said once', async () => {
    const { container } = render(<CkbytesSection />);
    await screen.findByTestId('ckbytes-circulating');
    const heading = screen.getByRole('heading', { level: 2, name: 'supply' });
    expect(heading).toHaveAttribute('id', 'home-ckbytes-heading');
    expect(screen.getByRole('region', { name: 'supply' })).toBe(container.querySelector('section'));
    expect(within(heading).getByRole('link', { name: 'supply' })).toHaveAttribute(
      'href',
      '/mainnet/charts/total-supply'
    );
    // the note: at the heading row's right end, outside the heading's name
    const note = container.querySelector('[data-prompt-note]') as HTMLElement;
    expect(note).toHaveTextContent(/^at #20,820,045$/);
    expect(note).toHaveClass('ml-auto');
    expect(note).toContainElement(screen.getByTestId('ckbytes-block'));
    expect(heading).not.toContainElement(note);
    expect(note.parentElement).toBe(heading.parentElement);
    // the heading and its note grow to fill the row, so the note reaches its right end
    expect(heading.parentElement!.parentElement).toHaveClass('flex-1', 'min-w-0');
    // said once: one link to the block in the whole section, the figure no longer carries it
    const blockLinks = within(container).getAllByRole('link', { name: '#20,820,045' });
    expect(blockLinks).toHaveLength(1);
    expect(note).toContainElement(blockLinks[0]);
    expect(screen.getByTestId('ckbytes-circulating')).not.toHaveTextContent('#');
  });

  it('names no block while the allocation loads or fails: no note, never a placeholder', async () => {
    server.use(
      http.get(`${API}/statistics/ckbytes-allocation`, () => new Promise<Response>(() => {}))
    );
    const { container, unmount } = render(<CkbytesSection />);
    screen.getByRole('heading', { level: 2, name: 'supply' });
    expect(container.querySelector('[data-prompt-note]')).toBeNull();
    expect(screen.queryByTestId('ckbytes-block')).toBeNull();
    expect(screen.queryByRole('complementary', { name: 'Note' })).toBeNull();
    unmount();
    serveAllocation({ ...ckbytesAllocation, free: '4149940517307133424' });
    const failed = render(<CkbytesSection />);
    await screen.findByTestId('ckbytes-allocation-error');
    expect(failed.container.querySelector('[data-prompt-note]')).toBeNull();
    expect(screen.getByRole('heading', { level: 2, name: 'supply' })).toBeInTheDocument();
  });

  // The Main board's composition: the figure, the bar, the legend and the change figures at the
  // left, the note (the comment) at the right; below lg one column in the order it always had: the
  // note after the legend (re-pinned on purpose, lane V, V3: the formula is the allocation's last
  // line, under the legend; it was the note's, under the comment). Re-pinned on purpose twice (polish 2026-11-26, 3.6;
  // READ-N N4): from xl, where the page's container (1,232 px) holds four of the small multiples'
  // 220 px tracks, the body takes those tracks, the allocation across three and the note in the
  // fourth (its own 7 / 3 grid ended the bar at x 933 and began the note at 984, off the lines
  // 104 / 422 / 740 / 1058); from lg to xl (976 px: three tracks) the 7 / 3 split that stood,
  // the note beside the bar (in the tracks it fell under the bar, two thirds of its row empty).
  it('lays the body out on the page’s column lines from xl, the 7 / 3 split from lg, the note after the legend below', async () => {
    render(<CkbytesSection />);
    await screen.findByTestId('ckbytes-circulating');
    const body = screen.getByTestId('ckbytes-body');
    expect(body).toHaveClass(
      'grid',
      'grid-cols-1',
      'lg:grid-cols-[minmax(0,7fr)_minmax(0,3fr)]',
      'lg:gap-x-12',
      ...PAGE_COLUMNS_XL.split(' ')
    );
    // the page's columns are the small multiples' tracks: one definition
    expect(PAGE_COLUMNS_XL.split(' ').map((c) => c.replace(/^xl:/, ''))).toEqual(
      PAGE_COLUMNS.split(' ')
    );
    for (const c of PAGE_COLUMNS.split(' ')) expect(SMALL_MULTIPLES_CLASS.split(' ')).toContain(c);
    // re-pinned on purpose (lane V's fix round, READ-V V5): the formula is a child of the body,
    // after the note, so one column reads the comment before it; from lg it is placed under the
    // allocation (it was the allocation's last line, under the legend at every width)
    const [allocation, note, formula, changes] = Array.from(body.children) as HTMLElement[];
    expect(body.children).toHaveLength(4);
    expect(formula).toBe(screen.getByTestId('ckbytes-formula'));
    expect(allocation).toContainElement(screen.getByTestId('ckbytes-circulating'));
    expect(allocation).toContainElement(screen.getByRole('img', { name: /^Knowledge/ }));
    expect(allocation).toContainElement(screen.getByRole('button', { name: /^Free in the DAO/ }));
    expect(allocation).toHaveClass('lg:col-start-1', 'lg:row-start-1', 'xl:col-span-3');
    expect(note).toBe(screen.getByRole('complementary', { name: 'Note' }));
    expect(note.tagName).toBe('ASIDE');
    // re-pinned on purpose (lane V's fix round): beside the allocation and the formula under it,
    // two rows, so the first row is the allocation's height (it spanned one row, the change row
    // beneath it; READ-N N4's concern, the note falling under the bar, is not this)
    expect(note).toHaveClass('lg:col-start-2', 'lg:row-start-1', 'lg:row-span-2', 'xl:col-start-4');
    expect(changes).toContainElement(screen.getByTestId('home-knowledge-change'));
    expect(changes).toContainElement(screen.getByTestId('home-dao-change'));
    expect(changes).toContainElement(screen.getByTestId('home-dao'));
    // the change row keeps the full width under the allocation, its formula and its note
    // (re-pinned on purpose, lane V's fix round: the third row, the formula's the second)
    expect(changes).toHaveClass(
      'lg:col-span-2',
      'lg:col-start-1',
      'lg:row-start-3',
      'xl:col-span-full'
    );
  });

  // Re-pinned on purpose and renamed (polish lane V, V3: the owner's ruling on board 8's ask 7,
  // proposal (a); it was "writes the formula under the comment: …", the note's second line, set in
  // 18 px under the comment's words). The note column, the comment and the formula, stood taller
  // than the allocation, so an empty band lay under the legend and the knowledge / DAO row stood
  // about 80 px under it, read as a section of its own. The formula is the allocation's last line,
  // under the legend, flush with it; the note is the comment alone.
  // Re-pinned on purpose and renamed again (lane V's fix round, READ-V V5: in one column it put the
  // developer's formula above the plain words that say what the parts are, against the owner's
  // all-readers-first order; it was "writes the formula under the legend: …"): from lg the formula
  // stands under the legend as built; in one column (768, 390, 360) main's order, the legend, the
  // comment, the formula set in under the comment's words 12 px below it, then the row.
  it('writes the formula under the legend from lg, after the comment in one column: C − burnt − S from the DAO header of the block', async () => {
    render(<CkbytesSection />);
    await screen.findByTestId('ckbytes-circulating');
    const note = screen.getByRole('complementary', { name: 'Note' });
    const comment = note.querySelector('.comment') as HTMLElement;
    const formula = screen.getByTestId('ckbytes-formula');
    expect(Array.from(note.children)).toEqual([comment]);
    expect(note).not.toContainElement(formula);
    // one column reads the children in their order: the allocation (its legend last), the
    // comment's note, then the formula
    const allocation = screen.getByTestId('ckbytes-body').firstElementChild as HTMLElement;
    const legend = document.querySelector('[data-legend="Free in the DAO"]')!.parentElement!;
    expect(legend.nextElementSibling).toBeNull();
    expect(allocation.nextElementSibling).toBe(note);
    expect(note.nextElementSibling).toBe(formula);
    // in one column set in under the comment's words, 12 px under it (the column's gap is 14):
    // main's look; from lg flush with the legend in the allocation's tracks, 4 px under it beyond
    // the gap, as the proposal drew it
    expect(formula).toHaveClass('max-lg:pl-[18px]', 'max-lg:-mt-0.5');
    expect(formula).toHaveClass('lg:col-start-1', 'lg:row-start-2', 'lg:mt-1', 'xl:col-span-3');
    expect(formula.className).not.toMatch(/(^|\s)(p[lx]?|mt)-/);
    // re-pinned with readability R4 (lane B7): the comment's paragraph stands on the measure, which
    // the Comment sets itself (the note gave it max-w-[60ch])
    expect(comment.className).not.toMatch(/max-w-/);
    expect(comment.querySelector('p')).toHaveClass('max-w-measure');
    // the real minus sign, as the board writes it; the block as text, its link is the note's
    expect(formula.textContent).toBe(
      `C ${MINUS} burnt ${MINUS} S · from the DAO header of #20,820,045`
    );
    // R4 (re-pinned on purpose): the formula is information, in the dim ink. Re-pinned on purpose
    // (BRIEF-ink-size-roles item 3): it is the figure's caption, where the figure comes from with the block it is read at,
    // the reading ink at 13 px
    expect(formula).toHaveClass('text-small', 'font-mono');
    expect(formula.className).not.toMatch(/text-text-dim|text-meta/);
    expect(within(formula).queryByRole('link')).toBeNull();
  });

  it('draws the three served parts, which partition circulation exactly', async () => {
    render(<CkbytesSection />);
    const bar = await screen.findByRole('img', {
      // lane exactness, part B2: of 49,868,783,034.50933125 CKB circulating, free 41,499,405,173.07133425 is
      // 83.2172…%, 83.21% (half up 83.22%), Free in the DAO 8,218,243,616.437997 16.4797…%, 16.47%
      // (half up 16.48%); knowledge 151,134,245 is 0.3030…%, 0.30% either way (re-pinned on purpose,
      // lane V, V2: the DAO part's name, it was "DAO free"; and its fix round: each part by its
      // label, it read "free 83.21 percent, free in the DAO …")
      name: 'Knowledge 0.30 percent, Free 83.21 percent, Free in the DAO 16.47 percent',
    });
    expect(bar.querySelector('[data-segment="knowledge"]')).toHaveClass('bg-jade');
    expect(bar.querySelector('[data-segment="knowledge"]')).not.toHaveClass('min-w-[3px]');
    expect(bar.querySelector('[data-segment="dao"]')).toHaveClass('bg-gold');
    // Visual finish V11: free CKB is plain CKB held, the CKB mark's slate (CLASS_COLORS.ckb) as a
    // style on the segment and its legend swatch; no bracket hex
    expect(bar.querySelector('[data-segment="free"]')).toHaveStyle({
      backgroundColor: 'var(--c-slate-ckb)',
    });
    expect(document.querySelector('[data-legend="Free"] > span[aria-hidden="true"]')).toHaveStyle({
      backgroundColor: 'var(--c-slate-ckb)',
    });
    expect(
      document.querySelector('[data-legend="Knowledge"] > span[aria-hidden="true"]')
    ).toHaveClass('bg-jade');
    expect(bar.parentElement!.innerHTML).not.toMatch(/bg-\[#/);
    for (const [part, amount] of [
      ['knowledge', ckbytesAllocation.knowledge],
      ['free', ckbytesAllocation.free],
      ['dao', ckbytesAllocation.daoFree],
    ]) {
      const segment = bar.querySelector(`[data-segment="${part}"]`) as HTMLElement;
      expect(Number.parseFloat(segment.style.width)).toBeCloseTo(
        (Number(amount) / Number(ckbytesAllocation.circulating)) * 100,
        10
      );
    }
    expect(document.querySelector('[data-legend="Knowledge"]')).toHaveTextContent(
      'Knowledge151.13M CKB151.1 MB · 0.30%'
    );
    expect(document.querySelector('[data-legend="Free"]')).toHaveTextContent(
      // compact, cut (readability R5, re-pinned on purpose: 41,499,405,173 CKB was 41.50B, rounded)
      'Free41.49B CKB83.21%'
    );
    // The DAO part is the DAO cells' free capacity; their whole capacity is context only.
    expect(document.querySelector('[data-legend="Free in the DAO"]')).toHaveTextContent(
      // compact, cut (R5, re-pinned on purpose: the DAO's free part was 8.22B, rounded up); re-pinned
      // on purpose (lane V, V2): the name and the note's words (it was "DAO free8.21B CKB16.47% ·
      // 8.22B in all DAO cells"); re-pinned on purpose (lane A6, A6-2): the note's two kinds of
      // cell (it was "· 8.22B in DAO cells, 91.63M of it withdrawing")
      'Free in the DAO8.21B CKB16.47% · 8.12B in deposit cells, 91.63M in withdrawing cells'
    );
  });

  // Lane R (closing A2): on a phone the DAO item broke inside each of its parts, `DAO / free`,
  // `9.11B / CKB`, `18.20% · 9.12B in all DAO / cells`, three columns of two lines beside its
  // swatch. Each part is one unit, the item wraps between its parts, and its swatch stands on its
  // first line.
  it('keeps each part of a legend item whole: the item wraps between its parts', async () => {
    render(<CkbytesSection />);
    await screen.findByRole('img', { name: /^Knowledge/ });
    for (const name of ['Knowledge', 'Free', 'Free in the DAO']) {
      const item = document.querySelector(`[data-legend="${name}"]`) as HTMLElement;
      const [swatch, parts] = Array.from(item.children) as HTMLElement[];
      expect(swatch).toHaveAttribute('aria-hidden', 'true');
      // on the first line's baseline, not centred on the item's lines
      expect(swatch).not.toHaveClass('self-center');
      expect(swatch).toHaveClass('shrink-0');
      expect(parts).toHaveClass('flex', 'flex-wrap', 'min-w-0');
      const [label, amount, note] = Array.from(parts.children) as HTMLElement[];
      expect(label).toHaveTextContent(new RegExp(`^${name}$`));
      expect(label).toHaveClass('whitespace-nowrap');
      // the amount with its unit
      expect(amount).toHaveTextContent(/^[\d.,]+[kMBT]? CKB$/);
      expect(amount).toHaveClass('whitespace-nowrap');
      // the note one unit where its line holds it, wrapping between its words only where wider
      expect(note).toHaveClass('max-w-full');
    }
  });

  it('uses raw allocation amounts for widths, including zero and a share below label precision', async () => {
    serveAllocation({
      ...ckbytesAllocation,
      circulating: '1000000000000000000',
      knowledge: '1',
      free: '999999999999999999',
      daoFree: '0',
    });
    render(<CkbytesSection />);
    // the review's item I (re-pinned): a share above nothing reads <0.01, never a false 0.00
    const bar = await screen.findByRole('img', { name: /Knowledge <0\.01 percent/ });
    const knowledge = bar.querySelector('[data-segment="knowledge"]') as HTMLElement;
    const free = bar.querySelector('[data-segment="free"]') as HTMLElement;
    expect(Number.parseFloat(knowledge.style.width)).toBeGreaterThan(0);
    expect(Number.parseFloat(knowledge.style.width)).toBeLessThan(0.01);
    expect(Number.parseFloat(free.style.width)).toBeGreaterThan(99.99);
    expect(bar.querySelector('[data-segment="dao"]')).toBeNull();
    expect(bar).toHaveAccessibleName(/Free in the DAO 0\.00 percent/);
  });

  // Polish lane V (V2, the owner's ruling on board 8's ask 6): the page gave three DAO totals with
  // no word on why they differ, and "DAO free" beside "Free" read as "free of the DAO": the part is
  // "Free in the DAO". Lane A6 (A6-2, the owner's ruling on board 11's ask 2, as recommended): its
  // note said the DAO cells' whole capacity, which differs from their free part by the cells'
  // occupied capacity only (2.28M CKB on mainnet) and so read as the same figure on most days; the
  // note now says the two kinds of DAO cell, each by its capacity at the allocation's one block:
  // the deposit cells (the DAO cells less the withdrawing ones, from the one row) and the
  // withdrawing cells. Re-pinned on purpose and renamed (it was "… and says how much of the DAO
  // cells is withdrawing", its note "16.47% · 8.22B in DAO cells, 91.63M of it withdrawing").
  it('names the DAO part Free in the DAO, and says what its deposit cells and its withdrawing cells hold', async () => {
    render(<CkbytesSection />);
    await screen.findByRole('img', {
      name: 'Knowledge 0.30 percent, Free 83.21 percent, Free in the DAO 16.47 percent',
    });
    const dao = document.querySelector('[data-legend="Free in the DAO"]') as HTMLElement;
    const [label, amount, note] = Array.from(dao.children[1].children) as HTMLElement[];
    expect(label).toHaveTextContent(/^Free in the DAO$/);
    expect(amount).toHaveTextContent(/^8\.21B CKB$/);
    expect(note).toHaveTextContent(
      /^16\.47% · 8\.12B in deposit cells, 91\.63M in withdrawing cells$/
    );
    // its two clauses are units of its line: on a phone the note breaks after the comma (lane V)
    const clauses = Array.from(note.children) as HTMLElement[];
    expect(clauses.map((c) => c.textContent)).toEqual([
      '16.47% · 8.12B in deposit cells,',
      '91.63M in withdrawing cells',
    ]);
    for (const clause of clauses) expect(clause).toHaveClass('inline-block', 'max-w-full');
    // the two compact figures, cut (R5), each exact in its title: the deposit cells are the DAO
    // cells less the withdrawing ones, to the shannon (822,052,561,643,799,700 − 9,163,000,000,000,000)
    const [deposits, withdrawing] = Array.from(note.querySelectorAll('[data-ckb-amount]'));
    expect(deposits).toHaveAttribute('title', '8,128,895,616.437997 CKB');
    expect(withdrawing).toHaveAttribute('title', '91,630,000 CKB');
    // one word for one thing: the page no longer says "DAO free", "all DAO cells", "in DAO cells"
    // or "of it withdrawing"
    expect(document.body).not.toHaveTextContent(
      /DAO free|all DAO cells|in DAO cells|of it withdrawing/
    );
    // its accessible name begins with its label, a word apart from the figures
    expect(
      screen.getByRole('button', {
        name: /^Free in the DAO .+ in deposit cells, .+ in withdrawing cells$/,
      })
    ).toBe(dao);
  });

  // The deposit cells' figure is the DAO block's "in deposit cells" below it, cut the same way: the
  // block prints the deposit cells exact from /dao/statistics, the note cuts the same amount from
  // the allocation's row (the same DAO aggregate row in the store; at one block, one amount).
  it('writes the deposit cells’ figure as the DAO block below writes it, cut', async () => {
    render(<CkbytesSection />);
    const block = await within(screen.getByTestId('home-dao')).findByTestId('home-dao-deposited');
    expect(block).toHaveTextContent('8,128,895,616.43799700 CKB');
    const note = document.querySelector('[data-legend="Free in the DAO"]')!.children[1]
      .children[2] as HTMLElement;
    const deposits = note.querySelector('[data-ckb-amount]')!;
    expect(deposits).toHaveTextContent(/^8\.12B$/);
    // the same amount: the block's exact figure is the title's, written to its eight decimals
    expect(deposits.getAttribute('title')).toBe('8,128,895,616.437997 CKB');
    expect(block.textContent!.replace(/0+ CKB$/, ' CKB')).toBe(deposits.getAttribute('title'));
  });

  // Lane A6 (A6-2): what the page prints now, on the live allocation of #21,135,641 (2026-11-29),
  // where lane V's note read "18.20% · 9.11B in DAO cells, 860.33M of it withdrawing" beside "Free
  // in the DAO 9.11B CKB" (the DAO cells and their free part cut alike, as on about three days in
  // four). No figure stands twice in the line; each is exact in its title. Replaces lane V's
  // live-case test ("… the DAO cells and their free part cut alike, each exact in its title").
  it('prints the live picture: no figure twice in the DAO line, each exact in its title', async () => {
    serveAllocation({
      blockNumber: 21_135_641,
      circulating: '5009036118278243319',
      knowledge: '15074649600000000',
      daoFree: '911719241480750160',
      free: '4082242227197493159',
      daoCapacity: '911947142280750160',
      daoWithdrawing: '86033163220356106',
    });
    render(<CkbytesSection />);
    await screen.findByRole('img', {
      name: 'Knowledge 0.30 percent, Free 81.49 percent, Free in the DAO 18.20 percent',
    });
    const dao = document.querySelector('[data-legend="Free in the DAO"]') as HTMLElement;
    expect(dao).toHaveTextContent(
      /^Free in the DAO9\.11B CKB18\.20% · 8\.25B in deposit cells, 860\.33M in withdrawing cells$/
    );
    const figures = Array.from(dao.querySelectorAll('[data-ckb-amount]'));
    expect(figures.map((f) => f.textContent)).toEqual(['9.11B', '8.25B', '860.33M']);
    expect(dao.textContent!.match(/18\.20%/g)).toHaveLength(1);
    expect(figures.map((f) => f.getAttribute('title'))).toEqual([
      '9,117,192,414.8075016 CKB',
      // 9,119,471,422.8075016 in DAO cells less 860,331,632.20356106 withdrawing
      '8,259,139,790.60394054 CKB',
      '860,331,632.20356106 CKB',
    ]);
  });

  it('fails fast when the withdrawing part is more than the DAO cells hold', async () => {
    serveAllocation({
      ...ckbytesAllocation,
      daoWithdrawing: String(BigInt(ckbytesAllocation.daoCapacity) + BigInt(1)),
    });
    render(<CkbytesSection />);
    expect(await screen.findByTestId('ckbytes-allocation-error')).toHaveTextContent(
      'The allocation at #20,820,045 has more withdrawing than its DAO cells hold: 822,052,561,643,799,701 > 822,052,561,643,799,700 shannons.'
    );
  });

  it('uses the served free part, never a remainder of its own', async () => {
    // free is served; a frontend remainder would read circulating − knowledge − DAO deposit.
    render(<CkbytesSection />);
    const free = await screen.findByRole('button', { name: FREE_ITEM });
    act(() => free.focus());
    expect(free).toHaveTextContent('41,499,405,173.07133425 CKB');
  });

  // Rubbing × Song print, phase 4: the Main board's supply note, in the voice, under the legend.
  it('comments on the allocation in the voice: the three parts, then the whole they make', async () => {
    render(<CkbytesSection />);
    await screen.findByTestId('ckbytes-circulating');
    const comment = document.querySelector('.comment') as HTMLElement;
    expect(comment).not.toBeNull();
    expect(
      Array.from(comment.querySelectorAll('[data-comment-line]'), (l) => l.textContent)
    ).toEqual([
      'common knowledge is what live cells occupy.',
      'the rest is free, or in the dao.',
      // the block is the heading note's to say (phase 5), once; the comment does not repeat it
      'together they are every ckbyte in circulation.',
    ]);
    expect(comment).not.toHaveTextContent('#20,820,045');
    // it sits with the allocation it describes, after the legend: the first thing of the note
    // that follows the allocation (phase 5, H3: the note is the board's aside; lane V's fix round
    // put the formula back after the comment in the reading order)
    const legend = document.querySelector('[data-legend="Free in the DAO"]')!.parentElement!;
    expect(legend.nextElementSibling).toBeNull();
    const note = legend.parentElement!.nextElementSibling as HTMLElement;
    expect(note).toHaveAttribute('aria-label', 'Note');
    expect(note.firstElementChild).toBe(comment);
  });

  it('says nothing when the allocation fails: no comment on a figure that is not there', async () => {
    serveAllocation({ ...ckbytesAllocation, free: '4149940517307133424' });
    render(<CkbytesSection />);
    await screen.findByTestId('ckbytes-allocation-error');
    expect(document.querySelector('.comment')).toBeNull();
    expect(screen.queryByTestId('ckbytes-formula')).toBeNull();
    expect(screen.queryByRole('complementary', { name: 'Note' })).toBeNull();
  });

  it('fails fast when the served parts do not add up to the circulation', async () => {
    serveAllocation({ ...ckbytesAllocation, free: '4149940517307133424' });
    render(<CkbytesSection />);
    const error = await screen.findByTestId('ckbytes-allocation-error');
    expect(error).toHaveAttribute('role', 'alert');
    expect(error).toHaveTextContent(
      'The allocation at #20,820,045 does not partition circulation: 4,986,878,303,450,933,125 ≠ Knowledge 15,113,424,500,000,000 + Free in the DAO 821,824,361,643,799,700 + Free 4,149,940,517,307,133,424 shannons.'
    );
    expect(screen.queryByTestId('ckbytes-circulating')).not.toBeInTheDocument();
  });

  it('fails fast on a negative part', async () => {
    serveAllocation({
      ...ckbytesAllocation,
      free: '-1',
      knowledge: String(
        BigInt(ckbytesAllocation.knowledge) + BigInt(ckbytesAllocation.free) + BigInt(1)
      ),
    });
    render(<CkbytesSection />);
    expect(await screen.findByTestId('ckbytes-allocation-error')).toHaveTextContent(/free -1/);
  });

  it('shows the failed endpoint as an error, not a stale or invented bar', async () => {
    server.use(
      http.get(`${API}/statistics/ckbytes-allocation`, () =>
        HttpResponse.json({ error: 'DAO aggregate row has the old format' }, { status: 500 })
      )
    );
    render(<CkbytesSection />);
    expect(await screen.findByTestId('ckbytes-allocation-error')).toHaveTextContent(
      /Failed to load/
    );
    expect(screen.queryByRole('img', { name: /^Knowledge/ })).not.toBeInTheDocument();
  });

  it('charts the last 30 days of knowledge-size change, clipping the outlier', async () => {
    render(<CkbytesSection />);
    const fig = screen.getByTestId('home-knowledge-change');
    await waitFor(() =>
      expect(screen.getByTestId('home-knowledge-change-headline')).toHaveTextContent('+82,991')
    );
    expect(fig).toHaveTextContent('daily change, CKB');
    const svg = within(fig).getByRole('img');
    expect(svg.querySelectorAll('[data-bar]')).toHaveLength(30);
    expect([...svg.querySelectorAll('[data-axis="y"] text')].map((t) => t.textContent)).toEqual([
      '2M',
      '0',
      `${MINUS}2M`,
    ]);
    const clipped = svg.querySelectorAll('[data-clipped="true"]');
    expect(clipped).toHaveLength(1);
    expect(clipped[0]).toHaveTextContent(`${MINUS}8.94M`);
    expect(svg).toHaveAccessibleName(/drawn clipped: −8\.94M on 09-27/);
  });

  it('charts DAO deposit changes exactly: the headline is the last day, truncated to whole CKB', async () => {
    render(<CkbytesSection />);
    const fig = screen.getByTestId('home-dao-change');
    await waitFor(() =>
      expect(screen.getByTestId('home-dao-change-headline')).toHaveTextContent('+168,366')
    );
    const svg = within(fig).getByRole('img');
    // Hovering the last bar (centre at x ≈ 268) reads its day. Re-pinned on purpose (R5,
    // lib/amount-form.ts: a chart's head figure is a summary, its readout exact): the head figure
    // keeps the resting headline's form, whole CKB, whichever day it reads, and the day's exact
    // change is on the readout line under the chart. It wrote "+168,366.47983386" at the hero step,
    // where a nine-digit day's exact change was as wide as the tile.
    fireEvent.pointerMove(svg, { clientX: 268 });
    const headline = screen.getByTestId('home-dao-change-headline');
    expect(headline).toHaveTextContent(/^\+168,366$/);
    expect(headline.innerHTML).not.toMatch(/text-meta|text-text-dim/);
    const readout = screen.getByRole('status', { name: 'DAO deposits readout' });
    expect(readout).toHaveTextContent('10-23 · +168,366.47983386 CKB');
    // another day, whose whole CKB is not the resting one's: the head figure follows the pointer
    fireEvent.pointerMove(svg, { clientX: 0 }); // the first bar, 09-24
    expect(headline).toHaveTextContent(new RegExp(`^${MINUS}1,000,000$`));
    expect(readout).toHaveTextContent(`09-24 · ${MINUS}1,000,000.00000000 CKB`);
    fireEvent.pointerMove(svg, { clientX: 268 });
    // re-pinned (polish 2026-11-26, 2.1): the hovered day names its window under the headline,
    // where the headline's own day stands at rest; the sub-label says what the figure counts
    const windowNote = fig.querySelector('[data-window]') as HTMLElement;
    expect(windowNote).toHaveTextContent(/^10-23$/);
    expect(screen.getByTestId('home-dao-change-subtitle')).toHaveTextContent(/^daily change, CKB$/);
    fireEvent.pointerLeave(svg);
    expect(headline).toHaveTextContent(/^\+168,366$/);
    expect(windowNote).toHaveTextContent(/^10-23$/);
    expect(windowNote).toHaveAttribute('data-window', 'day');
    expect(svg.querySelector('[data-clipped="true"]')).toHaveTextContent('+28.12M');
  });

  // Re-pinned (polish 2026-11-26, 2.1): the block's "Change in 24 h" (the last 24 h, rolling at the
  // tip) stood beside the deposits' daily-change tile (the last full day), the two with opposite
  // signs (`+9,849,621` beside a red `−4,732,385`). The full day stays, as its chart draws days.
  it('shows the DAO block: exact deposit, APC, depositors and active deposits, no second change', async () => {
    render(<CkbytesSection />);
    const dao = screen.getByTestId('home-dao');
    const deposited = await within(dao).findByTestId('home-dao-deposited');
    expect(deposited).toHaveTextContent('8,128,895,616.43799700 CKB');
    const terms = [...dao.querySelectorAll('dt')].map((t) => t.textContent);
    expect(terms).toEqual(['Estimated APC', 'Depositors', 'Active deposits']);
    expect(dao).toHaveTextContent('1.99%');
    expect(dao).toHaveTextContent(`16,673 ${MINUS}3 in 24 h`);
    // re-pinned on purpose (lane exactness, part B5): "Active deposits" counts the deposit cells
    // (`depositCellsCount`, 20,689), as the figure above it does; it read the legacy
    // activeDeposits, the live DAO cells (22,379: 20,689 deposits + 1,690 withdrawal requests),
    // which the route no longer sends
    expect(dao).toHaveTextContent('Active deposits20,689');
    expect(dao).not.toHaveTextContent('22,379');
    expect(within(dao).queryByTestId('home-dao-change-24h')).not.toBeInTheDocument();
    expect(dao).not.toHaveTextContent('2,578,825');
    expect(dao).not.toHaveTextContent(/Avg deposit/i);
    // the readability plan's P3: the figure says what it counts, the deposit cells (requests under
    // way apart; the allocation's "Free in the DAO" and its note's two kinds of cell, lane A6, are
    // the others)
    expect(dao).toHaveTextContent(/^Nervos DAOin deposit cells/);
    // re-pinned on purpose (lists lane P3, the link-look gate): a way onward, its arrow the look's
    expect(within(dao).getByRole('link', { name: /^DAO details/ })).toHaveAttribute(
      'href',
      '/mainnet/dao'
    );
  });

  // Lane R (closing A7): beside the two tiles the DAO block's title stood 3.6 px above theirs (a
  // tile's title is set down to its headline's line by its caption; the block's is at its top), and
  // its three figures stood in two columns, the third alone under the first. The row's items stand
  // on their first baselines; the figures are one row, wrapping by whole figures where the block is
  // narrower than the three.
  it('stands the DAO block on the tiles’ baseline, its three figures one row', async () => {
    render(<CkbytesSection />);
    const dao = screen.getByTestId('home-dao');
    await within(dao).findByTestId('home-dao-deposited');
    const row = dao.parentElement as HTMLElement;
    expect(row).toContainElement(screen.getByTestId('home-knowledge-change'));
    expect(row).toHaveClass('items-baseline');
    // its head a tile's caption column: the title and its line under it, no gap between them
    const head = within(dao).getByText('Nervos DAO').parentElement as HTMLElement;
    expect(head.className).not.toMatch(/\bgap-/);
    const figures = dao.querySelector('dl') as HTMLElement;
    expect(figures).toHaveClass('flex', 'flex-wrap');
    expect(figures).not.toHaveClass('grid-cols-2');
    expect(figures.children).toHaveLength(3);
  });

  it('states no depositor change when there is no previous day to compare with', async () => {
    const first = { ...daoStatistics, depositChange24h: null, depositorsChange24h: null };
    server.use(http.get(`${API}/dao/statistics`, () => HttpResponse.json(first)));
    render(<CkbytesSection />);
    const dao = screen.getByTestId('home-dao');
    await within(dao).findByTestId('home-dao-deposited');
    // re-pinned (polish 2.1): the block states no deposits' change of its own (it said "—")
    expect(dao).toHaveTextContent('Depositors16,673Active deposits');
  });
});

describe('CkbytesSection allocation highlight', () => {
  beforeEach(() => {
    stubChartWidth(280);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  async function renderBar() {
    render(<CkbytesSection />);
    const bar = await screen.findByRole('img', { name: /^Knowledge 0\.30 percent/ });
    const seg = (part: string) => bar.querySelector(`[data-segment="${part}"]`) as HTMLElement;
    return { bar, seg };
  }
  const legend = (name: RegExp) => screen.getByRole('button', { name });

  function expectHighlighted(seg: (p: string) => HTMLElement, on: string) {
    for (const part of ['knowledge', 'free', 'dao']) {
      if (part === on) {
        expect(seg(part)).toHaveAttribute('data-active', 'true');
        expect(seg(part)).not.toHaveClass('opacity-35');
      } else {
        expect(seg(part)).not.toHaveAttribute('data-active');
        expect(seg(part)).toHaveClass('opacity-35');
      }
    }
  }
  function expectNoHighlight(seg: (p: string) => HTMLElement) {
    for (const part of ['knowledge', 'free', 'dao']) {
      expect(seg(part)).not.toHaveAttribute('data-active');
      expect(seg(part)).not.toHaveClass('opacity-35');
    }
  }

  it('highlights a hovered segment and reads it out exactly in its legend item', async () => {
    const { seg } = await renderBar();
    fireEvent.pointerEnter(seg('free'));
    expectHighlighted(seg, 'free');
    const free = legend(FREE_ITEM);
    expect(free).toHaveTextContent('Free41,499,405,173.07133425 CKB83.21%');
    expect(within(free).getByText('Free')).toHaveClass('text-text-bright');

    fireEvent.pointerLeave(seg('free'));
    expectNoHighlight(seg);
    // compact, cut (R5, re-pinned on purpose: was 41.50B, rounded up)
    expect(free).toHaveTextContent('Free41.49B CKB83.21%');
    expect(within(free).getByText('Free')).toHaveClass('text-text');
  });

  it('highlights the segment of a hovered legend item', async () => {
    const { seg } = await renderBar();
    // re-pinned on purpose (lane V, V2): the DAO part's name and its note's words; re-pinned on
    // purpose (lane A6, A6-2): the note's two kinds of cell
    const dao = legend(/^Free in the DAO/);
    fireEvent.pointerEnter(dao);
    expectHighlighted(seg, 'dao');
    expect(dao).toHaveTextContent(
      'Free in the DAO8,218,243,616.43799700 CKB16.47% · 8.12B in deposit cells, 91.63M in withdrawing cells'
    );
    fireEvent.pointerLeave(dao);
    expectNoHighlight(seg);
  });

  it('highlights on keyboard focus of a legend item', async () => {
    const { seg } = await renderBar();
    const knowledge = legend(/^Knowledge/);
    act(() => knowledge.focus());
    expect(knowledge).toHaveFocus();
    expectHighlighted(seg, 'knowledge');
    expect(knowledge).toHaveTextContent('Knowledge151,134,245.00000000 CKB151.1 MB · 0.30%');
    act(() => knowledge.blur());
    expectNoHighlight(seg);
  });

  it('toggles the highlight with a tap on touch', async () => {
    const { seg } = await renderBar();
    const free = legend(FREE_ITEM);
    const tap = (el: HTMLElement) => {
      fireEvent.pointerDown(el, { pointerType: 'touch' });
      fireEvent.pointerEnter(el, { pointerType: 'touch' });
      fireEvent.click(el);
      fireEvent.pointerLeave(el, { pointerType: 'touch' });
    };
    tap(free);
    expectHighlighted(seg, 'free');
    tap(free);
    expectNoHighlight(seg);
    tap(seg('dao'));
    expectHighlighted(seg, 'dao');
  });

  it('does not pin on a mouse click', async () => {
    const { seg } = await renderBar();
    const free = legend(FREE_ITEM);
    fireEvent.pointerDown(free, { pointerType: 'mouse' });
    fireEvent.pointerEnter(free, { pointerType: 'mouse' });
    fireEvent.click(free);
    fireEvent.pointerLeave(free, { pointerType: 'mouse' });
    expectNoHighlight(seg);
  });
});

/** A cumulative CKB series of `values` on consecutive days from 2026-10-01, as a chart serves it. */
function series(values: string[]): ChartResponse {
  return {
    title: 'CKBytes',
    yAxisLabel: 'CKB',
    data: values.map((value, i) => ({ date: `2026-10-${String(i + 1).padStart(2, '0')}`, value })),
  };
}

/** Two days, one change of +12.34567891 CKB. */
const TWO_DAYS = series(['100.00000000', '112.34567891']);

/** The widest day the owner's screens met: +268,200,513.51778196 CKB, then its way back. */
const NINE_DIGITS = series(['8000000000.00000000', '8268200513.51778196', '8000000000.00000000']);

// A day's change as a change tile reads it (R5, lib/amount-form.ts): whole CKB in the caption's head
// figure, the exact change on the readout line; one ink for each (BRIEF-ink-size-roles items 1 and 2)
describe('the CKBytes change readout', () => {
  beforeEach(() => {
    stubChartWidth(280);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  // Re-pinned on purpose (R5, lib/amount-form.ts: a chart's head figure is a summary, a chart's
  // readout exact): a day's `value`, the caption's head figure, is the resting headline's whole CKB;
  // its `text`, the readout line's and the live region's, the exact change and its unit. The value
  // was the exact change, "+12.34567891", at the hero step.
  it('writes a day’s change whole for the head figure and exact, with its unit, for the readout', () => {
    const view = changeView(TWO_DAYS)!;
    expect(view.points[0].readout.value).toBe('+12');
    expect(view.points[0].readout.text).toBe('+12.34567891 CKB');
    const { container } = render(<>{view.points[0].readout.value}</>);
    expect(container.innerHTML).not.toMatch(/text-meta|text-text-dim/);
  });

  /**
   * Reads every day of a change tile with the keyboard, the last first (a keyboard focus reads the
   * last bucket, ← the one before): each day's window note, head figure and readout line.
   */
  function readEveryDay(testId: string, days: number) {
    const fig = screen.getByTestId(testId);
    const svg = within(fig).getByRole('img');
    fireEvent.focus(svg);
    const read: { day: string; head: string; line: string }[] = [];
    for (let i = 0; i < days; i++) {
      if (i > 0) fireEvent.keyDown(svg, { key: 'ArrowLeft' });
      read.push({
        day: fig.querySelector('[data-window]')!.textContent!,
        head: screen.getByTestId(`${testId}-headline`).textContent!,
        line: within(fig).getByRole('status').textContent!,
      });
    }
    fireEvent.blur(svg);
    return read.reverse();
  }

  // Measured on the running build (ecb0a4c8): a read day's head figure was its exact change at the
  // hero step, "−1,135,923.00000000" 250.8 px and "+268,200,513.51778196" 277.2 px, wider than every
  // tile from 220 to 277 px. No day's head figure carries decimals: they are the readout line's.
  it('writes no day’s head figure with decimals, the nine-digit day included', async () => {
    const whole = new RegExp(`^[+${MINUS}]?[\\d,]+$`);
    const tiles = (knowledge: ChartResponse, dao: ChartResponse) => [
      { testId: 'home-knowledge-change', chart: knowledge },
      { testId: 'home-dao-change', chart: dao },
    ];
    const rounds = [
      // the fixtures' series, as the section's other tests serve them
      tiles(knowledgeSizeChart, totalDepositChart),
      tiles(NINE_DIGITS, TWO_DAYS),
    ];
    for (const [i, round] of rounds.entries()) {
      if (i > 0) {
        server.use(
          http.get(`${API}/charts/knowledge-size`, () => HttpResponse.json(round[0].chart)),
          http.get(`${API}/dao/charts/total-deposit`, () => HttpResponse.json(round[1].chart))
        );
      }
      const { unmount } = render(<CkbytesSection />);
      for (const { testId, chart } of round) {
        const points = changeView(chart)!.points;
        await waitFor(() =>
          expect(within(screen.getByTestId(testId)).getByRole('img')).toBeInTheDocument()
        );
        const read = readEveryDay(testId, points.length);
        expect(read.map((r) => r.day)).toEqual(points.map((p) => p.label));
        for (const [d, r] of read.entries()) {
          expect(r.head, `${testId} ${r.day}`).toMatch(whole);
          // the exact change is the readout line's
          expect(r.line, `${testId} ${r.day}`).toContain(
            points[d].readout.text.replace(/ CKB$/, '')
          );
        }
      }
      if (i > 0) {
        const nine = readEveryDay('home-knowledge-change', 2);
        expect(nine.map((r) => r.head)).toEqual(['+268,200,513', `${MINUS}268,200,513`]);
      }
      unmount();
    }
  });
});
