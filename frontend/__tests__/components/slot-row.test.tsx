import { describe, expect, it } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { SlotRow } from '@/components/ui/slot-row';
import { PHONE_SHARE_TRACK } from '@/components/ui/share-bar';
import { phoneLines } from '@/__tests__/utils/phone-row';

/**
 * Polish 2026-11-26, finding 7.1: a list row on a phone was a run of text that wrapped anywhere
 * (`USDC · sUDT · 833 holders / 19,010 transfers · CKB held ÷ occupied ×2.71`), so no field kept a
 * place a reader could scan down. The lists share one row, taken from the DAO depositors' row: the
 * name and the key figure; fixed facts, each line a start and an end; one bar on the list's one
 * track. Every field has its line and its place on every row of its list.
 */
describe('SlotRow: every field on its line and in its place (polish 7.1)', () => {
  const row = (props: Partial<Parameters<typeof SlotRow>[0]> = {}) =>
    render(
      <SlotRow
        testId="slot"
        head={300}
        lead={<span data-testid="lead">1</span>}
        indent="rank"
        name={<a href="/x">ckb1…3x8k26</a>}
        figure={<span>670,734,836 CKB</span>}
        facts={[
          {
            key: 'counts',
            start: <span>11,867 holders</span>,
            end: <span>66,387 transfers</span>,
            budget: 300,
          },
          { key: 'supply', start: <span>supply 24,255,256 RGB++</span> },
        ]}
        bar={{
          value: 812,
          scale: 1000,
          color: 'var(--c-gold)',
          figure: '8.12%',
        }}
        {...props}
      />
    );

  it('draws the name and the key figure, then each fact line, then the bar, in that order', () => {
    row();
    const lines = phoneLines(screen.getByTestId('slot'));
    expect(lines.map((l) => [l.key, l.tone, l.left, l.right])).toEqual([
      ['name', 'head', '1ckb1…3x8k26', '670,734,836 CKB'],
      ['counts', 'body', '11,867 holders', '66,387 transfers'],
      ['supply', 'quiet', 'supply 24,255,256 RGB++', null],
      // re-pinned on purpose (I2, READ-E E4): a bar line holds no end (the holders' lock and
      // deposits, the scripts' live cells stand on lines of their own or a fact line's end)
      ['bar', 'quiet', '8.12%', null],
    ]);
  });

  // A fact keeps its own units (a Labelled figure is one); a phrase breaks between its words
  // inside its own part (the scripts' "upgradable by a multisig or one key"), never into the end's.
  it('holds each end at its line’s right edge, the start wrapping beside it in its own part', () => {
    row();
    const counts = screen.getByTestId('slot').querySelector('[data-line="counts"]')!;
    // the start wraps beside the held end (PhoneRow's hold), the end keeps the right edge
    expect(counts.querySelector('[data-part="left"]')).toHaveClass('basis-0', 'min-w-min');
    expect(counts.querySelector('[data-part="right"]')).toHaveClass('ml-auto');
    expect(counts.querySelectorAll('[data-slot]')).toHaveLength(2);
  });

  it('starts every line after the lead, at one left edge', () => {
    row();
    const slot = screen.getByTestId('slot');
    for (const key of ['counts', 'supply', 'bar'])
      expect(slot.querySelector(`[data-line="${key}"] [data-part="left"] > span`)).toHaveClass(
        'ml-[22px]'
      );
    render(
      <SlotRow
        testId="marked"
        head={300}
        lead={<span>◎</span>}
        indent="mark"
        name="Token"
        figure="1 CKB"
        facts={[{ key: 'counts', start: '2 holders' }]}
      />
    );
    expect(
      screen.getByTestId('marked').querySelector('[data-line="counts"] [data-part="left"] > span')
    ).toHaveClass('ml-[18px]');
  });

  it('draws the bar on the list’s one track, the same length on every row, its figure in one box', () => {
    row();
    const track = screen.getByTestId('slot').querySelector('[data-share-track]') as HTMLElement;
    expect(track.style.width).toBe(`${PHONE_SHARE_TRACK}px`);
    expect(screen.getByText('8.12%')).toHaveClass('w-[7ch]', 'text-right');
  });

  it('draws the list’s axis over a bar where the list gives one (its first row), at the bar’s edge', () => {
    row({
      bar: {
        value: 41,
        scale: 1000,
        color: 'var(--c-data)',
        figure: '4.18%',
        axis: <span>0 100%</span>,
      },
    });
    const slot = screen.getByTestId('slot');
    expect(phoneLines(slot).map((l) => l.key)).toEqual(['name', 'counts', 'supply', 'axis', 'bar']);
    expect(slot.querySelector('[data-line="axis"] [data-part="left"] > span')).toHaveClass(
      'ml-[22px]'
    );
  });

  // re-pinned on purpose (I2, READ-E E4, E7): six lines, where no two facts share a 360 px
  // phone's line at their widest (the pool's row), each on its line on every row
  it('draws no bar line where the list has no bar, and refuses more than six fact lines', () => {
    row({ bar: undefined });
    expect(screen.getByTestId('slot').querySelector('[data-line="bar"]')).toBeNull();
    expect(() =>
      render(
        <SlotRow
          head={300}
          name="x"
          figure="y"
          facts={[1, 2, 3, 4, 5, 6, 7].map((i) => ({ key: `f${i}`, start: `${i}` }))}
        />
      )
    ).toThrow('a slot row holds at most 6 lines of facts');
  });
});

// I2 (READ-E E3, E4): a held line states its widest; a bar says what it measures on every row.
describe('SlotRow: budgets and a bar’s name (I2)', () => {
  it('refuses a line that holds an end and states no budget, and writes the budget on the line', () => {
    expect(() =>
      render(
        <SlotRow head={300} name="x" figure="y" facts={[{ key: 'f', start: 'a', end: 'b' }]} />
      )
    ).toThrow('slot row line "f" holds two parts and states no budget');
    render(
      <SlotRow
        testId="held"
        head={300}
        name="x"
        figure="y"
        facts={[
          { key: 'f', start: 'a', end: 'b', budget: 287.4 },
          { key: 'g', start: 'c' },
        ]}
      />
    );
    const row = screen.getByTestId('held');
    expect(row.querySelector('[data-line="f"]')).toHaveAttribute('data-budget-px', '287.4');
    expect(row.querySelector('[data-line="g"]')).not.toHaveAttribute('data-budget-px');
  });

  it('draws no line for a fact a row has nothing for (no lock to name)', () => {
    render(
      <SlotRow
        testId="bare"
        head={300}
        name="x"
        figure="y"
        facts={[
          { key: 'lock', start: false },
          { key: 'g', start: 'c' },
        ]}
      />
    );
    expect(phoneLines(screen.getByTestId('bare')).map((l) => l.key)).toEqual(['name', 'g']);
  });

  it('names its bar after its number, and the track is an image of that number', () => {
    render(
      <SlotRow
        testId="named"
        head={300}
        name="x"
        figure="y"
        facts={[]}
        bar={{
          value: 610,
          scale: 1000,
          color: 'var(--c-data)',
          figure: '61.00%',
          name: 'occupied',
          label: '61.00% occupied',
        }}
      />
    );
    const bar = screen.getByTestId('named').querySelector('[data-line="bar"]')!;
    expect(bar.textContent).toBe('61.00% occupied');
    expect(
      within(bar as HTMLElement).getByRole('img', { name: '61.00% occupied' })
    ).toHaveAttribute('data-share-track');
    expect(within(bar as HTMLElement).getByText('occupied')).toHaveAttribute(
      'data-role',
      'figure-label'
    );
  });
});
