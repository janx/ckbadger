// Polish 2026-11-26, lane H (finding 7.2): an asset's head facts stand two by two below lg, the
// phone too. One column made an identity's seven facts seven label / value rows on a phone, about
// 400 px before its term, where the script page's facts stand two by two. From lg they are one row.
import { render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { AssetMetrics } from '@/components/asset/detail-shell';
import { NoBreak } from '@/components/ui/no-break';
import { CkbAmount } from '@/components/ui/ckb-amount';
import { LockWordsView, namedLockWords } from '@/components/ui/lock-kind';

describe('AssetMetrics on a phone (7.2)', () => {
  it('sets its facts in two columns below lg, in one row from lg, never one column', () => {
    render(
      <AssetMetrics
        items={[
          { label: 'Owner', value: 'ckb1…8g2jky8h', size: 'body' },
          { label: 'Expires', value: '2027-09-21' },
          { label: 'Registered', value: '2026-09-21' },
        ]}
      />
    );
    const grid = screen.getByRole('region', { name: 'Metrics' }).querySelector('dl')!;
    expect(grid).toHaveClass('grid', 'grid-cols-2', 'lg:grid-flow-col', 'lg:grid-cols-none');
    expect(grid).not.toHaveClass('grid-cols-1');
    // no breakpoint below lg changes the columns back
    expect([...grid.classList].filter((c) => /^(sm|md):grid-cols/.test(c))).toEqual([]);
  });
});

describe('AssetMetrics: a fact whose note is a sentence (7.2)', () => {
  it('gives it the whole row below lg, one column of the row from lg', () => {
    render(
      <AssetMetrics
        items={[
          { label: 'Holders', value: '181', note: '99 hold one' },
          {
            label: 'Transactions',
            value: '6,416',
            note: '5,040 mints · 1,376 transfers · 0 burns; a transaction may count in more than one',
            wide: true,
          },
        ]}
      />
    );
    const facts = [...screen.getByRole('region', { name: 'Metrics' }).querySelectorAll('dl > div')];
    expect(facts[0]).not.toHaveClass('col-span-2');
    expect(facts[1]).toHaveClass('col-span-2', 'lg:col-span-1');
  });
});

// Fix round (READ-F F5): a head figure its half column cannot hold takes the whole row, decided
// from the figure's own measure (lib/type-metrics: its glyphs at its step) against the grid's
// measured half, not per page. A token's raw supply was cut inside its digits in a 148 px column.
describe('AssetMetrics: a figure wider than its half column (F5)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('gives the row to a figure wider than half the grid, and none to one that fits', () => {
    stubChartWidth(328); // the grid at 360: two halves of (328 − 32) / 2 = 148 px
    render(
      <AssetMetrics
        items={[
          // 21 glyphs at the section step (17 px, 10.2 a glyph): 214.2 px
          { label: 'Supply', value: '999,999,899,700,000,000' },
          // 14 glyphs: 142.8 px, inside its 148
          { label: 'Transfers', value: '66,387 · 1,234' },
          { label: 'Holders', value: '181' },
        ]}
      />
    );
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
    expect(fact('Supply')).toHaveClass('col-span-2', 'lg:col-span-1');
    expect(fact('Transfers')).not.toHaveClass('col-span-2');
    expect(fact('Holders')).not.toHaveClass('col-span-2');
  });
});

