import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from '../utils/test-utils';
import { Header } from '@/components/layout/header';
import resolveConfig from 'tailwindcss/resolveConfig';
import tailwindConfig from '@/tailwind.config';
import {
  BELOW_STICKY_HEADER,
  STICKY_HEADER_VAR,
  STICKY_RAIL,
  STICKY_RAIL_MD,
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

// Lane M, eighth round (READ-M7 M7-1): the object page's picture sticks as every rail of the site
// sticks, by a class alone, from md up in a window at least so tall (520 px). The
// seventh round's measured rule (a ResizeObserver on the column, a MutationObserver on <html>, a
// resize listener) switched sticky and static whenever the column's own height changed: opening
// "Media dependencies" in the stuck column at 1366 × 660 threw it about 640 px up, out of view.
describe('the picture’s rail from md up', () => {
  // `as unknown as`, kept: resolveConfig types the theme as the config's input, where a screen may
  // be a string, an object or a list; resolved, as it is here, Tailwind's screens are strings
  const screens = (
    resolveConfig(tailwindConfig).theme as unknown as { screens: Record<string, string> }
  ).screens;
  const media = /^\[@media\(min-width:(\d+px)\)_and_\(min-height:(\d+)px\)\]:sticky$/;

  it('sticks by a media condition in its class: Tailwind’s md, and a window at least so tall', () => {
    const [sticky, top, ...rest] = STICKY_RAIL_MD.split(' ');
    expect(rest).toEqual([]);
    const [, minWidth, minHeight] = sticky.match(media)!;
    expect(minWidth).toBe(screens.md);
    // a phone on its side (393 to 430 px tall) out, every laptop window (600 px and up) in
    expect(Number(minHeight)).toBeGreaterThan(430);
    expect(Number(minHeight)).toBeLessThan(600);
    // where it rests is STICKY_RAIL's place, with the md prefix
    expect(top).toBe(STICKY_RAIL.split(' ')[1].replace(/^lg:/, 'md:'));
  });
});
