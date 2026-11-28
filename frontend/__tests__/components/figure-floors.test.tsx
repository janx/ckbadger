import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, render } from '../utils/test-utils';
import { FiberNetworkPicture, useFiberGraphPin } from '@/components/fiber/fiber-network-graph';
import { ForkTree } from '@/components/forks/fork-tree';
import { forkTreeLayout, forkTreeMinimum, forkTreeModel } from '@/lib/fork-tree';
import { fiberGraphData, fiberGraphLayout, fiberGraphMinimum } from '@/lib/fiber-network-model';
import type { FiberNetwork, ReorgDetail } from '@/lib/api';
import network from '../fixtures/fiber-network.json';
import multi from '@/__tests__/fixtures/fork-api-producer/fork-multi-uncle-detail.json';

/**
 * Polish 2026-11-26, fix round G5: the Fiber graph and the fork tree throw on a width their layout
 * cannot hold, and were handed any width from 1 px (`useElementWidth(1)`): a full-page capture's
 * 1 px frame, which took the network map down, would take them down too. Each states its floor, as
 * the gels do; a box under it is no room to draw yet, and the layouts still refuse it.
 */

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** A box measured `start` px wide that a later frame makes `next` px wide. */
function stubBox(start: number): { grow: (next: number) => void } {
  const observers: ResizeObserverCallback[] = [];
  let width = start;
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(private readonly cb: ResizeObserverCallback) {
        observers.push(cb);
      }
      observe() {
        this.cb(
          [{ contentRect: { width } } as ResizeObserverEntry],
          this as unknown as ResizeObserver
        );
      }
      unobserve() {}
      disconnect() {}
    }
  );
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
    () => ({ width, height: 0, top: 0, left: 0, right: width, bottom: 0, x: 0, y: 0 }) as DOMRect
  );
  return {
    grow: (next) => {
      width = next;
      act(() => {
        for (const cb of observers)
          cb([{ contentRect: { width } } as ResizeObserverEntry], {} as ResizeObserver);
      });
    },
  };
}

function Fiber() {
  const pin = useFiberGraphPin();
  return <FiberNetworkPicture network={network as unknown as FiberNetwork} pin={pin} />;
}

describe('the Fiber graph’s floor', () => {
  const data = fiberGraphData(network as unknown as FiberNetwork);

  // re-pinned (polish 2026-11-26, 3.8): a party's label is its short form at the size the page
  // writes it in, so the floor is measured at each size
  it.each(['row', 'tight'] as const)(
    'is the widest party’s footprint at the %s size: the layout holds at it and refuses a pixel under it',
    (size) => {
      const floor = fiberGraphMinimum(data, size);
      expect(() => fiberGraphLayout(data, Math.ceil(floor), size)).not.toThrow();
      expect(() => fiberGraphLayout(data, Math.ceil(floor) - 1, size)).toThrow(
        /cannot hold its biggest/
      );
    }
  );

  it('in a 12 px box draws nothing and throws nothing, and draws once the box is wide', () => {
    const box = stubBox(12);
    const { container } = render(<Fiber />);
    expect(container.querySelector('svg[data-fiber-graph]')).toBeNull();
    box.grow(880);
    expect(container.querySelector('svg[data-fiber-graph]')).not.toBeNull();
  });
});

describe('the fork tree’s floor', () => {
  const model = forkTreeModel(multi as unknown as ReorgDetail);

  // re-pinned (lane K, 4.4): the words beside the lanes are a block's name whole and its time, as
  // wide (86.4 px each at 12 px), and the refusal says both
  it('is its lanes and a block’s name or time: the layout holds at it and refuses a pixel under it', () => {
    const floor = forkTreeMinimum(model);
    expect(() => forkTreeLayout(model, Math.ceil(floor))).not.toThrow();
    expect(() => forkTreeLayout(model, Math.ceil(floor) - 1)).toThrow(
      /less than a block's name or time/
    );
  });

  it('in a 12 px box draws nothing and throws nothing, and draws once the box is wide', () => {
    const box = stubBox(12);
    const { container } = render(<ForkTree model={model} />);
    expect(container.querySelector('svg[data-fork-tree]')).toBeNull();
    box.grow(1248);
    expect(container.querySelector('svg[data-fork-tree]')).not.toBeNull();
  });
});