// Lane M, sixth round (closing C11): beside a picture, a half-row fact before a fact that takes
// the row would stand beside nothing (the m-NFT's Owner ran three lines at 390, "ckb1…kg9aagjh /
// PW Lock / since 2024-08-29", the half to its right empty, its Class taking the next row): it
// takes the row too, where its note reads on one line.
describe('AssetMetrics beside a picture: no half row left empty (C11)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('gives the row to a half fact whose neighbour takes the next row, and to no other', () => {
    // two halves of (328 − 32) / 2 = 148 px; re-pinned on purpose (seventh round, READ-M6 M6-7):
    // two columns below xl are the breakpoint's (jsdom's window is 1024 wide), not the grid's
    // computed tracks, which this test stubbed
    stubChartWidth(328);
    render(
      <AssetMetrics
        beside
        items={[
          { label: 'Owner', value: 'ckb1…kg9aagjh', size: 'body', note: ['PW Lock'] },
          // 24 glyphs at the body step (14 px, 8.4 a glyph): 201.6 px, wider than its 148
          { label: 'Class', value: 'Non-Fungible Santa Claus', size: 'body' },
          { label: 'Issued', value: '2021-12-24' },
          { label: 'Standard', value: 'm-NFT', size: 'body' },
          { label: 'Note', value: '1', note: 'a sentence', wide: true },
        ]}
      />
    );
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
    // re-pinned on purpose (eighth round, READ-M7 M7-5): no xl:col-span-1 on a fact the measure
    // gives the row (from xl the measure is taken in thirds, and such a fact takes two)
    expect(fact('Class')).toHaveClass('col-span-2');
    // Owner would stand beside nothing: it takes the row
    expect(fact('Owner')).toHaveClass('col-span-2');
    // Issued and Standard fill one row; the wide fact after them leaves no hole
    expect(fact('Issued')).not.toHaveClass('col-span-2');
    expect(fact('Standard')).not.toHaveClass('col-span-2');
  });
});

// Lane M, seventh round (READ-M6 M6-3): the two measures the sixth round added, one test a rule.
// With either taken out the suite stayed green (the reading's mutation probe: 65 of 65 passed).
describe('AssetMetrics: a phrase that stays whole, and the columns it is measured against (C11)', () => {
  const width = Object.getOwnPropertyDescriptor(window, 'innerWidth')!;
  const windowWidth = (px: number) =>
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: px });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    Object.defineProperty(window, 'innerWidth', width);
  });
  const fact = (label: string) =>
    screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;

  it('gives the row to a fact whose whole phrase is wider than its column, and none to one that fits', () => {
    stubChartWidth(328); // two halves of (328 − 32) / 2 = 148 px
    render(
      <AssetMetrics
        items={[
          // 24 glyphs at the note's step (13 px, 7.8 a glyph): 187.2 px, wider than its 148
          {
            label: 'Minted',
            value: '#1',
            note: [<NoBreak key="p">1,234 transfers since issue</NoBreak>],
          },
          // 18 glyphs: 140.4 px, inside its 148
          { label: 'Moved', value: '#2', note: [<NoBreak key="p">2 transfers since</NoBreak>] },
          { label: 'Held', value: '3' },
        ]}
      />
    );
    expect(fact('Minted')).toHaveClass('col-span-2', 'lg:col-span-1');
    expect(fact('Moved')).not.toHaveClass('col-span-2');
    expect(fact('Held')).not.toHaveClass('col-span-2');
  });

  it('measures a fact beside a picture against a third where the grid has three tracks, with no half-row rule', () => {
    stubChartWidth(600); // halves of 284 px, thirds of (600 − 64) / 3 = 178.7 px
    // re-pinned on purpose (seventh round, READ-M6 M6-7): three tracks from xl, the breakpoint the
    // grid's class uses (`xl:grid-cols-3`), not the computed tracks this test stubbed
    windowWidth(1280);
    render(
      <AssetMetrics
        beside
        items={[
          { label: 'Owner', value: 'ckb1…kg9aagjh', size: 'body' },
          // 20 glyphs at the section step (17 px, 10.2 a glyph): 204 px, inside a half, not a third
          { label: 'Held', value: '1,234,567.123456 CKB' },
          { label: 'Minted', value: '#3' },
        ]}
      />
    );
    // re-pinned on purpose (eighth round, READ-M7 M7-5): a fact the measure gives the row takes two
    // of the three tracks from xl (it kept its third, `xl:col-span-1`, and the measure decided
    // nothing there)
    expect(fact('Held')).toHaveClass('col-span-2');
    expect(fact('Held')).not.toHaveClass('xl:col-span-1');
    // a row of three: the fact before it is not given the row (the half-row rule is two tracks')
    expect(fact('Owner')).not.toHaveClass('col-span-2');
    expect(fact('Minted')).not.toHaveClass('col-span-2');
  });
});

