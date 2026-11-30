import { describe, expect, it } from 'vitest';
import { renderHook } from '@testing-library/react';
import { usePointerPlace } from '@/hooks/usePointerPlace';

// Lane E6b, second commit: a browser gives a pointer's moves fractional coordinates and its click
// whole pixels (Chrome: a move at x 843.25, then the click at 843). A figure reads "which mark is
// under the pointer" with one function; this hook says at which place: a move at its own, a click
// at the place of the move it follows (where it stands within 1 px of it each way), else at its own.
describe('usePointerPlace', () => {
  const at = (clientX: number, clientY: number) => ({ clientX, clientY });

  it('reads a move at its own place', () => {
    const { result } = renderHook(() => usePointerPlace());
    expect(result.current.move(at(20.75, 10.5))).toEqual(at(20.75, 10.5));
  });

  it('reads a click at the place of the move it follows, within that move’s pixel', () => {
    const { result } = renderHook(() => usePointerPlace());
    result.current.move(at(20.75, 10.5));
    // the click's whole pixels are the move's, cut
    expect(result.current.click(at(20, 10))).toEqual(at(20.75, 10.5));
  });

  // READ-E6B P2: the rule is 1 px each way, not the pixel a cut lands in: a click rounded up (or
  // left of the move's pixel) is the same place, so the rule holds whichever way a browser makes
  // the click whole.
  it('reads a click less than 1 px from the move each way at the move’s place: ±0.9 px', () => {
    const { result } = renderHook(() => usePointerPlace());
    const moved = at(20.5, 10.5);
    for (const [dx, dy] of [
      [-0.9, 0],
      [0.9, 0],
      [0, -0.9],
      [0, 0.9],
      [-0.9, 0.9],
      [0.9, -0.9],
    ]) {
      result.current.move(moved);
      expect(result.current.click(at(moved.clientX + dx, moved.clientY + dy))).toEqual(moved);
    }
    // a click rounded up: the move at 843.75, its click at 844
    result.current.move(at(843.75, 10));
    expect(result.current.click(at(844, 10))).toEqual(at(843.75, 10));
  });

  it('reads a click 1.1 px from the move, across or down, at its own place', () => {
    const { result } = renderHook(() => usePointerPlace());
    const moved = at(20.5, 10.5);
    for (const [dx, dy] of [
      [-1.1, 0],
      [1.1, 0],
      [0, -1.1],
      [0, 1.1],
    ]) {
      result.current.move(moved);
      const click = at(moved.clientX + dx, moved.clientY + dy);
      expect(result.current.click(click)).toEqual(click);
    }
  });

  it('reads a click with no move before it at its own place (a tap, a synthetic click)', () => {
    const { result } = renderHook(() => usePointerPlace());
    expect(result.current.click(at(20, 10))).toEqual(at(20, 10));
  });

  it('reads a click away from the last move at its own place', () => {
    const { result } = renderHook(() => usePointerPlace());
    result.current.move(at(50.25, 10));
    expect(result.current.click(at(20, 10))).toEqual(at(20, 10));
    result.current.move(at(20.5, 10));
    // a pixel down is another place
    expect(result.current.click(at(20, 11))).toEqual(at(20, 11));
  });

  it('keeps the last move across renders', () => {
    const { result, rerender } = renderHook(() => usePointerPlace());
    result.current.move(at(5.5, 1.25));
    rerender();
    expect(result.current.click(at(5, 1))).toEqual(at(5.5, 1.25));
  });
});
