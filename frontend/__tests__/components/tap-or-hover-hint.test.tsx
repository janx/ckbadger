import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { TapOrHoverHint, tapOrHover } from '@/components/ui/tap-or-hover-hint';
import { ReadoutRow } from '@/components/ui/readout-row';

describe('the tap-or-hover hint (R6: one wording for every hover target)', () => {
  it('says "tap or hover", with what to tap, capitalised at a sentence start', () => {
    expect(tapOrHover()).toBe('tap or hover');
    expect(tapOrHover('a day')).toBe('tap or hover a day');
    expect(tapOrHover('a party or a pair.', { capital: true })).toBe(
      'Tap or hover a party or a pair.'
    );
    expect(() => tapOrHover(' ')).toThrow('tap-or-hover hint: an empty target');
  });

  it('renders the same words inline, marked as the shared hint', () => {
    render(
      <p>
        dots: when each version was deployed · <TapOrHoverHint what="for its name" />
      </p>
    );
    const hint = screen.getByText('tap or hover for its name');
    expect(hint.tagName).toBe('SPAN');
    expect(hint).toHaveAttribute('data-hint', 'tap-or-hover');
    expect(hint.parentElement).toHaveTextContent(
      'dots: when each version was deployed · tap or hover for its name'
    );
  });

  // PB-23: the dot that leads the hint belongs to it, drawn only when the hint is. Wave A's board,
  // ask 5, ruled (the dot keeps with the word before it): the dot and the space before it are held
  // to the sentence the hint follows, and the space after the dot is a plain one, the line's break
  // (it was a no-break space after the dot: a line broke before the dot and began with it).
  it('leads a dotted hint with a dot held to the words before it', () => {
    const { container } = render(
      <p>
        Each trait is read from the object’s DNA, below
        <TapOrHoverHint what="one to find its gene" dotted />
      </p>
    );
    const hint = container.querySelector('[data-hint]')!;
    const dot = hint.querySelector('[data-separator]')!;
    // after the sentence (another element's text) the space before the dot is a no-break space
    expect(dot.textContent).toBe('\u00a0·');
    expect(dot).toBe(hint.firstChild);
    // a plain space after the dot: the line's break
    expect(dot.nextSibling!.textContent).toBe(' ');
    expect(hint.textContent).toBe('\u00a0· tap or hover one to find its gene');
    expect(container.textContent).toBe(
      'Each trait is read from the object’s DNA, below\u00a0· tap or hover one to find its gene'
    );
  });

  // UI review 2026-11-14 (U-08, ruling R4): a hint is information, so it is the dim ink wherever
  // it stands; the ghost (1.9:1 by night) is only for padding zeros and decoration.
  it('draws the hint in the dim ink, wherever it stands', () => {
    render(
      <>
        <TapOrHoverHint what="a party or an asset" className="text-meta" />
        <TapOrHoverHint what="a day" />
      </>
    );
    for (const words of ['tap or hover a party or an asset', 'tap or hover a day']) {
      const hint = screen.getByText(words);
      expect(hint, words).toHaveClass('text-text-dim');
      expect(hint, words).not.toHaveClass('text-text-ghost');
    }
  });

  it('is the hint the readout line under a figure offers', () => {
    render(
      <ReadoutRow label="Day readout" pinned={false}>
        {null}
      </ReadoutRow>
    );
    const hint = screen.getByText('tap or hover');
    expect(hint).toHaveAttribute('data-hint', 'tap-or-hover');
    expect(hint).toHaveClass('whitespace-nowrap', 'text-meta');
  });
});