// Lane M, seventh round (READ-M6 M6-7): the columns beside a picture are the breakpoint's, two
// below xl and three from it, as the grid's class sets them (`grid-cols-2 xl:grid-cols-3`). They
// were the words of the grid's computed `grid-template-columns`: a grid with no box answers
// `repeat(2, minmax(0px, 1fr))`, three words, and was measured in thirds.
describe('AssetMetrics beside a picture: the columns are the breakpoint’s (M6-7)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('measures in halves below xl whatever the grid’s computed tracks read', () => {
    stubChartWidth(328); // halves of 148 px, thirds of (328 − 64) / 3 = 88 px
    const real = window.getComputedStyle;
    vi.spyOn(window, 'getComputedStyle').mockImplementation((el, pseudo) => {
      const style = real(el, pseudo);
      if ((el as Element).tagName !== 'DL') return style;
      // what a browser answers for a grid with no box: three words, two tracks
      return {
        ...style,
        gridTemplateColumns: 'repeat(2, minmax(0px, 1fr))',
      } as CSSStyleDeclaration;
    });
    render(
      <AssetMetrics
        beside
        items={[
          // 12 glyphs at the section step: 122.4 px, inside a half (148), wider than a third (88)
          { label: 'Held', value: '1,234.56 CKB' },
          { label: 'Minted', value: '#3' },
        ]}
      />
    );
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
    expect(fact('Held')).not.toHaveClass('col-span-2');
    expect(fact('Minted')).not.toHaveClass('col-span-2');
  });
});

// Lane M, seventh round (READ-M6 M6-8): a value is measured as text that is not ours where it is
// not (`foreignTextPx`, the module's measure for it): a CJK collection name draws about twice as
// wide as its UTF-16 units at 0.6 em counted (12 glyphs: 100.8 px counted, about 170 to 210 drawn).
describe('AssetMetrics: a value that is not our text (M6-8)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('measures a CJK name by its graphemes, and gives it the row where they do not fit', () => {
    stubChartWidth(328); // two halves of 148 px
    render(
      <AssetMetrics
        items={[
          // 11 CJK graphemes at the body step (14 px) at 1.25 em: 192.5 px (counted 92.4 at 0.6 em)
          { label: 'Collection', value: '拯救民主纪念收藏第二辑', size: 'body' },
          // 11 Latin glyphs: 92.4 px either way
          { label: 'Standard', value: 'Spore DOB/0', size: 'body' },
        ]}
      />
    );
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
    expect(fact('Collection')).toHaveClass('col-span-2');
    expect(fact('Standard')).not.toHaveClass('col-span-2');
  });
});

// Lane M, seventh round (the wrap probe READ-M6 M6-3 asked for, on a token page): an issuer under a
// lock the registry does not name writes "lock 0x29a81473…c3d43f", held on one line; at 360 it ran
// 24 px past its 148 px column (8 px past the window), on main as on the sixth round, because the
// phrase measure saw only its id (`[data-nobreak]`, 132.6 px), the words held by a class of their
// own. Held by the one piece for it (`NoBreak`), it is measured whole and its fact takes the row.
describe('AssetMetrics: a lock named by its code hash in a note', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it('gives the row to a fact whose "lock 0x…" is wider than its column', () => {
    stubChartWidth(328); // two halves of 148 px
    const words = namedLockWords(
      { name: null, nameBy: null, codeHash: `0x${'29'.repeat(32)}`, hashType: 'data' },
      'sentence'
    );
    render(
      <AssetMetrics
        items={[
          { label: 'Holders', value: '219' },
          {
            label: 'Issuer',
            value: 'ckb1…qq58cdcd',
            size: 'body',
            // "lock 0x29292929…292929": 22 glyphs at the note's step, 171.6 px, wider than its 148
            note: [
              <LockWordsView
                key="lock"
                words={words}
                size="row"
                className="text-text-dim text-small"
              />,
              'owner lock proven by token script',
            ],
          },
        ]}
      />
    );
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
    expect(fact('Issuer')).toHaveClass('col-span-2', 'lg:col-span-1');
    expect(fact('Holders')).not.toHaveClass('col-span-2');
  });
});

