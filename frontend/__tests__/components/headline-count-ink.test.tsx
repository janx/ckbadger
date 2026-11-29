import { render } from '@/__tests__/utils/test-utils';
import { ActivityRow } from '@/components/activity/activity-row';
import { liveDotbitRegistrations } from '@/__tests__/msw/fixtures/live-feed-rows';
import { GLOBALS_CSS } from '@/__tests__/utils/css-paint';

// Lane L3 fix round 4 (READ-L3-2 M4): the headline's count ("×3") stands inside the headline's
// link in the details' ink, written by hand, so on hover and keyboard focus the link's words
// turned celadon (app/globals.css, move 1c: `a:hover`, `a:focus-visible`) and the count kept its
// own ink, no longer read as part of the link it sits in. A part of a link in an ink of its own at
// rest is a `link-part`: under the pointer and the keyboard's focus it takes the link's ink. The
// address page's object headline (" · <collection>" in its own ink inside its link,
// components/address/address-history.tsx) does the same and is named, not changed.
describe('the headline’s count takes its link’s hover and focus ink (M4)', () => {
  it('marks the count a part of the headline’s link', () => {
    // a row of the global feed: its headline links the transaction
    const { container } = render(<ActivityRow activity={liveDotbitRegistrations} />);
    const count = container.querySelector('[data-role="headline-count"]') as HTMLElement;
    expect(count).not.toBeNull();
    expect(count.closest('a')).toBe(container.querySelector('a[data-role="headline"]'));
    expect(count).toHaveClass('link-part');
  });

  it('lets a link part take the link’s ink under the pointer and the keyboard’s focus', () => {
    const rule = GLOBALS_CSS.match(/((?:a:[a-z-]+ \.link-part,?\s*)+)\{([^}]*)\}/);
    expect(rule).not.toBeNull();
    const selectors = rule![1].split(',').map((s) => s.trim());
    expect(selectors.sort()).toEqual(['a:focus-visible .link-part', 'a:hover .link-part']);
    expect(rule![2]).toMatch(/(^|[;\s])color:\s*inherit;/);
  });
});
