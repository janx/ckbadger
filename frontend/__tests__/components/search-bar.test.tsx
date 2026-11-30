import { readFileSync } from 'node:fs';
import { renderPaused } from '@/__tests__/utils/paused-read';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor, within } from '../utils/test-utils';
import { stubViewportFromMd } from '@/__tests__/utils/viewport';
import { api, type SearchFact, type SearchResult } from '@/lib/api';

/** U-01 / R2 (the boards' header, lib.js `header()`): lowercase, no dots. */
const SHARED_PLACEHOLDER = 'search block / tx / address / cell';
/** The placeholder of a field whose text box cannot hold the long one: 6 characters, 46.8 px. */
const PHONE_PLACEHOLDER = 'search';

/**
 * Lays the field out as a browser would (jsdom lays nothing out): every input `width` px wide
 * (its border box) with the compact field's insets, 1 px borders, 28 px of left padding (the prompt
 * square's) and `right` px of right padding (36 with the `/` key's room, from md; 12 without), so
 * its text box is width − 30 − right. The field reads it before paint; `resize` sets a new width
 * and has the ResizeObserver report it, as a browser does on a resize.
 */
function layOutField(width: number, right = 36) {
  let border = width;
  let report: () => void = () => {
    throw new Error('layOutField: no ResizeObserver was made');
  };
  class ResizeObserverStub {
    constructor(cb: ResizeObserverCallback) {
      report = () => cb([], this as unknown as ResizeObserver);
    }
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal('ResizeObserver', ResizeObserverStub);
  const rect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement
  ) {
    return this instanceof HTMLInputElement ? ({ width: border } as DOMRect) : rect.call(this);
  });
  const style = window.getComputedStyle.bind(window);
  vi.spyOn(window, 'getComputedStyle').mockImplementation((el, pseudo) =>
    el instanceof HTMLInputElement
      ? ({
          display: 'block',
          visibility: 'visible',
          borderLeftWidth: '1px',
          borderRightWidth: '1px',
          paddingLeft: '28px',
          paddingRight: `${right}px`,
        } as unknown as CSSStyleDeclaration)
      : style(el, pseudo)
  );
  return {
    resize(next: number) {
      border = next;
      act(() => report());
    },
  };
}

/** A desktop header's field: 460.8 px at 1280 (36vw), a 394.8 px text box. */
const DESKTOP_FIELD_PX = 460.8;

const pushMock = vi.hoisted(() => vi.fn());

