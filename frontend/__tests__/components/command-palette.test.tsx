import { act, fireEvent, render, screen } from '../utils/test-utils';
import { fullText } from '@/__tests__/utils/full-text';
import { OPEN_SHORTCUTS_EVENT } from '@/lib/search-focus';
import { describe, expect, it, vi, beforeEach } from 'vitest';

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

import { CommandPalette } from '@/components/command-palette';
import { WELL_MATERIAL } from '@/components/ui/text-field';

describe('CommandPalette', () => {
  beforeEach(() => {
    pushMock.mockReset();
  });

  it('opens with Ctrl+K and executes a matching command', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });

    const input = screen.getByLabelText('Command palette input');
    fireEvent.change(input, { target: { value: 'blocks' } });
    fireEvent.keyDown(input, { key: 'Enter' });

    expect(pushMock).toHaveBeenCalledWith('/blocks');
  });

  // Visual finish V9 follow-up (one focus ring per control): the input designs its own focus — a
  // 1 px jade ring — so it opts out of the global jade outline.
  it('draws one focus ring: its own jade ring, no global outline', () => {
    render(<CommandPalette />);
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const input = screen.getByLabelText('Command palette input');
    expect(input).toHaveClass('focus-visible:outline-none', 'focus:ring-1', 'focus:ring-jade');
    expect(input).not.toHaveClass('outline-none');
  });

  // Lane C2 (topics): the palette's query field is a combobox of its own (its commands, its keys),
  // not a TextField; it stands in the well every field stands in, the one material, and keeps its
  // own box and focus ring.
  it('stands its query field in the well of every field: the one material', () => {
    render(<CommandPalette />);
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const input = screen.getByLabelText('Command palette input');
    expect(input).toHaveClass(...WELL_MATERIAL.split(' '));
    expect(input).not.toHaveClass('well');
  });

  it('places the fixed overlay outside a backdrop-filter containing block', () => {
    render(
      <header className="backdrop-blur-sm">
        <CommandPalette />
      </header>
    );
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(screen.getByTestId('command-palette-overlay').parentElement).toBe(document.body);
  });

  it('executes the activities command from the palette', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });

    const input = screen.getByLabelText('Command palette input');
    fireEvent.change(input, { target: { value: 'activities' } });
    fireEvent.keyDown(input, { key: 'Enter' });

    expect(pushMock).toHaveBeenCalledWith('/activities');
  });

  it('keeps the fiber command available in the palette', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });

    const input = screen.getByLabelText('Command palette input');
    fireEvent.change(input, { target: { value: 'fiber' } });
    fireEvent.keyDown(input, { key: 'Enter' });

    expect(pushMock).toHaveBeenCalledWith('/fiber/channels');
  });

  it('exposes the peers command in the palette (it is no longer in the navbar)', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });

    const input = screen.getByLabelText('Command palette input');
    fireEvent.change(input, { target: { value: 'peers' } });
    fireEvent.keyDown(input, { key: 'Enter' });

    expect(pushMock).toHaveBeenCalledWith('/network');
  });

  // Review 2026-11-26 (ruling 1, the plan's step D5): the page has one name, the footer's. The
  // palette said `Go to Peers`; it reads the site's one list of pages, which the header's search
  // reads too.
  it('names the network page as the footer does, Fiber channels too', () => {
    render(<CommandPalette />);
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const input = screen.getByLabelText('Command palette input');

    fireEvent.change(input, { target: { value: 'network' } });
    expect(screen.getAllByRole('button')[0]).toHaveTextContent('Go to Network');
    expect(screen.queryByText('Go to Peers')).toBeNull();

    fireEvent.change(input, { target: { value: 'fiber' } });
    expect(screen.getByRole('button', { name: 'Go to Fiber channels' })).toBeInTheDocument();
  });

  it('names the network page as the footer does in the shortcuts help (g p)', () => {
    render(<CommandPalette />);
    fireEvent.keyDown(window, { key: '?' });
    const row = screen.getByText('g p').closest('li') as HTMLElement;
    expect(row).toHaveTextContent('Go to Network');
    expect(screen.queryByText('Go to Peers')).toBeNull();
  });

  it('goes to a chart by its title once a word is typed, the chart said', () => {
    render(<CommandPalette />);
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const input = screen.getByLabelText('Command palette input');
    // the go-to list, untyped, is the pages: no chart
    expect(screen.queryByText('chart')).toBeNull();

    fireEvent.change(input, { target: { value: 'hash rate' } });
    const chart = screen.getByRole('button', { name: /Go to Hash rate/ });
    expect(chart).toHaveTextContent('chart');
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(pushMock).toHaveBeenCalledWith('/charts/hash-rate');
  });

  // READ-C C2: block 42 + Enter opened the block-time chart (its subtitle says "42 complete
  // epochs"); an id goes where the search routes it, as the placeholder says.
  it('opens block 42 for "42", never a page', () => {
    render(<CommandPalette />);
    for (const [typed, href] of [
      ['42', '/blocks/42'],
      ['365', '/blocks/365'],
      ['2', '/blocks/2'],
    ]) {
      pushMock.mockReset();
      fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
      const input = screen.getByLabelText('Command palette input');
      fireEvent.change(input, { target: { value: typed } });
      expect(screen.queryAllByRole('button', { name: /^Go to/ }), typed).toEqual([]);
      fireEvent.keyDown(input, { key: 'Enter' });
      expect(pushMock, typed).toHaveBeenCalledWith(href);
    }
  });

  it('finds a row by the words it shows: "go to dao"', () => {
    render(<CommandPalette />);
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const input = screen.getByLabelText('Command palette input');
    fireEvent.change(input, { target: { value: 'go to dao' } });
    expect(screen.getAllByRole('button')[0]).toHaveTextContent('Go to DAO');
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(pushMock).toHaveBeenCalledWith('/dao');
  });

  it('executes highlighted go-to command when query is empty', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });

    const input = screen.getByLabelText('Command palette input');
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    fireEvent.keyDown(input, { key: 'Enter' });

    expect(pushMock).toHaveBeenCalledWith('/blocks');
  });

  it('falls back to search-bar routing when no command matches', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });

    const input = screen.getByLabelText('Command palette input');
    const txHash = `0x${'a'.repeat(64)}`;
    fireEvent.change(input, { target: { value: `tx:${txHash}` } });
    fireEvent.keyDown(input, { key: 'Enter' });

    expect(pushMock).toHaveBeenCalledWith(`/tx/${txHash}`);
  });

  it('focuses global search input on slash', () => {
    render(
      <>
        <input data-ckbadger-global-search="true" aria-label="global search input" />
        <CommandPalette />
      </>
    );

    const searchInput = screen.getByLabelText('global search input');
    fireEvent.keyDown(window, { key: '/' });

    expect(searchInput).toHaveFocus();
  });

  it('navigates to blocks with g b chord', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'g' });
    fireEvent.keyDown(window, { key: 'b' });

    expect(pushMock).toHaveBeenCalledWith('/blocks');
  });

  it('navigates to inventory with g i chord', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'g' });
    fireEvent.keyDown(window, { key: 'i' });

    expect(pushMock).toHaveBeenCalledWith('/inventory/tokens');
  });

  it('navigates to scripts with g s chord', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'g' });
    fireEvent.keyDown(window, { key: 's' });

    expect(pushMock).toHaveBeenCalledWith('/scripts');
  });

  it('navigates to home with g h chord', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'g' });
    fireEvent.keyDown(window, { key: 'h' });

    expect(pushMock).toHaveBeenCalledWith('/');
  });

  it('navigates to charts with g c chord', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'g' });
    fireEvent.keyDown(window, { key: 'c' });

    expect(pushMock).toHaveBeenCalledWith('/charts');
  });

  it('navigates to peers with g p chord', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'g' });
    fireEvent.keyDown(window, { key: 'p' });

    expect(pushMock).toHaveBeenCalledWith('/network');
  });

  it('does not navigate with g f chord', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: 'g' });
    fireEvent.keyDown(window, { key: 'f' });

    expect(pushMock).not.toHaveBeenCalled();
  });

  it('opens shortcut help panel with question mark', () => {
    render(<CommandPalette />);

    fireEvent.keyDown(window, { key: '?' });

    expect(screen.getByText('Keyboard Shortcuts')).toBeInTheDocument();
    expect(screen.getByText('Open command palette')).toBeInTheDocument();
    expect(screen.getByText('Focus global search bar')).toBeInTheDocument();
  });

  // TX-04: the footer's "Keyboard shortcuts" asks for the same help the "?" key opens.
  it('opens the keyboard shortcuts help when the footer asks for it', () => {
    render(<CommandPalette />);
    act(() => {
      window.dispatchEvent(new Event(OPEN_SHORTCUTS_EVENT));
    });
    expect(screen.getByText('Keyboard Shortcuts')).toBeInTheDocument();
  });

  // Rubbing × Song print, phase 2: the status line names the release and its key hints from md up
  // only; the help (which a phone opens from the footer) names the release and the clock's zone.
  it('names the release and the status clock’s time zone under the shortcuts', () => {
    window.__CKBADGER_RUNTIME_CONFIG__ = { buildVersion: '0.8.2@f8947b8d3915' };
    try {
      render(<CommandPalette />);
      fireEvent.keyDown(window, { key: '?' });
      const about = screen.getByTestId('shortcuts-about');
      const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
      expect(about).toHaveTextContent(
        `ckbadger 0.8.2 · the status line's clock is local time, ${zone}`
      );
      expect(screen.getByText(fullText('ckbadger 0.8.2'))).toHaveAttribute(
        'title',
        'ckbadger 0.8.2@f8947b8d3915'
      );
      // wave A's ask 5 (one rule: the dot keeps with the word before it): held to the release
      expect(about.querySelector('[data-separator]')).toHaveTextContent('·');
      // re-pinned (lane C6's second fix round, T2): inside the release's element, held to its last
      // character
      expect(about.querySelector('[data-separator]')!.parentElement).toHaveTextContent(
        /^ckbadger 0\.8\.2 ·$/
      );
    } finally {
      delete window.__CKBADGER_RUNTIME_CONFIG__;
    }
  });

  // A4 review 5: where Intl gives no time zone, the help names none ("local time, undefined").
  it('names no zone under the shortcuts where Intl gives none', () => {
    window.__CKBADGER_RUNTIME_CONFIG__ = { buildVersion: '0.8.2@f8947b8d3915' };
    const resolved = Intl.DateTimeFormat().resolvedOptions();
    const spy = vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockReturnValue({
      ...resolved,
      timeZone: undefined as unknown as string,
    });
    try {
      render(<CommandPalette />);
      fireEvent.keyDown(window, { key: '?' });
      expect(screen.getByTestId('shortcuts-about')).toHaveTextContent(
        /^ckbadger 0\.8\.2 · the status line's clock is local time$/
      );
    } finally {
      spy.mockRestore();
      delete window.__CKBADGER_RUNTIME_CONFIG__;
    }
  });
});
