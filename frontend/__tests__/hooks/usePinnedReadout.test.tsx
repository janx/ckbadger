import { describe, expect, it } from 'vitest';
import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { usePinnedReadout } from '@/hooks/usePinnedReadout';

describe('usePinnedReadout (R6: tap to pin, tap again or Escape to clear)', () => {
  it('shows the hovered target while hovered and nothing after', () => {
    const { result } = renderHook(() => usePinnedReadout<string>());
    expect(result.current.active).toBeNull();
    act(() => result.current.hover('a'));
    expect(result.current.active).toBe('a');
    expect(result.current.pinned).toBeNull();
    act(() => result.current.hover(null));
    expect(result.current.active).toBeNull();
  });

  it('pins a tapped target, keeps it after the pointer leaves, and a second tap clears it', () => {
    const { result } = renderHook(() => usePinnedReadout<string>());
    // a tap on a touch screen: an emulated mouseenter, then the click
    act(() => result.current.hover('a'));
    act(() => result.current.toggle('a'));
    expect(result.current.pinned).toBe('a');
    act(() => result.current.hover(null));
    expect(result.current.active).toBe('a');
    // the second tap: the emulated hover is still on it, yet the readout clears
    act(() => result.current.hover('a'));
    act(() => result.current.toggle('a'));
    expect(result.current.pinned).toBeNull();
    expect(result.current.active).toBeNull();
  });

  it('moves the pin to another target, and a hover shows over a pin', () => {
    const { result } = renderHook(() => usePinnedReadout<string>());
    act(() => result.current.toggle('a'));
    act(() => result.current.toggle('b'));
    expect(result.current.pinned).toBe('b');
    act(() => result.current.hover('c'));
    expect(result.current.active).toBe('c');
    act(() => result.current.hover(null));
    expect(result.current.active).toBe('b');
  });

  it('compares targets by key, so a fresh object for the same target unpins it', () => {
    const { result } = renderHook(() =>
      usePinnedReadout<{ kind: string; id: string }>((t) => `${t.kind}:${t.id}`)
    );
    act(() => result.current.toggle({ kind: 'node', id: 'x' }));
    expect(result.current.pinned).toEqual({ kind: 'node', id: 'x' });
    act(() => result.current.toggle({ kind: 'node', id: 'x' }));
    expect(result.current.pinned).toBeNull();
  });

  it('clears the pin on Escape', () => {
    const { result } = renderHook(() => usePinnedReadout<string>());
    act(() => result.current.toggle('a'));
    act(() => {
      fireEvent.keyDown(window, { key: 'Escape' });
    });
    expect(result.current.pinned).toBeNull();
    expect(result.current.active).toBeNull();
  });

  it('keeps a sticky hover after the pointer leaves while nothing is pinned, and the pin after', () => {
    function Probe() {
      const readout = usePinnedReadout<string>(String, { sticky: true });
      return (
        <div>
          <span {...readout.bind('a')} aria-label="target a" />
          <span {...readout.bind('b')} aria-label="target b" />
          <output data-testid="out">
            {readout.active ?? 'none'}|{readout.pinned ?? 'none'}
          </output>
        </div>
      );
    }
    render(<Probe />);
    const a = screen.getByRole('button', { name: 'target a' });
    const b = screen.getByRole('button', { name: 'target b' });
    const out = screen.getByTestId('out');
    // nothing pinned: the last hovered target stays, as a figure with links in its panel needs
    fireEvent.mouseEnter(a);
    fireEvent.mouseLeave(a);
    expect(out).toHaveTextContent('a|none');
    fireEvent.focus(b);
    fireEvent.blur(b);
    expect(out).toHaveTextContent('b|none');
    // with a pin, leaving another target shows the pin again
    fireEvent.click(a);
    fireEvent.mouseEnter(b);
    expect(out).toHaveTextContent('b|a');
    fireEvent.mouseLeave(b);
    expect(out).toHaveTextContent('a|a');
    // the second tap on the pin clears both
    fireEvent.click(a);
    expect(out).toHaveTextContent('none|none');
  });

  // Lane E6b (found by lane E6 on the hardforks lanes, main's fault): a keyboard focus showed its
  // target, and a tap on another target that came through a figure's band (no pointer moved over
  // it, as a touch screen taps) pinned the other one while the readout kept reading the focused
  // one, until the next tap. On a sticky readout the blur the tap makes keeps the hover too. A tap
  // is the latest act: what it pins is what the readout reads.
  it('reads the tapped target, not one a keyboard focus showed before it', () => {
    const { result } = renderHook(() => usePinnedReadout<string>());
    act(() => result.current.hover('a'));
    act(() => result.current.toggle('b'));
    expect(result.current.pinned).toBe('b');
    expect(result.current.active).toBe('b');
    expect(result.current.showingPin).toBe(true);
  });

  it.each([false, true])(
    'reads a tap on a figure’s band after a keyboard focus on another target (sticky: %s)',
    (sticky) => {
      function Probe() {
        const readout = usePinnedReadout<string>(String, { sticky });
        return (
          <div>
            <span {...readout.bind('a')} aria-label="target a" />
            {/* a figure's band: it reads the target under the pointer itself (here b) */}
            <div data-testid="band" onClick={() => readout.toggle('b')} />
            <output data-testid="out">
              {readout.active ?? 'none'}|{readout.pinned ?? 'none'}|
              {readout.showingPin ? 'pin' : 'no pin'}
            </output>
          </div>
        );
      }
      render(<Probe />);
      const out = screen.getByTestId('out');
      fireEvent.focus(screen.getByRole('button', { name: 'target a' }));
      expect(out).toHaveTextContent('a|none|no pin');
      // a tap on the band, as a browser delivers it: the focus leaves a, then the band's click
      fireEvent.blur(screen.getByRole('button', { name: 'target a' }));
      fireEvent.click(screen.getByTestId('band'));
      expect(out).toHaveTextContent('b|b|pin');
      // a second tap on it clears it, as before
      fireEvent.click(screen.getByTestId('band'));
      expect(out).toHaveTextContent('none|none|no pin');
    }
  );

  it('binds a target: hover, focus, click and Enter all drive the readout', () => {
    function Probe() {
      const readout = usePinnedReadout<string>();
      return (
        <div>
          <span {...readout.bind('a')} aria-label="target a" />
          <output data-testid="out">
            {readout.active ?? 'none'}|{readout.pinned ?? 'none'}
          </output>
        </div>
      );
    }
    render(<Probe />);
    const target = screen.getByRole('button', { name: 'target a' });
    const out = screen.getByTestId('out');
    expect(target).toHaveAttribute('tabindex', '0');
    expect(target).toHaveAttribute('aria-pressed', 'false');
    fireEvent.mouseEnter(target);
    expect(out).toHaveTextContent('a|none');
    fireEvent.click(target);
    expect(out).toHaveTextContent('a|a');
    expect(target).toHaveAttribute('aria-pressed', 'true');
    fireEvent.mouseLeave(target);
    expect(out).toHaveTextContent('a|a');
    fireEvent.keyDown(target, { key: 'Enter' });
    expect(out).toHaveTextContent('none|none');
    fireEvent.focus(target);
    expect(out).toHaveTextContent('a|none');
    fireEvent.keyDown(target, { key: ' ' });
    expect(out).toHaveTextContent('a|a');
    fireEvent.blur(target);
    expect(out).toHaveTextContent('a|a');
  });
});