vi.mock('@/src/navigation', () => ({
  useRouter: () => ({
    push: pushMock,
    replace: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    refresh: vi.fn(),
    prefetch: vi.fn(),
  }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => '/',
  useParams: () => ({}),
}));

vi.mock('@/lib/api', () => ({
  api: {
    search: vi.fn(),
  },
}));

import { PAGE_RESULT_LIMIT, SEARCH_EMPTY_LINE, SearchBar } from '@/components/search-bar';
import { WELL_MATERIAL } from '@/components/ui/text-field';

describe('SearchBar', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  beforeEach(() => {
    vi.clearAllMocks();
    pushMock.mockReset();
    // the placeholder follows the measured field: unless a test says otherwise, a desktop one
    layOutField(DESKTOP_FIELD_PX);
    vi.mocked(api.search).mockResolvedValue({
      query: '12',
      results: [
        { resultType: 'block', id: '12', label: 'Block #12', url: '/blocks/12' },
        {
          resultType: 'transaction',
          id: '0xabc',
          label: 'Transaction 0xabc',
          url: '/tx/0xabc',
        },
        { resultType: 'address', id: 'ckb1xyz', label: 'Address ckb1xyz', url: '/address/ckb1xyz' },
        { resultType: 'cell', id: '0xdef-0', label: 'Cell 0xdef:0', url: '/cell/0xdef-0' },
      ],
    });
  });

  it('uses the same placeholder copy across variants', () => {
    const { rerender } = render(<SearchBar />);

    expect(screen.getByPlaceholderText(SHARED_PLACEHOLDER)).toBeInTheDocument();

    rerender(<SearchBar variant="compact" />);
    expect(screen.getByPlaceholderText(SHARED_PLACEHOLDER)).toBeInTheDocument();

    rerender(<SearchBar variant="home" />);
    expect(screen.getByPlaceholderText(SHARED_PLACEHOLDER)).toBeInTheDocument();
  });

  // PA-04 (UI review 2026-11-14): below md the header's field is what the row leaves, 180 px at
  // 360 (326 px of content less the 90 px wordmark, the 40 px menu button and two 8 px gaps), and
  // the full placeholder (38 characters at 13 px, 296.4 px) was cut mid-word at a different place
  // on every page. The phone's 180 px field (a 138 px text box) carries the short placeholder,
  // and no "/" key is drawn: a touch layout has no keyboard to hint at, so the text keeps the room
  // the key took.
  it('gives the phone field a short placeholder and no "/" key below md (PA-04)', () => {
    vi.restoreAllMocks();
    layOutField(180, 12);
    const { unmount } = render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(PHONE_PLACEHOLDER);
    expect(screen.queryByPlaceholderText(SHARED_PLACEHOLDER)).toBeNull();
    // the key's 36 px of right padding only where the key is drawn
    expect(input).toHaveClass('pr-3', 'md:pr-9');
    expect(input).not.toHaveClass('pr-9');
    const hints = screen.getByTestId('search-shortcut-hints');
    expect(hints).toHaveClass('hidden', 'md:flex');
    expect(hints).not.toHaveClass('flex');
    // the block cursor's track ends where the text does
    fireEvent.focus(input);
    expect(screen.getByTestId('search-cursor-track')).toHaveClass('right-3', 'md:right-9');
    unmount();
    // the home field's keys follow the same breakpoint
    render(<SearchBar variant="home" />);
    expect(screen.getByPlaceholderText(PHONE_PLACEHOLDER)).toBeInTheDocument();
    expect(screen.getByTestId('search-shortcut-hints')).toHaveClass('hidden', 'md:flex');
    expect(screen.getByTestId('search-shortcut-hints')).not.toHaveClass('sm:flex');
  });

  // U-01 (UI review 2026-11-14), R2: the boards' field (lib.js `.search .sq`) prompts with a 7 px
  // square in the cinnabar mark, the wordmark's and the headings' square one pixel smaller; the
  // build drew a celadon ">". The square is decoration (aria-hidden, no text), centred on the
  // field's height, and the typed text starts after it at the board's 9 px gap: the square's left
  // (12 px, 16 px in the home field) + 7 + 9 = 28 px (pl-7), 32 px (pl-8), the cursor track too.
  it('prompts with the 7 px cinnabar square, the typed text 9 px after it (U-01)', () => {
    const css = readFileSync(resolve(__dirname, '../../app/globals.css'), 'utf-8');
    const rule = css.match(/\.search-square\s*\{([^}]*)\}/);
    expect(rule, '.search-square in globals.css').not.toBeNull();
    expect(rule![1]).toContain('width: 7px;');
    expect(rule![1]).toContain('height: 7px;');
    expect(rule![1]).toContain('background: var(--c-mark);');
    expect(rule![1]).not.toMatch(/border-radius|box-shadow/);
    for (const [variant, left, inset] of [
      ['compact', 'left-3', 'pl-7'],
      ['default', 'left-3', 'pl-7'],
      ['home', 'left-4', 'pl-8'],
    ] as const) {
      const { unmount } = render(<SearchBar variant={variant} />);
      const prompt = screen.getByTestId('search-prompt');
      expect(prompt, variant).toHaveAttribute('aria-hidden', 'true');
      expect(prompt, variant).toBeEmptyDOMElement();
      expect(prompt, variant).not.toHaveTextContent('>');
      expect(prompt, variant).not.toHaveClass('text-jade');
      expect(prompt, variant).toHaveClass(
        'search-square',
        'absolute',
        left,
        'top-1/2',
        '-translate-y-1/2'
      );
      const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
      expect(input, variant).toHaveClass(inset);
      fireEvent.focus(input);
      expect(screen.getByTestId('search-cursor-track'), variant).toHaveClass(
        inset.replace('pl-', 'left-')
      );
      unmount();
    }
  });

  it('keeps the full placeholder in a desktop field, and the "/" key from md up (PA-04)', () => {
    render(<SearchBar variant="compact" />);
    expect(screen.getByPlaceholderText(SHARED_PLACEHOLDER)).toBeInTheDocument();
    expect(screen.getByTestId('search-shortcut-key-slash')).toHaveTextContent('/');
    expect(screen.getByTestId('search-shortcut-hints')).toHaveClass('hidden', 'md:flex');
  });

  // Follow-up to PA-04 (RESPONSIVE_LAYOUT principle 4, "the measured width decides, not the
  // breakpoint"): from md the long placeholder was drawn at every width, and the header's field
  // holds about 105 px of text at 768–1023 (and less than the placeholder at 1024 beside the
  // network switcher), so it was cut mid-word there. The field measures its text box (the input's
  // content box, inside its borders and paddings) before paint and keeps it current, and draws the
  // long placeholder only when the box holds all of it: 34 characters at 14 px (the body step since
  // readability R4, re-pinned from 13 px and 265.2), 0.6 em each, 285.6 px; in the header's field
  // from md (1 + 28 + 36 + 1 px of insets) that is 351.6 px wide.
  describe('chooses its placeholder by the measured text box, not a breakpoint', () => {
    it('draws the short one just under 285.6 px of text box and the long one just over', () => {
      vi.restoreAllMocks();
      layOutField(351); // a 285 px text box
      const { unmount } = render(<SearchBar variant="compact" />);
      expect(screen.getByPlaceholderText(PHONE_PLACEHOLDER)).toBeInTheDocument();
      unmount();
      vi.restoreAllMocks();
      layOutField(352); // 286 px
      render(<SearchBar variant="compact" />);
      expect(screen.getByPlaceholderText(SHARED_PLACEHOLDER)).toBeInTheDocument();
    });

    it('draws the short one in a narrow field at an md-wide viewport', () => {
      vi.restoreAllMocks();
      stubViewportFromMd(true);
      layOutField(169); // the field at 768–1023: 736 px of row less 567 px of the rest
      render(<SearchBar variant="compact" />);
      expect(screen.getByPlaceholderText(PHONE_PLACEHOLDER)).toBeInTheDocument();
      expect(screen.queryByPlaceholderText(SHARED_PLACEHOLDER)).toBeNull();
    });

    it('draws the long one in a wide field below md', () => {
      vi.restoreAllMocks();
      stubViewportFromMd(false);
      layOutField(400, 12);
      render(<SearchBar variant="compact" />);
      expect(screen.getByPlaceholderText(SHARED_PLACEHOLDER)).toBeInTheDocument();
    });

    it('draws the short one until the field is laid out, so a narrow field never shows the long one', () => {
      vi.restoreAllMocks();
      render(<SearchBar variant="compact" />);
      expect(screen.getByPlaceholderText(PHONE_PLACEHOLDER)).toBeInTheDocument();
    });

    it('follows the field when it is resized', () => {
      vi.restoreAllMocks();
      const field = layOutField(DESKTOP_FIELD_PX);
      render(<SearchBar variant="compact" />);
      expect(screen.getByPlaceholderText(SHARED_PLACEHOLDER)).toBeInTheDocument();
      field.resize(281); // 1024 beside the network switcher: a 215 px text box
      expect(screen.getByPlaceholderText(PHONE_PLACEHOLDER)).toBeInTheDocument();
      field.resize(368.6); // 1024 with one network: 302.6 px
      expect(screen.getByPlaceholderText(SHARED_PLACEHOLDER)).toBeInTheDocument();
    });
  });

  it('renders shortcut hints in home variant', () => {
    render(<SearchBar variant="home" />);
    expect(screen.getByTestId('search-shortcut-hints')).toBeInTheDocument();
    expect(screen.getByTestId('search-shortcut-key-slash')).toHaveTextContent('/');
    expect(screen.getByTestId('search-shortcut-key-question')).toHaveTextContent('?');
    expect(screen.queryByRole('button', { name: 'Search' })).not.toBeInTheDocument();
  });

  // Visual finish V9 follow-up (one focus ring per control): every variant of the field designs
  // its own focus — the jade-tinted border with its soft ring (compact / default), the jade border
  // and 2 px ring (home) — so it opts out of the global jade outline.
  it('draws one focus line in every variant: its own jade border and ring, no global outline', () => {
    const own = {
      compact: [
        'focus:border-jade/50',
        'focus:shadow-[0_0_0_1px_rgb(var(--rgb-jade)/0.12),0_0_12px_rgb(var(--rgb-jade)/calc(0.1*var(--m-glow)))]',
      ],
      default: [
        'focus:border-jade/50',
        'focus:shadow-[0_0_0_1px_rgb(var(--rgb-jade)/0.12),0_0_12px_rgb(var(--rgb-jade)/calc(0.1*var(--m-glow)))]',
      ],
      home: ['focus:border-jade', 'focus:ring-2', 'focus:ring-jade/25'],
    } as const;
    for (const variant of ['compact', 'default', 'home'] as const) {
      const { unmount } = render(<SearchBar variant={variant} />);
      const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
      expect(input).toHaveClass('focus-visible:outline-none', ...own[variant]);
      expect(input).not.toHaveClass('outline-none', 'focus:outline-none');
      unmount();
    }
  });

  // Lane C2 (topics): the controls board's field is the header search field's well, and the text
  // field and the select draw it from one constant; the header's field is a combobox of its own
  // (its cursor, its list), not a TextField, so it reads the same material and keeps its own box,
  // focus look and behaviour. The home field keeps its approved jade border and glow, no well.
  it('stands in the well of every field: the one material, the text field’s and the select’s', () => {
    for (const variant of ['compact', 'default'] as const) {
      const { unmount } = render(<SearchBar variant={variant} />);
      const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
      expect(input, variant).toHaveClass(...WELL_MATERIAL.split(' '));
      expect(input, variant).not.toHaveClass('well');
      unmount();
    }
  });

  // TX-03 (Main.dc.html header): the compact search is a 36 px rounded field with one "/" key,
  // and the typed text is the input's own (no simulated command line). Review 2026-11-03, item 5,
  // move 4 ("the terminal speaks") gives the field its prompt back by design: a jade ">" before
  // the text, and — only while focused — a block cursor after the typed text with a jade-tinted
  // border; the earlier "no prompt, no caret" reading of TX-03 is superseded by that approval.
  it('draws the compact search as a prompt: ">", the typed text itself, a block cursor on focus and one "/" key', () => {
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    // material pass v2 (move 2): the field is a well (dark inset glass; square, ruling R1).
    // Re-pinned on purpose (lane C2 topics): the well of every field, WELL_MATERIAL, its frame the
    // controls board's line (border-base-border; it was the generic `.well`, whose frame is the
    // subtler base-border-subtle), never the surface's fill
    expect(input).toHaveClass(...WELL_MATERIAL.split(' '), 'h-9');
    expect(input).not.toHaveClass('well', 'bg-base-surface');
    expect(input).toHaveClass(
      // the jade-tinted focus border and its soft ring
      'focus:border-jade/50',
      'focus:shadow-[0_0_0_1px_rgb(var(--rgb-jade)/0.12),0_0_12px_rgb(var(--rgb-jade)/calc(0.1*var(--m-glow)))]'
    );
    expect(input).not.toHaveClass('text-transparent');
    // the prompt is decoration, before the text (the field's padding makes room for it); since
    // U-01 it is the cinnabar square, not a celadon ">"
    const prompt = screen.getByTestId('search-prompt');
    expect(prompt).toBeEmptyDOMElement();
    expect(prompt).toHaveAttribute('aria-hidden', 'true');
    expect(prompt).toHaveClass('search-square', 'pointer-events-none');
    expect(input).toHaveClass('pl-7');
    // no cursor while the field is idle, and the native caret is the browser's
    expect(screen.queryByTestId('search-cursor')).toBeNull();
    expect(input).not.toHaveClass('caret-transparent');
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '0xabc123' } });
    expect(input).toHaveValue('0xabc123');
    // focused: the block cursor stands after the typed text, in place of the native caret
    const cursor = screen.getByTestId('search-cursor');
    expect(cursor).toHaveClass('cursor');
    expect(input).toHaveClass('caret-transparent');
    const track = screen.getByTestId('search-cursor-track');
    expect(track).toHaveAttribute('aria-hidden', 'true');
    expect(track.firstElementChild).toHaveClass('invisible');
    expect(track.firstElementChild).toHaveTextContent('0xabc123');
    expect(track.lastElementChild).toBe(cursor);
    // the cursor follows the caret: with the caret after "0xab" the mirror holds "0xab"
    (input as HTMLInputElement).setSelectionRange(4, 4);
    fireEvent.select(input);
    expect(track.firstElementChild).toHaveTextContent(/^0xab$/);
    // the "/" key stays; the "?" key lives in the footer
    expect(screen.getByTestId('search-shortcut-key-slash')).toHaveTextContent('/');
    expect(screen.queryByTestId('search-shortcut-key-question')).toBeNull();
    // blurred: the cursor goes, the native caret comes back
    fireEvent.blur(input);
    expect(screen.queryByTestId('search-cursor')).toBeNull();
    expect(input).not.toHaveClass('caret-transparent');
  });

  it('gives the default and home fields the same prompt and cursor (move 4)', () => {
    const { rerender } = render(<SearchBar />);
    expect(screen.getByTestId('search-prompt')).toHaveClass('search-square');
    let input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    expect(input).toHaveClass('pl-7', 'focus:border-jade/50');
    fireEvent.focus(input);
    expect(screen.getByTestId('search-cursor')).toHaveClass('cursor');
    rerender(<SearchBar variant="home" />);
    expect(screen.getByTestId('search-prompt')).toHaveClass('search-square');
    input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    expect(input).toHaveClass('pl-8');
    fireEvent.focus(input);
    expect(screen.getByTestId('search-cursor')).toHaveClass('cursor');
  });

  // Visual finish V11: the compact results' well, selected row and hover are named inks
  // (SEARCH_RESULT_COLORS), the hover through a CSS variable its class reads; no bracket hex.
  it('draws the compact results in their own well, the selected row lit, the hover through a variable', async () => {
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '12' } });
    const dropdown = await screen.findByTestId('search-results-dropdown');
    await waitFor(() => expect(screen.getByText('Block #12')).toBeInTheDocument());
    expect(dropdown).toHaveStyle({ backgroundColor: 'var(--c-search-panel)' });
    const row = (label: string) => screen.getByText(label).closest('button') as HTMLElement;
    expect(row('Block #12')).toHaveClass('text-text', 'hover:bg-[color:var(--row-hover)]');
    expect(row('Block #12').style.getPropertyValue('--row-hover')).toBe('var(--c-search-hover)');
    expect(row('Block #12').style.backgroundColor).toBe('');
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    expect(row('Block #12')).toHaveClass('text-jade');
    expect(row('Block #12')).toHaveStyle({ backgroundColor: 'var(--c-search-selected)' });
    expect(row('Transaction 0xabc').style.getPropertyValue('--row-hover')).toBe(
      'var(--c-search-hover)'
    );
    expect(dropdown.outerHTML).not.toMatch(/(text|bg|border)-\[#/);
  });

  it('keeps the default results on theme classes, with no inline colour', async () => {
    render(<SearchBar />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '12' } });
    const dropdown = await screen.findByTestId('search-results-dropdown');
    await waitFor(() => expect(screen.getByText('Block #12')).toBeInTheDocument());
    expect(dropdown).toHaveClass('bg-base-surface');
    expect(dropdown.getAttribute('style')).toBeNull();
    expect(
      (screen.getByText('Block #12').closest('button') as HTMLElement).getAttribute('style')
    ).toBeNull();
  });

  it('renders semantic icons for different search result types', async () => {
    render(<SearchBar />);

    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '12' } });

    await waitFor(() => {
      expect(screen.getByTestId('search-result-icon-block')).toBeInTheDocument();
      expect(screen.getByTestId('search-result-icon-transaction')).toBeInTheDocument();
      expect(screen.getByTestId('search-result-icon-address')).toBeInTheDocument();
      expect(screen.getByTestId('search-result-icon-cell')).toBeInTheDocument();
    });
  });

  it('does not auto-navigate when multiple matches are returned on submit', async () => {
    render(<SearchBar />);

    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '12' } });

    await waitFor(() => {
      expect(screen.getByText('Block #12')).toBeInTheDocument();
    });

    fireEvent.submit(input.closest('form')!);

    expect(pushMock).not.toHaveBeenCalled();
    expect(
      screen.getByText('Multiple matches found. Please choose one result.')
    ).toBeInTheDocument();
  });

  it('navigates immediately when exactly one result is returned on submit', async () => {
    vi.mocked(api.search).mockResolvedValueOnce({
      query: 'alpha',
      results: [{ resultType: 'script', id: '0xabc', label: 'Script Alpha', url: '/script/0xabc' }],
    });

    render(<SearchBar />);

    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'alpha' } });

    await waitFor(() => {
      expect(screen.getByText('Script Alpha')).toBeInTheDocument();
    });

    fireEvent.submit(input.closest('form')!);
    expect(pushMock).toHaveBeenCalledWith('/script/0xabc');
  });

  /// Every valid CKB address now comes back as exactly one result, whatever
  /// the chain knows about it, so pasting one always lands on its page —
  /// including a brand-new address whose only transaction is still in the
  /// node's pool. The bar itself needs no special case for that.
  it('navigates to an address whose only presence is the tx pool', async () => {
    const address =
      'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqdnnw7qkdnnclfkg59uzn8umtfd2kwxceqxwquc4';
    vi.mocked(api.search).mockResolvedValueOnce({
      query: address,
      results: [
        {
          resultType: 'address',
          id: address,
          label: 'Address',
          blockNumber: null,
          url: `/address/${address}`,
          matchKind: 'exact_address',
          fact: { kind: 'pendingTransactions', count: 1 },
        },
      ],
    });

    render(<SearchBar />);

    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: address } });

    await waitFor(() => {
      expect(screen.getByText('1 pending transaction')).toBeInTheDocument();
    });

    fireEvent.submit(input.closest('form')!);
    expect(pushMock).toHaveBeenCalledWith(`/address/${address}`);
  });

  // Follow-up A (lane D): the three address rows as the route gives them since dda3438b. One the
  // chain knows states its transactions, one only the pool knows its pending ones, and one neither
  // knows says so in its label and carries no number: never `0 transactions`.
  it('writes the three address rows: transactions, pending ones, or no activity and no number', async () => {
    const row = (id: string, label: string, fact: SearchFact | null): SearchResult => ({
      resultType: 'address',
      id,
      label,
      blockNumber: null,
      url: `/address/${id}`,
      matchKind: 'exact_address',
      fact,
    });
    const known = `ckb1${'q'.repeat(40)}known1`;
    const pooled = `ckb1${'q'.repeat(40)}pool01`;
    const unseen = `ckb1${'q'.repeat(40)}unseen`;
    vi.mocked(api.search).mockResolvedValueOnce({
      query: 'ckb1',
      results: [
        row(known, 'Address', { kind: 'transactions', count: 3442051 }),
        row(pooled, 'Address', { kind: 'pendingTransactions', count: 1 }),
        row(unseen, 'Address (no on-chain activity)', null),
      ],
    });
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'ckb1' } });

    const rows = await screen.findAllByRole('button', { name: /^Address/ });
    expect(rows).toHaveLength(3);
    const [knownRow, pooledRow, unseenRow] = rows;
    expect(within(knownRow).getByTestId('search-row-title')).toHaveTextContent(/^Address$/);
    expect(within(knownRow).getByTestId('search-row-fact')).toHaveTextContent(
      '3,442,051 transactions'
    );
    expect(within(pooledRow).getByTestId('search-row-fact')).toHaveTextContent(
      '1 pending transaction'
    );
    expect(within(unseenRow).getByTestId('search-row-title')).toHaveTextContent(
      'Address (no on-chain activity)'
    );
    expect(within(unseenRow).queryByTestId('search-row-fact')).toBeNull();
    expect(within(unseenRow).getByTestId('search-row-id')).toHaveTextContent('ckb1…qqunseen');
    expect(unseenRow).not.toHaveTextContent(/0\s+transactions/);
  });

  it('shows no-match feedback instead of navigating on empty result set', async () => {
    vi.mocked(api.search).mockResolvedValueOnce({
      query: 'not-found',
      results: [],
    });

    render(<SearchBar />);

    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'not-found' } });

    await waitFor(() => {
      expect(api.search).toHaveBeenCalledWith('not-found');
    });
    // review 2026-11-26, 5.2: it says what a search takes, in the comment voice, not `No results.`
    await waitFor(() => {
      expect(screen.getByText(SEARCH_EMPTY_LINE)).toBeInTheDocument();
    });
    expect(screen.getByText(SEARCH_EMPTY_LINE).closest('.comment')).not.toBeNull();
    expect(screen.queryByText('No results.')).toBeNull();

    fireEvent.submit(input.closest('form')!);
    expect(pushMock).not.toHaveBeenCalled();
    expect(screen.getByText('No matches.')).toBeInTheDocument();
  });

  it('prefers exact block hash result on submit when hash query has mixed results', async () => {
    const hash = `0x${'a'.repeat(64)}`;
    vi.mocked(api.search).mockImplementation(async (query: string) => {
      if (query !== hash) {
        return { query, results: [] };
      }

      return {
        query: hash,
        results: [
          {
            resultType: 'transaction',
            id: hash,
            label: `Transaction ${hash}`,
            url: `/tx/${hash}`,
            matchKind: 'exact_hash',
          },
          {
            resultType: 'block',
            id: '123',
            label: 'Block #123',
            url: `/blocks/${hash}`,
            matchKind: 'exact_hash',
          },
        ],
      };
    });

    render(<SearchBar />);

    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: hash } });

    await waitFor(() => {
      expect(api.search).toHaveBeenCalledWith(hash);
    });
    await waitFor(() => {
      expect(screen.getByText('Block #123')).toBeInTheDocument();
    });

    fireEvent.submit(input.closest('form')!);
    expect(pushMock).toHaveBeenCalledWith(`/blocks/${hash}`);
  });

  // A1 review fix, round 2: a search paused offline, or in a hidden tab between retries, is still
  // awaited: the field says it is searching, never "No results." / "No matches.", and a real
  // empty answer still says so once back online.
  it('says it is searching while its read is paused, then the true empty answer once back online', async () => {
    vi.mocked(api.search).mockResolvedValue({ query: 'not-found', results: [] });
    const { resume } = renderPaused(<SearchBar />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'not-found' } });
    expect(await screen.findByText('Searching…')).toBeInTheDocument();
    expect(screen.queryByText(SEARCH_EMPTY_LINE)).toBeNull();
    fireEvent.submit(input.closest('form')!);
    expect(screen.queryByText('No matches.')).toBeNull();
    expect(pushMock).not.toHaveBeenCalled();
    resume();
    expect(await screen.findByText(SEARCH_EMPTY_LINE)).toBeInTheDocument();
  });

  // Review 2026-11-26, 5.2: the rows printed `Block #21000000` and `Address (3441770 cells)`; the
  // route gives numbers as numbers, the site's formats write them.
  it('writes a row’s numbers in the site’s formats: the block grouped, the fact a count', async () => {
    vi.mocked(api.search).mockResolvedValueOnce({
      query: '21000000',
      results: [
        {
          resultType: 'block',
          id: '21000000',
          label: 'Block',
          blockNumber: 21000000,
          url: '/blocks/21000000',
          matchKind: 'exact_number',
          fact: null,
        },
        {
          resultType: 'address',
          id: `0x${'ab'.repeat(32)}`,
          label: 'Address',
          blockNumber: null,
          url: `/address/0x${'ab'.repeat(32)}`,
          matchKind: 'exact_hash',
          fact: { kind: 'transactions', count: 3441770 },
        },
      ],
    });
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '21000000' } });

    expect(await screen.findByText('Block #21,000,000')).toBeInTheDocument();
    // the block's number is its title's, not written again under it
    const dropdown = screen.getByTestId('search-results-dropdown');
    expect(within(dropdown).queryByText('21000000')).toBeNull();
    expect(screen.getByText('3,441,770 transactions')).toBeInTheDocument();
    // the address's lock hash by the one shortening rule, after its fact
    const row = screen.getByText('3,441,770 transactions').closest('button') as HTMLElement;
    expect(row.textContent).toMatch(/0xabababab…ababab/);
  });

  // Lane D6's fix round (READ-D6 D2): a Spore's row is titled as its page is, by the one writer
  // ("Nervape #2,730"; it read "Nervape#0x041e...1e37"), its id the row's own short id
  it('titles a Spore’s row by the one writer of its name, its id beside it', async () => {
    const id = `0x041e${'98'.repeat(29)}1e37`;
    vi.mocked(api.search).mockResolvedValueOnce({
      query: id,
      results: [
        {
          resultType: 'spore',
          id,
          url: `/objects/${id}`,
          matchKind: 'exact_hash',
          spore: { collectionName: 'Nervape', number: '2730' },
        },
      ],
    });
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: id } });
    const title = await waitFor(() => {
      const found = screen
        .getAllByTestId('search-row-title')
        .find((el) => /^Nervape\s#2,730$/.test(el.textContent ?? ''));
      expect(found).toBeDefined();
      return found as HTMLElement;
    });
    // lane D6's fix round (READ-D6 D5): drawn by unitText, the number one unit with the name's
    // last character, so a line never breaks inside the number or before its "#"
    expect(title.querySelector('[data-nobreak]')?.textContent).toBe('e\u00a0#2,730');
    const row = title.closest('button') as HTMLElement;
    expect(row.textContent).not.toMatch(/#0x|\.\.\./);
    expect(row.textContent).toMatch(/0x041e9898…981e37/);
  });

  it('tells same-named rows apart by their fact', async () => {
    vi.mocked(api.search).mockResolvedValueOnce({
      query: 'rgb',
      results: [
        {
          resultType: 'token',
          id: `0x${'01'.repeat(32)}`,
          label: 'Token RGB++',
          url: `/tokens/0x${'01'.repeat(32)}`,
          fact: { kind: 'holders', count: 1234 },
        },
        {
          resultType: 'token',
          id: `0x${'02'.repeat(32)}`,
          label: 'Token RGB++',
          url: `/tokens/0x${'02'.repeat(32)}`,
          fact: { kind: 'holders', count: 1 },
        },
        {
          resultType: 'script',
          id: 'rgbpp-lock',
          label: 'Script RGB++',
          url: '/scripts/RGB++',
          fact: { kind: 'liveCells', count: 5000 },
        },
      ],
    });
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'rgb' } });

    await waitFor(() => expect(screen.getAllByText('Token RGB++')).toHaveLength(2));
    expect(screen.getAllByTestId('search-row-fact').map((el) => el.textContent)).toEqual([
      '1,234\u00a0holders',
      '1\u00a0holder',
      '5,000\u00a0live\u00a0cells',
    ]);
    // a script family's id is its name, written whole
    expect(screen.getByText('rgbpp-lock')).toBeInTheDocument();
  });

  // Review 2026-11-26, 5.2 / M6: the site's pages are results too, from the list Ctrl+K reads;
  // the network page, which the nav does not hold (ruling 1), is found by its footer name.
  it('finds the site’s pages before the API answers, and goes to the one page a word names', async () => {
    let answer: (value: { query: string; results: [] }) => void = () => {};
    vi.mocked(api.search).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        })
    );
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'network' } });

    // the page is there at once, the API still searching
    expect(await screen.findByText('Network')).toBeInTheDocument();
    expect(screen.getByText('Searching…')).toBeInTheDocument();
    const row = screen.getByText('Network').closest('button') as HTMLElement;
    expect(row).toHaveTextContent('page');
    expect(row).toHaveTextContent('/network');
    expect(within(row).getByTestId('search-result-icon-page')).toBeInTheDocument();
    // the first row: the page a word names comes before one a keyword finds (Hardforks)
    expect(screen.getAllByTestId('search-row-title')[0]).toHaveTextContent('Network');

    await act(async () => answer({ query: 'network', results: [] }));
    await waitFor(() => expect(screen.queryByText('Searching…')).toBeNull());
    // Enter on a word that is a page's name goes to that page, the pages a keyword finds
    // (Hardforks: a network upgrade; the hash rate chart) beside it
    const titles = screen.getAllByTestId('search-row-title').map((el) => el.textContent);
    expect(titles[0]).toBe('Network');
    expect(titles).toContain('Hardforks');
    fireEvent.submit(input.closest('form')!);
    expect(pushMock).toHaveBeenCalledWith('/network');
  });

  it('goes to a page by its name on Enter even before the API answers', () => {
    vi.mocked(api.search).mockImplementationOnce(() => new Promise(() => {}));
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'Fiber channels' } });
    fireEvent.submit(input.closest('form')!);
    expect(pushMock).toHaveBeenCalledWith('/fiber/channels');
  });

  it('finds a chart by its title, tagged as a chart, and at most a handful of pages', async () => {
    vi.mocked(api.search).mockResolvedValue({ query: 'chart', results: [] });
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'hash rate' } });
    const title = await screen.findByText('Hash rate');
    expect(title.closest('button')).toHaveTextContent('chart');
    fireEvent.click(title);
    expect(pushMock).toHaveBeenCalledWith('/charts/hash-rate');

    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'chart' } });
    await waitFor(() =>
      expect(screen.getAllByTestId('search-row-title')).toHaveLength(PAGE_RESULT_LIMIT)
    );
  });

  it('lets the list hang wider than a phone’s field: the content width, from the field’s right edge', async () => {
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '12' } });
    const dropdown = await screen.findByTestId('search-results-dropdown');
    expect(dropdown).toHaveClass('absolute', 'right-0', 'w-full');
    expect(dropdown).toHaveClass('min-w-[min(calc(100vw_-_2rem),28rem)]');
    expect(dropdown).not.toHaveClass('left-0');
  });

  // At 390 the review saw `Token RG…`; a phone's row has room for about 26 characters of a name
  // beside its kind, and `Object Collection NexisDAO-AMPL` has 31: it wraps, it is not cut.
  it('never cuts a name: a long one takes a second line', async () => {
    vi.mocked(api.search).mockResolvedValueOnce({
      query: 'nexis',
      results: [
        {
          resultType: 'object',
          id: `0x${'3e'.repeat(24)}`,
          label: 'Object Collection NexisDAO-AMPL',
          url: `/classes/0x${'3e'.repeat(24)}`,
          fact: { kind: 'holders', count: 12 },
        },
      ],
    });
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'nexis' } });
    const title = await screen.findByText('Object Collection NexisDAO-AMPL');
    expect(title).not.toHaveClass('truncate');
    expect(title).toHaveClass('[overflow-wrap:anywhere]');
    expect(title.className).not.toMatch(/whitespace-nowrap|line-clamp/);
    expect(screen.getByTestId('search-row-fact')).not.toHaveClass('truncate');
  });

  // READ-C C1: the site's pages stand while the API is still searching; its answer gave the list a
  // new identity, which cleared the highlight although the page rows had not moved, and Enter went
  // to `/dao` (the word's page), not the chart the reader had chosen.
  describe('the highlighted row, held by its key', () => {
    const token = {
      resultType: 'token',
      id: `0x${'d0'.repeat(32)}`,
      label: 'Token DAO',
      blockNumber: null,
      url: `/tokens/0x${'d0'.repeat(32)}`,
      matchKind: 'name_contains',
      fact: { kind: 'holders', count: 7 },
    } satisfies SearchResult;
    const row = (title: string) =>
      screen
        .getAllByTestId('search-row-title')
        .find((el) => el.textContent === title)!
        .closest('button') as HTMLElement;
    const highlighted = () =>
      screen
        .getAllByTestId('search-row-title')
        .filter((el) => (el.closest('button') as HTMLElement).classList.contains('text-jade'))
        .map((el) => el.textContent);

    async function chooseDaoDepositsBeforeTheAnswer() {
      let answer: (value: { query: string; results: SearchResult[] }) => void = () => {};
      vi.mocked(api.search).mockImplementation(
        () =>
          new Promise((resolve) => {
            answer = resolve;
          })
      );
      render(<SearchBar variant="compact" />);
      const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
      fireEvent.focus(input);
      fireEvent.change(input, { target: { value: 'dao' } });
      await screen.findByText('DAO deposits');
      expect(screen.getByText('Searching…')).toBeInTheDocument();
      fireEvent.keyDown(input, { key: 'ArrowDown' });
      fireEvent.keyDown(input, { key: 'ArrowDown' });
      expect(highlighted()).toEqual(['DAO deposits']);
      return { input, answer: (results: SearchResult[]) => answer({ query: 'dao', results }) };
    }

    it('keeps it when the API answers with rows below it, and Enter opens it', async () => {
      const { input, answer } = await chooseDaoDepositsBeforeTheAnswer();
      await act(async () => answer([token]));
      await screen.findByText('Token DAO');
      expect(screen.queryByText('Searching…')).toBeNull();
      expect(highlighted()).toEqual(['DAO deposits']);
      expect(row('DAO deposits')).toHaveStyle({ backgroundColor: 'var(--c-search-selected)' });
      fireEvent.submit(input.closest('form')!);
      expect(pushMock).toHaveBeenCalledWith('/charts/total-deposit');
      expect(pushMock).not.toHaveBeenCalledWith('/dao');
    });

    it('moves on from it by the keys after the answer, through the rows the answer added', async () => {
      const { input, answer } = await chooseDaoDepositsBeforeTheAnswer();
      await act(async () => answer([token]));
      await screen.findByText('Token DAO');
      for (let i = 0; i < 10; i += 1) fireEvent.keyDown(input, { key: 'ArrowDown' });
      expect(highlighted()).toEqual(['Token DAO']);
      fireEvent.keyDown(input, { key: 'ArrowUp' });
      expect(highlighted()).not.toEqual(['Token DAO']);
      expect(highlighted()).toHaveLength(1);
    });

    it('clears it when the query changes', async () => {
      const { input, answer } = await chooseDaoDepositsBeforeTheAnswer();
      await act(async () => answer([token]));
      fireEvent.change(input, { target: { value: 'dao deposits' } });
      await screen.findByText('DAO deposits');
      expect(highlighted()).toEqual([]);
    });

    it('keeps Escape and the return of focus as they were: closed, then the same row lit', async () => {
      const { input, answer } = await chooseDaoDepositsBeforeTheAnswer();
      await act(async () => answer([token]));
      await screen.findByText('Token DAO');
      fireEvent.keyDown(input, { key: 'Escape' });
      expect(screen.queryByTestId('search-results-dropdown')).toBeNull();
      fireEvent.focus(input);
      expect(await screen.findByTestId('search-results-dropdown')).toBeInTheDocument();
      expect(highlighted()).toEqual(['DAO deposits']);
      fireEvent.submit(input.closest('form')!);
      expect(pushMock).toHaveBeenCalledWith('/charts/total-deposit');
    });
  });

  // READ-C C2: "42" added the block-time chart beside block 42, so Enter said "Multiple matches";
  // a number finds no page, and Enter opens the block.
  it('opens block 42 for "42": a number finds no page', async () => {
    vi.mocked(api.search).mockResolvedValueOnce({
      query: '42',
      results: [
        {
          resultType: 'block',
          id: '42',
          label: 'Block',
          blockNumber: 42,
          url: '/blocks/42',
          matchKind: 'exact_number',
          fact: null,
        },
      ],
    });
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '42' } });
    await screen.findByText('Block #42');
    expect(screen.getAllByTestId('search-row-title').map((el) => el.textContent)).toEqual([
      'Block #42',
    ]);
    fireEvent.submit(input.closest('form')!);
    expect(pushMock).toHaveBeenCalledWith('/blocks/42');
  });

  it('takes what is typed as typed: no capital, no correction', () => {
    render(<SearchBar variant="compact" />);
    const input = screen.getByPlaceholderText(SHARED_PLACEHOLDER);
    expect(input).toHaveAttribute('autocapitalize', 'none');
    expect(input).toHaveAttribute('autocorrect', 'off');
    expect(input).toHaveAttribute('spellcheck', 'false');
  });
});