// Eighth round (READ-M7 M7-5): beside a picture, a fact whose note is a sentence (`wide`) is one
// column of three from xl, as before; one the measure gives the row takes two of the three.
describe('AssetMetrics beside a picture from xl (M7-5)', () => {
  const width = Object.getOwnPropertyDescriptor(window, 'innerWidth')!;
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    Object.defineProperty(window, 'innerWidth', width);
  });
  it('gives two of three tracks to a fact too wide for a third, and one to a sentence’s fact', () => {
    stubChartWidth(900); // thirds of (900 − 64) / 3 = 278.7 px
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 1440 });
    render(
      <AssetMetrics
        beside
        items={[
          // 36 glyphs at the note's step (7.8 a glyph): 280.8 px, wider than a third
          {
            label: 'Minted',
            value: '#1',
            note: [<NoBreak key="p">1,234,567,890 transfers since minting</NoBreak>],
          },
          { label: 'Transactions', value: '6', note: 'a sentence', wide: true },
          { label: 'Held', value: '3' },
        ]}
      />
    );
    const fact = (label: string) =>
      screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
    expect(fact('Minted')).toHaveClass('col-span-2');
    expect(fact('Minted')).not.toHaveClass('xl:col-span-1');
    expect(fact('Transactions')).toHaveClass('col-span-2', 'xl:col-span-1');
    expect(fact('Held')).not.toHaveClass('col-span-2');
  });
});

// Polish lane Z, Z3 (board 9, ask 7, ruled as recommended; READ-M8 M8-4): from 1280 (xl) beside a
// picture, a fact the measure gave two of three tracks could leave a third of a row empty, and a
// collection's name of 34 Latin glyphs or more (16 CJK at their bound), which wrapped in its third,
// took two and added a row. From xl only what cannot wrap counts as too wide: a figure, and a phrase
// that stays whole (a `NoBreak` unit, in the value or the note); a name wraps in its third.
describe('AssetMetrics beside a picture from xl: only what cannot wrap is too wide (Z3)', () => {
  const width = Object.getOwnPropertyDescriptor(window, 'innerWidth')!;
  const windowWidth = (px: number) =>
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: px });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    Object.defineProperty(window, 'innerWidth', width);
  });
  const fact = (label: string) =>
    screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
  // 36 glyphs at the body step (14 px, 8.4 a glyph): 302.4 px, wider than a third of 278.7
  const longName = 'Lightning Offline Trailblazer Badges';
  // 17 CJK graphemes at the body step at 1.25 em: 297.5 px
  const cjkName = '拯救民主纪念收藏第二辑之长长的名字';

  it('lets a long name wrap in its third, Latin or CJK, and gives the row to a figure too wide', () => {
    stubChartWidth(900); // thirds of (900 − 64) / 3 = 278.7 px: the title column at 1280 and 1440
    windowWidth(1440);
    render(
      <AssetMetrics
        beside
        items={[
          { label: 'Owner', value: 'ckb1…kg9aagjh', size: 'body' },
          { label: 'Collection', value: longName, size: 'body' },
          { label: 'Class', value: cjkName, size: 'body' },
          // 28 glyphs at the section step (17 px, 10.2 a glyph): 285.6 px, a figure, unbreakable
          { label: 'Held', value: '123,456,789,012.12345678 CKB' },
          { label: 'Minted', value: '2026-10-22' },
        ]}
      />
    );
    expect(fact('Collection')).not.toHaveClass('col-span-2');
    expect(fact('Class')).not.toHaveClass('col-span-2');
    expect(fact('Held')).toHaveClass('col-span-2');
    expect(fact('Owner')).not.toHaveClass('col-span-2');
    expect(fact('Minted')).not.toHaveClass('col-span-2');
  });

  it('gives the row to a name’s value whose unit cannot wrap, measured at the value’s step', () => {
    stubChartWidth(900);
    windowWidth(1440);
    render(
      <AssetMetrics
        beside
        items={[
          // a unit of 34 glyphs at the body step: 285.6 px, wider than a third (at the note's 13 px
          // it would be 265.2, inside)
          {
            label: 'Owner',
            value: <NoBreak>ckb1qzda0cr08m85hc8jlnfp3zer7xulej</NoBreak>,
            size: 'body',
          },
          { label: 'Minted', value: '#3' },
        ]}
      />
    );
    expect(fact('Owner')).toHaveClass('col-span-2');
    expect(fact('Minted')).not.toHaveClass('col-span-2');
  });

  it('keeps the whole value’s measure below xl, where a name wider than its half takes the row', () => {
    stubChartWidth(600); // halves of (600 − 32) / 2 = 284 px
    windowWidth(1024);
    render(
      <AssetMetrics
        beside
        items={[
          { label: 'Owner', value: 'ckb1…kg9aagjh', size: 'body' },
          { label: 'Collection', value: longName, size: 'body' },
        ]}
      />
    );
    expect(fact('Collection')).toHaveClass('col-span-2');
  });
});

