import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import {
  CompositionSet,
  OFFCHAIN_INK,
  OFFCHAIN_SHADE,
  compositionCountsFromAddress,
  compositionCountsFromCollection,
  type CompositionCounts,
} from '@/components/ui/composition-set';
import { PALETTE, THEMES, contrastRatio, overGround } from '@/lib/palette';
import { inkOf, QUIET } from '@/__tests__/utils/ink-role';

// Consistency round C8: a set's composition is first-class information — "N of M fully
// on-chain", the 8 px set bar, and the five-tier legend with every tier's count, zeros kept dim.
const allBtc: CompositionCounts = {
  pure_ckb: 0,
  btc_ckb: 1298,
  decentralized_mixture: 0,
  centralized_mixture: 0,
  unknown: 0,
  decode_pending: 0,
};

/** The palette's least contrast between neighbouring fills of a stack (palette.ts, the DAO bands). */
const STACK_STEP = 1.5;
/** A track's own step from the page ground (palette.ts `bar-track`, 1.30 : 1 by night). */
const TRACK_STEP = 1.3;

const legendCounts = (group: HTMLElement) =>
  within(group)
    .getAllByRole('listitem')
    .map((li) => [li.getAttribute('data-tier'), li.querySelector('[data-count]')!.textContent]);

describe('CompositionSet', () => {
  it('says how many of the set are fully on-chain and lists all five tiers, zeros kept', () => {
    render(<CompositionSet counts={allBtc} total={1298} />);
    const group = screen.getByRole('group', { name: 'Object composition' });
    expect(group).toHaveTextContent('1,298 of 1,298 fully on-chain');
    expect(legendCounts(group)).toEqual([
      ['pure_ckb', '0'],
      ['btc_ckb', '1,298'],
      ['decentralized_mixture', '0'],
      ['centralized_mixture', '0'],
      ['unknown', '0'],
    ]);
    // Zero tiers stay in the legend, their 0 a datum in the dim ink (R4, re-pinned on purpose:
    // it was the ghost); the held tier is bright.
    const items = within(group).getAllByRole('listitem');
    expect(items[0]).toHaveAttribute('data-zero', 'true');
    expect(items[0].querySelector('[data-count]')).toHaveClass('text-text-dim');
    expect(items[1]).not.toHaveAttribute('data-zero');
    expect(items[1].querySelector('[data-count]')).toHaveClass('text-text-bright');
  });

  it('draws one 8 px bar whose segments are the non-zero tiers in proportion', () => {
    render(
      <CompositionSet
        counts={{ ...allBtc, btc_ckb: 600, pure_ckb: 200, centralized_mixture: 200 }}
        total={1000}
      />
    );
    const bar = screen.getByRole('img', { name: /Composition of the 1,000 objects/ });
    expect(bar).toHaveClass('h-2');
    // re-pinned on purpose (polish lane C, READ-B B2): the bar's order is the legend's, the
    // permanence scale (it drew BTC+CKB first)
    expect(bar).toHaveAccessibleName(
      'Composition of the 1,000 objects: Pure CKB 200, BTC+CKB 600, Centralized mix 200'
    );
    const parts = [...bar.querySelectorAll<HTMLElement>('[data-tier-share]')];
    expect(parts.map((p) => [p.dataset.tierShare, p.style.width])).toEqual([
      ['pure_ckb', '20%'],
      ['btc_ckb', '60%'],
      ['centralized_mixture', '20%'],
    ]);
    expect(screen.getByRole('group')).toHaveTextContent('800 of 1,000 fully on-chain');
  });

  it('adds up: the legend counts sum to the set, and a set that does not add up fails', () => {
    const counts = { ...allBtc, btc_ckb: 5, unknown: 2, decode_pending: 1 };
    render(<CompositionSet counts={counts} total={8} />);
    const group = screen.getByRole('group');
    const shown = legendCounts(group).map(([, n]) => Number(n));
    expect(shown.reduce((a, b) => a + b, 0)).toBe(8);
    // Decode pending is listed only while some object awaits decoding.
    expect(legendCounts(group).map(([t]) => t)).toContain('decode_pending');
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() => render(<CompositionSet counts={counts} total={9} />)).toThrow(
      'composition counts 8 objects, the set has 9'
    );
    log.mockRestore();
  });

  // Polish lane D6, D6-2 (board 12, ask 2, ruled as recommended): the default caption says the
  // BTC+CKB tier in its one set of words, many objects (it said "pictures in Bitcoin inscriptions");
  // a set of Pure CKB objects alone keeps its words
  it('says where the on-chain parts live by the tier’s one set of words, for many objects', () => {
    const { unmount } = render(<CompositionSet counts={allBtc} total={1298} />);
    expect(screen.getByRole('group')).toHaveTextContent(
      /^1,298 of 1,298 fully on-chain · records live in CKB cells, which name their images on Bitcoin/
    );
    unmount();
    const mixed = render(
      <CompositionSet
        counts={{ ...allBtc, btc_ckb: 10, pure_ckb: 1, centralized_mixture: 3 }}
        total={14}
      />
    );
    expect(screen.getByRole('group')).toHaveTextContent(
      /^11 of 14 fully on-chain · records live in CKB cells; their images do too, or are named on Bitcoin/
    );
    mixed.unmount();
    render(<CompositionSet counts={{ ...allBtc, btc_ckb: 0, pure_ckb: 5 }} total={5} />);
    expect(screen.getByRole('group')).toHaveTextContent(
      /^5 of 5 fully on-chain · records and content in CKB cells/
    );
    expect(screen.getByRole('group')).not.toHaveTextContent(/inscription|picture/);
  });

  it('names the set: collections on the inventory, with its own caption', () => {
    render(
      <CompositionSet
        counts={{ ...allBtc, btc_ckb: 0, pure_ckb: 90, centralized_mixture: 110 }}
        total={200}
        noun="collections"
        caption="so are 4,200 live objects"
      />
    );
    expect(screen.getByRole('group')).toHaveTextContent(
      '90 of 200 collections are fully on-chain · so are 4,200 live objects'
    );
  });

  it('turns the legend into filter buttons when asked, the empty tiers disabled', () => {
    const onSelect = vi.fn();
    render(
      <CompositionSet
        counts={{ ...allBtc, btc_ckb: 0, pure_ckb: 90, centralized_mixture: 110 }}
        total={200}
        noun="collections"
        filter={{ selected: 'pure_ckb', onSelect, label: 'Filter by composition' }}
      />
    );
    const chips = screen.getByRole('group', { name: 'Filter by composition' });
    const buttons = within(chips).getAllByRole('button');
    // re-pinned on purpose (polish 2026-11-26, finding 2.6): an empty tier's chip writes no number;
    // re-pinned again (I2, READ-E E6): it says "(none)" to a reader and it filters, as a filter
    // chip at zero does (the plan's ruling: quiet, no number, it still filters); it was disabled
    expect(buttons.map((b) => b.textContent)).toEqual([
      // re-pinned on purpose (polish lane H2): the All chip's whole is the class tab's
      'All',
      'Pure CKB 90',
      'BTC+CKB (none)',
      'Decentralized mix (none)',
      'Centralized mix 110',
      'Unknown (none)',
    ]);
    expect(buttons[1]).toHaveAttribute('aria-pressed', 'true');
    expect(buttons[2]).toBeEnabled();
    fireEvent.click(buttons[2]);
    expect(onSelect).toHaveBeenCalledWith('btc_ckb');
    fireEvent.click(buttons[4]);
    expect(onSelect).toHaveBeenCalledWith('centralized_mixture');
    fireEvent.click(buttons[0]);
    expect(onSelect).toHaveBeenCalledWith('');
  });

  // Polish 2026-11-26, finding 2.6: a filter chip whose count is zero carries no number and is
  // quiet, the filter chips' one rule (lib/control-row-fit.ts `countShown`); the legend that is no
  // filter keeps its zeros, a datum (C8).
  it('writes no number on an empty tier’s filter chip, its words quiet; the legend keeps its 0', () => {
    const counts = { ...allBtc, btc_ckb: 0, pure_ckb: 90, centralized_mixture: 110 };
    const { unmount } = render(
      <CompositionSet
        counts={counts}
        total={200}
        noun="collections"
        filter={{ selected: undefined, onSelect: () => {}, label: 'Filter by composition' }}
      />
    );
    const empty = within(screen.getByRole('group', { name: 'Filter by composition' })).getByRole(
      'button',
      { name: /^BTC\+CKB/ }
    );
    expect(empty.querySelector('[data-count]')).toBeNull();
    expect(inkOf(within(empty).getByText('BTC+CKB'))).toBe(QUIET);
    // I2 (READ-E E6): one rule with the filter chips: the zero said to a reader, and a chosen
    // zero tier bright as a chosen chip is
    expect(empty).toHaveAccessibleName(/BTC\+CKB \(none\)$/);
    unmount();
    const chosen = render(
      <CompositionSet
        counts={counts}
        total={200}
        noun="collections"
        filter={{ selected: 'btc_ckb', onSelect: () => {}, label: 'Filter by composition' }}
      />
    );
    expect(inkOf(within(chosen.container).getByText('BTC+CKB'))).toBe('text-text-bright');
    chosen.unmount();
    render(<CompositionSet counts={counts} total={200} noun="collections" />);
    expect(screen.getAllByRole('listitem')[1]).toHaveTextContent('BTC+CKB 0');
  });

  it('reads the address and collection payloads into one count shape', () => {
    expect(
      compositionCountsFromAddress({
        pureCkb: 1,
        btcCkb: 2,
        decentralizedMixture: 3,
        centralizedMixture: 4,
        unknown: 5,
        decodePending: 6,
      })
    ).toEqual({
      pure_ckb: 1,
      btc_ckb: 2,
      decentralized_mixture: 3,
      centralized_mixture: 4,
      unknown: 5,
      decode_pending: 6,
    });
    // A collection states its on-chain count (Pure CKB + BTC+CKB) and each other tier.
    expect(
      compositionCountsFromCollection({
        tier: 'btc_ckb',
        onchainCount: 10,
        pureCkbCount: 3,
        decentralizedMixtureCount: 0,
        centralizedMixtureCount: 1,
        unknownCount: 2,
        onchainRatio: '0.7692',
      })
    ).toEqual({
      pure_ckb: 3,
      btc_ckb: 7,
      decentralized_mixture: 0,
      centralized_mixture: 1,
      unknown: 2,
      decode_pending: 0,
    });
    expect(() =>
      compositionCountsFromCollection({
        tier: 'pure_ckb',
        onchainCount: 1,
        pureCkbCount: 3,
        decentralizedMixtureCount: 0,
        centralizedMixtureCount: 0,
        unknownCount: 0,
        onchainRatio: null,
      })
    ).toThrow('on-chain count 1 is below its Pure CKB count 3');
  });

  // Polish 2026-11-26, lane C (finding 3.1): an m-NFT class of 2,408 objects, all Centralized
  // mix, read "0 of 2,408 fully on-chain" over one whole bar in the track's own tone (1.19 : 1 to
  // it by night, 1.02 by day): an empty rail. What is there is drawn: no track under the bar, and
  // every off-chain tier a fill that cannot pass for one.
  it('draws a set with none fully on-chain as what it holds, never as an empty track (0 of 2,408)', () => {
    render(
      <CompositionSet
        counts={{ ...allBtc, btc_ckb: 0, centralized_mixture: 2408 }}
        total={2408}
        caption={null}
      />
    );
    expect(screen.getByRole('group')).toHaveTextContent('0 of 2,408 fully on-chain');
    const bar = screen.getByRole('img', {
      name: 'Composition of the 2,408 objects: Centralized mix 2,408',
    });
    // no track: nothing under the parts that could show as an empty rail
    expect(bar.className).not.toMatch(/(^|\s)bg-/);
    const parts = [...bar.querySelectorAll<HTMLElement>('[data-tier-share]')];
    expect(parts.map((p) => [p.dataset.tierShare, p.style.width])).toEqual([
      ['centralized_mixture', '100%'],
    ]);
    const shade = Number(parts[0].style.opacity);
    for (const theme of THEMES)
      expect(
        contrastRatio(overGround(theme, OFFCHAIN_INK, shade), PALETTE[theme]['bar-track']),
        theme
      ).toBeGreaterThanOrEqual(TRACK_STEP);
  });

  // READ-B B2: with no track under the bar, the off-chain tiers are told apart from EACH OTHER by
  // tone: every two side by side at least the palette's 1.5 : 1 for a stack's neighbouring fills,
  // each 1.5 : 1 from the ground and a track's step (1.3 : 1) from the track's tone. Lane C's first
  // shades stood 1.09 to 1.37 : 1 apart.
  it('tells every off-chain tier from its neighbour, the ground and an empty track, in both themes', () => {
    const order = ['decentralized_mixture', 'centralized_mixture', 'unknown', 'decode_pending'];
    expect(Object.keys(OFFCHAIN_SHADE)).toEqual(order);
    const shades = order.map((t) => OFFCHAIN_SHADE[t as keyof typeof OFFCHAIN_SHADE]);
    // told apart by how much of the ink shows: the more permanent, the more
    expect([...shades].sort((a, b) => b - a)).toEqual(shades);
    for (const theme of THEMES) {
      const fills = shades.map((shade) => overGround(theme, OFFCHAIN_INK, shade));
      for (let i = 1; i < fills.length; i++)
        expect(
          contrastRatio(fills[i - 1], fills[i]),
          `${theme} ${order[i - 1]} / ${order[i]}`
        ).toBeGreaterThanOrEqual(STACK_STEP);
      for (const [i, fill] of fills.entries()) {
        expect(
          contrastRatio(fill, PALETTE[theme]['base-bg']),
          `${theme} ${order[i]} on the ground`
        ).toBeGreaterThanOrEqual(STACK_STEP);
        expect(
          contrastRatio(fill, PALETTE[theme]['bar-track']),
          `${theme} ${order[i]} against the track`
        ).toBeGreaterThanOrEqual(TRACK_STEP);
      }
    }
  });

  // READ-B B2: ONE order for the bar and its legend, the permanence scale as the chain's index
  // declares it, and each legend entry a swatch in its segment's own fill.
  it('draws the bar and its legend in one order, each entry with a swatch in its segment’s fill', () => {
    const counts = {
      pure_ckb: 1,
      btc_ckb: 2,
      decentralized_mixture: 3,
      centralized_mixture: 4,
      unknown: 5,
      decode_pending: 6,
    };
    render(<CompositionSet counts={counts} total={21} />);
    const group = screen.getByRole('group', { name: 'Object composition' });
    const bar = within(group).getByRole('img', { name: /^Composition of/ });
    const segments = [...bar.querySelectorAll<HTMLElement>('[data-tier-share]')];
    const entries = within(group).getAllByRole('listitem');
    const order = [
      'pure_ckb',
      'btc_ckb',
      'decentralized_mixture',
      'centralized_mixture',
      'unknown',
      'decode_pending',
    ];
    expect(segments.map((p) => p.dataset.tierShare)).toEqual(order);
    expect(entries.map((li) => li.getAttribute('data-tier'))).toEqual(order);
    for (const [i, segment] of segments.entries()) {
      const swatch = entries[i].querySelector(`[data-swatch="${order[i]}"]`) as HTMLElement;
      expect(swatch, order[i]).not.toBeNull();
      expect(swatch).toHaveAttribute('aria-hidden', 'true');
      for (const prop of ['background-color', 'background-image', 'opacity'])
        expect(swatch.style.getPropertyValue(prop), `${order[i]} ${prop}`).toBe(
          segment.style.getPropertyValue(prop)
        );
    }
  });

  it('draws no bar for an empty set: no empty container in its place', () => {
    render(<CompositionSet counts={{ ...allBtc, btc_ckb: 0 }} total={0} />);
    expect(screen.getByRole('group')).toHaveTextContent('0 of 0 fully on-chain');
    expect(screen.queryByRole('img', { name: /^Composition of/ })).toBeNull();
  });
});
