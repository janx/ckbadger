import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen } from '@testing-library/react';
import { useElementWidth } from '@/hooks/useElementWidth';

function Probe({ minimum = 1 }: { minimum?: number }) {
  const [ref, width] = useElementWidth<HTMLDivElement>(minimum);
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
    render(<Probe minimum={74} />);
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
});
