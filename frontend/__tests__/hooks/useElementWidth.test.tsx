import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen } from '@testing-library/react';
import { useElementWidth } from '@/hooks/useElementWidth';

function Probe({ minimum = 1, figure }: { minimum?: number; figure?: string }) {
  const [ref, width] = useElementWidth<HTMLDivElement>(minimum, figure);
  return (
    <div ref={ref} data-testid="probe">
      {width === null ? 'unmeasured' : `w=${width}`}
    </div>
  );
}

describe('useElementWidth', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('reads the width before paint and follows resizes', () => {
    let report: ((w: number) => void) | null = null;
    const disconnect = vi.fn();
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(cb: ResizeObserverCallback) {
          report = (w) =>
            cb(
              [{ contentRect: { width: w } } as ResizeObserverEntry],
              this as unknown as ResizeObserver
            );
        }
        observe() {}
        disconnect = disconnect;
      }
    );
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 300,
    } as DOMRect);

    const { unmount } = render(<Probe />);
    expect(screen.getByTestId('probe')).toHaveTextContent('w=300');

    act(() => report?.(412));
    expect(screen.getByTestId('probe')).toHaveTextContent('w=412');

    unmount();
    expect(disconnect).toHaveBeenCalled();
  });

  it('stays unmeasured while the element has no width', () => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe() {}
        disconnect() {}
      }
    );
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 0,
    } as DOMRect);
    render(<Probe />);
    expect(screen.getByTestId('probe')).toHaveTextContent('unmeasured');
  });

  // Polish 2026-11-26, lane J: a full-page capture lays the page out in a 1 px viewport for a frame,
  // and the network map's box read 12 px there: its name, measured for 12 px, threw, and the route's
  // error page took the page. A box under the caller's minimum is no room to draw yet.
  it('reads a box under the caller’s minimum as no room yet, and draws once it has room', () => {
    let report: ((w: number) => void) | null = null;
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(cb: ResizeObserverCallback) {
          report = (w) =>
            cb(
              [{ contentRect: { width: w } } as ResizeObserverEntry],
              this as unknown as ResizeObserver
            );
        }
        observe() {}
        disconnect() {}
      }
    );
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 12,
    } as DOMRect);
    render(<Probe minimum={74} figure="the probe" />);
    expect(screen.getByTestId('probe')).toHaveTextContent('unmeasured');
    act(() => report?.(640));
    expect(screen.getByTestId('probe')).toHaveTextContent('w=640');
    // a frame of no room keeps the width it had; room again follows
    act(() => report?.(12));
    expect(screen.getByTestId('probe')).toHaveTextContent('w=640');
    act(() => report?.(500));
    expect(screen.getByTestId('probe')).toHaveTextContent('w=500');
  });

  it('refuses a minimum that is no box', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() => render(<Probe minimum={0} />)).toThrow(/a minimum of 0 px is no box/);
  });

  // Fix round, G10: a visible box that stays under its figure's floor is a layout bug, and it is
  // said once, with the figure's name and its floor, after it has stood so for a second; a frame of
  // it (a full-page capture's) and a hidden box (width 0: a closed tab) are not.
  describe('a box that stays under its figure’s floor', () => {
    const stub = (start: number) => {
      let report: ((w: number) => void) | null = null;
      vi.stubGlobal(
        'ResizeObserver',
        class {
          constructor(cb: ResizeObserverCallback) {
            report = (w) =>
              cb(
                [{ contentRect: { width: w } } as ResizeObserverEntry],
                this as unknown as ResizeObserver
              );
          }
          observe() {}
          disconnect() {}
        }
      );
      vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
        width: start,
      } as DOMRect);
      return (w: number) => act(() => report?.(w));
    };

    it('is said once, naming the figure and its floor, after it has stood a second', () => {
      vi.useFakeTimers();
      try {
        const error = vi.spyOn(console, 'error').mockImplementation(() => {});
        stub(40);
        render(<Probe minimum={160} figure="Hash rate" />);
        act(() => vi.advanceTimersByTime(999));
        expect(error).not.toHaveBeenCalled();
        act(() => vi.advanceTimersByTime(2));
        expect(error).toHaveBeenCalledTimes(1);
        expect(String(error.mock.calls[0][0])).toMatch(
          /Hash rate: its box has stood 40 px wide for a second, under the 160 px it draws in/
        );
        act(() => vi.advanceTimersByTime(5000));
        expect(error).toHaveBeenCalledTimes(1);
      } finally {
        vi.useRealTimers();
      }
    });

    it('is not said of a frame under the floor, nor of a hidden box', () => {
      vi.useFakeTimers();
      try {
        const error = vi.spyOn(console, 'error').mockImplementation(() => {});
        const resize = stub(880);
        render(<Probe minimum={160} figure="Hash rate" />);
        resize(12);
        act(() => vi.advanceTimersByTime(300));
        resize(880);
        act(() => vi.advanceTimersByTime(2000));
        resize(0);
        act(() => vi.advanceTimersByTime(2000));
        expect(error).not.toHaveBeenCalled();
      } finally {
        vi.useRealTimers();
      }
    });

    it('needs the figure’s name for a floor above a pixel', () => {
      vi.spyOn(console, 'error').mockImplementation(() => {});
      expect(() => render(<Probe minimum={160} />)).toThrow(/names its figure/);
    });
  });
});