// Fix round (READ-Z Z-3, lane Z's question 4): the measure counted a value's whole text at the
// value's step, an amount's unit too, which the amount draws at the meta step: "221.99997729 CKB"
// was counted 163.2 px against a 163 px half at 390 (16 glyphs at 17 px) and its fact took the row,
// though it draws 12 glyphs at 17 px and " CKB" at 12, 151.2 px. Each run is counted at the step it
// is drawn at, the step its nearest element names, else the value's.
describe('AssetMetrics counts each run of a value at the step it is drawn at (Z-3)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const fact = (label: string) =>
    screen.getByText(label, { selector: 'dt' }).parentElement as HTMLElement;
  const held = (shannons: bigint) => (
    <CkbAmount form="exact" shannons={shannons} signed={false} tone="plain" />
  );

  it('keeps an exact amount in its half where its digits and its unit, each at its step, fit', () => {
    stubChartWidth(358); // the head at 390: halves of (358 − 32) / 2 = 163 px
    render(
      <AssetMetrics
        beside
        items={[
          { label: 'Last moved', value: 'never' },
          // 12 glyphs at 17 px (122.4) and " CKB" at 12 px (28.8): 151.2 px, inside 163
          { label: 'CKB held in its cell', value: held(BigInt('22199997729')) },
          { label: 'Content', value: 'dob/1', size: 'body' },
          { label: 'Standard', value: 'Spore', size: 'body' },
        ]}
      />
    );
    expect(fact('CKB held in its cell')).not.toHaveClass('col-span-2');
    expect(fact('Content')).not.toHaveClass('col-span-2');
  });

  it('still gives the row to an amount whose runs, each at its step, are wider than the half', () => {
    stubChartWidth(358);
    render(
      <AssetMetrics
        beside
        items={[
          { label: 'Last moved', value: 'never' },
          // 22 glyphs at 17 px (224.4) and " CKB" at 12 px (28.8): 253.2 px
          { label: 'CKB held in its cell', value: held(BigInt('123456789012345678')) },
        ]}
      />
    );
    expect(fact('CKB held in its cell')).toHaveClass('col-span-2');
  });

  it('counts a run in a phrase that stays whole at the step its element names', () => {
    stubChartWidth(358);
    render(
      <AssetMetrics
        items={[
          { label: 'Held', value: '3' },
          {
            label: 'Moved',
            value: '#2',
            // 16 glyphs: at the note's 13 px 124.8 px (inside 163); drawn at 22 px, 211.2
            note: [
              <NoBreak key="p">
                <span className="text-hero">1,234,567 blocks</span>
              </NoBreak>,
            ],
          },
        ]}
      />
    );
    expect(fact('Moved')).toHaveClass('col-span-2');
    expect(fact('Held')).not.toHaveClass('col-span-2');
  });
});
