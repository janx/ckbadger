import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from '../utils/test-utils';
import { Header } from '@/components/layout/header';
import {
  BELOW_STICKY_HEADER,
  RAIL_TOP_MD,
  STICKY_HEADER_VAR,
  STICKY_RAIL,
  STICKY_RAIL_MD,
  railSeenWhole,
  stickyHeaderHeight,
} from '@/components/layout/sticky-header';

vi.mock('@/components/command-palette', () => ({ CommandPalette: () => null }));
vi.mock('@/components/search-bar', () => ({ SearchBar: () => <div>SearchBar</div> }));
vi.mock('@/components/stats-bar', () => ({
  VitalsStrip: () => <div data-testid="vitals-strip" />,
}));

function box(height: number): DOMRect {
  return {
    height,
    width: 0,
    top: 0,
    left: 0,
    right: 0,
    bottom: height,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  };
}

describe('sticky header height', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    document.documentElement.style.removeProperty(STICKY_HEADER_VAR);
  });

  it('is the wrapper (row + strip) where the wrapper sticks, else the header row alone', () => {
    const wrapper = document.createElement('div');
    const header = document.createElement('header');
    wrapper.appendChild(header);
    document.body.appendChild(wrapper);
    vi.spyOn(wrapper, 'getBoundingClientRect').mockReturnValue(box(110));
    vi.spyOn(header, 'getBoundingClientRect').mockReturnValue(box(52));

    // Below md: the wrapper is display: contents and only the row sticks.
    expect(stickyHeaderHeight(wrapper, header)).toBe(52);
    // md and up: the wrapper is the sticky block.
    wrapper.style.position = 'sticky';
    expect(stickyHeaderHeight(wrapper, header)).toBe(110);
    wrapper.remove();
  });

  it('is published by the header as a CSS variable, and cleared when it goes', () => {
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement
    ) {
      return box(this.tagName === 'HEADER' ? 52 : 0);
    });
    const { unmount } = render(<Header />);
    expect(document.documentElement.style.getPropertyValue(STICKY_HEADER_VAR)).toBe('52px');
    unmount();
    expect(document.documentElement.style.getPropertyValue(STICKY_HEADER_VAR)).toBe('');
  });

  it('is what every sticky offset below the header reads', () => {
    expect(BELOW_STICKY_HEADER).toBe(`top-[var(${STICKY_HEADER_VAR})]`);
  });
});

// Lane M, seventh round (READ-M6 M6-5): a rail stuck under the header in a window shorter than
// itself kept its foot under the status line for as long as it was stuck (the object page's picture
// at 1280 × 720: its last sentence, Omiga and Media dependencies; on a phone on its side its button).
// It sticks only where it is seen whole, from where it rests to the page's floor (the window less
// the body's bottom padding, the status line's room).
describe('a rail seen whole', () => {
  const height = Object.getOwnPropertyDescriptor(window, 'innerHeight')!;
  afterEach(() => {
    vi.restoreAllMocks();
    Object.defineProperty(window, 'innerHeight', height);
    document.body.style.removeProperty('padding-bottom');
  });
  const rail = (top: string, tall: number) => {
    const el = document.createElement('div');
    el.style.top = top;
    vi.spyOn(el, 'getBoundingClientRect').mockReturnValue(box(tall));
    return el;
  };
  const windowOf = (px: number) =>
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: px });

  it('is where it rests and its height reach no lower than the status line’s top', () => {
    document.body.style.paddingBottom = '26px';
    windowOf(900);
    // 125 + 575 = 700, under the floor 900 − 26 = 874
    expect(railSeenWhole(rail('125px', 575))).toBe(true);
    // exactly to the floor: seen whole
    expect(railSeenWhole(rail('125px', 749))).toBe(true);
    // a 720 px window: its foot 6 px under the status line's top
    windowOf(720);
    expect(railSeenWhole(rail('125px', 575))).toBe(false);
  });

  it('does not stick where it has no resting place', () => {
    document.body.style.paddingBottom = '26px';
    windowOf(900);
    // `top: auto`: below md, or before the header publishes its height
    expect(railSeenWhole(rail('auto', 10))).toBe(false);
  });

  it('is STICKY_RAIL’s one form from md up', () => {
    expect(STICKY_RAIL_MD).toBe(`md:sticky ${RAIL_TOP_MD}`);
    expect(STICKY_RAIL).toBe(`lg:sticky ${RAIL_TOP_MD.replace(/^md:/, 'lg:')}`);
  });
});
