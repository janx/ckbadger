import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import {
  TapOrHoverHint,
  TapOrHoverHintProvider,
  tapOrHover,
} from '@/components/ui/tap-or-hover-hint';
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
  // ask 5, ruled (the dot keeps with the word before it), and lane C6's fix round (a separated run
  // breaks between its items): the hint closes a run of the sentence it follows (`after`), the
  // sentence and the hint each an item, the dot closing the sentence's; where the page's one hint
  // stands elsewhere, the sentence alone, with no dot.
  it('closes the sentence it follows with its dot, both whole items of one run', () => {
    const { container } = render(
      <p>
        <TapOrHoverHint
          what="one to find its gene"
          after="Each trait is read from the object’s DNA, below"
        />
      </p>
    );
    const boxes = [...container.querySelectorAll('[data-fact]')];
    expect(boxes.map((b) => b.textContent)).toEqual([
      'Each trait is read from the object’s DNA, below ·',
      'tap or hover one to find its gene',
    ]);
    // the dot held to the sentence's last character, a plain space after it the line's break
    expect(boxes[0].querySelector('[data-separator]')!.textContent).toBe('w ·');
    expect(boxes[1].querySelector('[data-hint]')).toHaveClass('text-text-dim');
    expect(container.textContent).toBe(
      'Each trait is read from the object’s DNA, below · tap or hover one to find its gene'
    );
  });

  it('draws the sentence alone, with no dot, where the page’s one hint stands elsewhere', () => {
    const { container } = render(
      <TapOrHoverHintProvider>
        <TapOrHoverHint what="a day" />
        <p data-later>
          <TapOrHoverHint
            what="one to find its gene"
            after="Each trait is read from the object’s DNA, below"
          />
        </p>
      </TapOrHoverHintProvider>
    );
    const later = container.querySelector('[data-later]')!;
    expect(later.textContent).toBe('Each trait is read from the object’s DNA, below');
    expect(later.querySelector('[data-separator]')).toBeNull();
    expect(later.querySelector('[data-hint-place]')).not.toBeNull();
  });

  // lane C6's fix round: the registry orders the hints by their place, so a hint after a sentence
  // keeps one place through a change of which hint is first (an earlier hint mounting late); the
  // first draft of `after` swapped its element and the registry found it out of the document
  it('keeps a hint’s place through a change of which hint is first, after a sentence too', () => {
    const Page = ({ early }: { early: boolean }) => (
      <TapOrHoverHintProvider>
        {early && <TapOrHoverHint what="a day" />}
        <p data-later>
          <TapOrHoverHint what="one to find its gene" after="Each trait is read from its DNA" />
        </p>
      </TapOrHoverHintProvider>
    );
    const { container, rerender } = render(<Page early={false} />);
    const later = () => container.querySelector('[data-later]')!;
    const place = later().querySelector('[data-hint-place]');
    expect(later().textContent).toBe(
      'Each trait is read from its DNA · tap or hover one to find its gene'
    );
    rerender(<Page early />);
    expect(later().textContent).toBe('Each trait is read from its DNA');
    expect(later().querySelector('[data-hint-place]')).toBe(place);
    rerender(<Page early={false} />);
    expect(later().textContent).toBe(
      'Each trait is read from its DNA · tap or hover one to find its gene'
    );
    expect(later().querySelector('[data-hint-place]')).toBe(place);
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
