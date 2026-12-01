import { describe, expect, it } from 'vitest';
import { render } from '@/__tests__/utils/test-utils';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { ActivityTitle } from '@/components/activity/activity-row';
import { StatusStrip } from '@/components/ui/status-strip';
import { ByteScaleMap, type ScaleSegment } from '@/components/ui/hex-map';
import { TraitText } from '@/components/asset/trait-text';
import type { GlobalActivity } from '@/lib/api';

/**
 * Lane C6's fix round, B: the page probe read every tier of the 90 pages on the fixed build and
 * found strings that carry " · " drawn raw by the component they are handed to: a feed's own
 * headline ("UTXOSwap · swap exact input settled"), an uncle's epoch in the status strip
 * ("15,369 · 757 / 1,359"), a byte map's note, a trait's display ("SVG image · 3,164 characters").
 * A string built in a variable and handed on is beyond what the separator gate's AST states; each
 * of these components draws what it is handed by the helper, so its run breaks between its items.
 */
const SPACED = /(^|\s)[·–](\s|$)/;
/**
 * The text nodes that hold a spaced mark outside the helper's units: drawn raw. A separated list's
 * own separator (`Dotted`'s, hung before its item, main's PA-25 geometry: board 17, ask 2) is the
 * list's, not raw (lane C6's third fix round).
 */
function rawMarks(root: Element): string[] {
  const out: string[] = [];
  const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const el = n.parentElement!;
    if (el.closest('[data-separator], [data-nobreak], [data-count-unit], [data-dotted-separator]'))
      continue;
    if (SPACED.test(n.textContent ?? '')) out.push(n.textContent!);
  }
  return out;
}
const items = (root: Element) =>
  [...root.querySelectorAll('[data-fact]')].map((f) => f.textContent!.replace(/\s+/g, ' '));

describe('a string of facts handed to a component is drawn by the helper', () => {
  it('draws a feed’s own headline as its items, its count held to the last', () => {
    const activity = {
      txHash: `0x${'ab'.repeat(32)}`,
      parties: [{ address: seededAddress('a1') }],
    } as unknown as GlobalActivity;
    const { container } = render(
      <p>
        <ActivityTitle
          activity={activity}
          mark={null}
          headline="UTXOSwap · swap exact input settled"
          count={3}
        />
      </p>
    );
    expect(rawMarks(container)).toEqual([]);
    expect(container.textContent!.replace(/\s+/g, ' ')).toBe(
      'UTXOSwap · swap exact input settled ×3'
    );
    expect(items(container)).toEqual(['UTXOSwap ·', 'swap exact input settled ×3']);
  });

  it('draws a status fact’s value and note as their items', () => {
    const { container } = render(
      <StatusStrip
        label="Uncle facts"
        facts={[
          {
            label: 'epoch',
            value: '15,369 · 757 / 1,359',
            note: 'not a position in its epoch · consensus checks an uncle’s epoch number only',
          },
        ]}
      />
    );
    expect(rawMarks(container)).toEqual([]);
    expect(items(container)).toEqual([
      '15,369 ·',
      '757 / 1,359',
      'not a position in its epoch ·',
      'consensus checks an uncle’s epoch number only',
    ]);
  });

  it('draws a byte map’s note as its items', () => {
    const segments: ScaleSegment[] = [
      {
        key: 'a',
        start: 0,
        end: 4,
        label: 'a',
        short: 'a',
        color: 'var(--c-ink-quiet)',
        title: 'a',
      },
    ];
    const { container } = render(
      <ByteScaleMap
        label="DNA"
        total={4}
        segments={segments}
        note="prev.bg reads byte 6 too · prev.type, Author and Source read byte 0 too"
      />
    );
    expect(rawMarks(container)).toEqual([]);
    expect(items(container)).toEqual([
      'prev.bg reads byte 6 too ·',
      'prev.type, Author and Source read byte 0 too',
    ]);
  });

  it('draws a trait’s display as its items, every character kept', () => {
    const { container } = render(
      <p>
        <TraitText text="SVG image · 3,164 characters" />
      </p>
    );
    expect(rawMarks(container)).toEqual([]);
    expect(container.textContent).toBe('SVG image · 3,164 characters');
    expect(items(container)).toEqual(['SVG image ·', '3,164 characters']);
  });
});
