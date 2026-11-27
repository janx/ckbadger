import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, within } from '@/__tests__/utils/test-utils';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { ActivityRow, type ActivityRowData } from '@/components/activity/activity-row';
import type { ParticipantInfo } from '@/lib/api';
import { PHONE_LINE_PX, textPx } from '@/lib/type-metrics';
import { activityRead } from '@/__tests__/utils/activity-read';

// Lane D4 (the phone-rows board, its activities pane; PA-10): an activity row took three shapes on a
// phone by the length of its strings — the block and its age dropped under the headline when the
// headline and what was called ran long, each party's CKB followed its address with no common right
// edge, and a long amount went to a line of its own. Below sm the row is the board's: the headline
// and, on its line, the block and the age (the headline wraps between its words beside them); what
// was called on a line of its own; each party one line, its CKB on the row's one right edge; what
// else the party moved and its occupied bytes on the line under it, the bytes quiet at the right.
// Only the layout: the words, the fold and the parties' rules are gate B's and stay as they are.

function party(seed: string, ckbDelta: string, usedDelta = '0'): ParticipantInfo {
  return {
    address: seededAddress(seed),
    lockHash: `0x${seed.padStart(64, '0')}`,
    lockHashPrefix: null,
    lockKind: 'Default Lock',
    roles: [],
    tags: 0,
    ckbDelta,
    usedDelta,
    itemDeltas: [],
    sent: false,
  };
}

function row(
  participants: ParticipantInfo[],
  over: Partial<ActivityRowData> = {}
): ActivityRowData {
  return activityRead({
    txHash: `0x${'fe'.repeat(32)}`,
    blockNumber: 21009129,
    timestamp: String(Date.now() - 50_000),
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [],
    participants,
    ...over,
  });
}

const transfer = row([
  party('dcratvu9', '-58171000000', '-6100000000'),
  party('cg8z4zde', '58166000000', '6100000000'),
]);
const scriptCall = row([party('hqqsv05e', '-30000')], {
  typeCalls: [
    {
      typeCodeHash: `0x${'aa'.repeat(32)}`,
      typeHashType: 'type',
      typeArgs: '0x00',
      scriptHash: `0x${'ab'.repeat(32)}`,
      scriptName: '.bit Time Index State',
    },
    {
      typeCodeHash: `0x${'ac'.repeat(32)}`,
      typeHashType: 'type',
      typeArgs: '0x00',
      scriptHash: `0x${'ad'.repeat(32)}`,
      scriptName: '.bit Time Info',
    },
  ],
});

describe('the activity row on a phone (lane D4, PA-10)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  // Re-pinned on purpose (polish lane O, 7.3): the headline shared its line with the block and the
  // age, so a protocol's headline beside them wrapped into three lines (`UTXOSwap · / remove
  // liquidity / settled`). The headline takes the line; the block and the age go on the line under
  // it, before what was called.
  it('gives the headline its own line, the block and the age the line under it', () => {
    atViewportWidth(390);
    const { container } = render(<ActivityRow activity={scriptCall} age />);
    const head = container.querySelector('[data-role="row-head"]')!;
    expect(head.querySelector('[data-role="headline"]')).toHaveTextContent('Script call');
    expect(head.querySelector('[data-role="evidence"]')).toBeNull();
    const evidence = container.querySelector('[data-role="evidence"]')!;
    expect(evidence).toHaveTextContent(/^#21,009,129 · \d+s ago$/);
    expect(head.compareDocumentPosition(evidence) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // what was called is the next line, not a part of the headline's list
    expect(head).not.toHaveTextContent('.bit Time');
    const called = container.querySelector('[data-role="head-details"]')!;
    expect(called).toHaveTextContent('.bit Time Index State · .bit Time Info');
    expect(
      evidence.compareDocumentPosition(called) & Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
  });

  // Lane K (4.4): a feed's figure (the /activities value) on a phone is a line of its own at the
  // right, after the head and what it called, so the head and its names stay together; and (fix
  // round, READ-K K5) the line carries its words, "received 61 CKB", as a list's phone row labels a
  // figure: it was a bare number, its meaning on the day's divider alone
  it('draws a figure on a phone as a line of its own, with its words, after what was called', () => {
    atViewportWidth(390);
    const { container } = render(
      <ActivityRow
        activity={scriptCall}
        age
        figure={{ label: 'received', unit: 'CKB', value: <span>61</span> }}
      />
    );
    const called = container.querySelector('[data-role="head-details"]')!;
    const figure = container.querySelector('[data-role="row-figure"]')!;
    expect(figure).toHaveTextContent(/^received 61 CKB$/);
    expect(figure.querySelector('[data-role="figure-label"]')).toHaveTextContent('received');
    expect(figure).toHaveClass('text-right');
    expect(called.compareDocumentPosition(figure) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // not on the head's line, which keeps its budget
    expect(container.querySelector('[data-role="row-head"]')!.contains(figure)).toBe(false);
  });

  // Lane K fix round (READ-K K5): from sm the column's head says the figure's words; a reader that
  // does not see the head hears them with the number
  it('names a figure in the column by its words for a reader, the number alone shown', () => {
    atViewportWidth(1280);
    const { container } = render(
      <ActivityRow
        activity={scriptCall}
        age
        figure={{ label: 'received', unit: 'CKB', value: <span>61</span> }}
      />
    );
    const figure = container.querySelector('[data-role="row-figure"]')!;
    expect(figure).toHaveTextContent(/^received 61 CKB$/);
    const hidden = [...figure.querySelectorAll('.sr-only')].map((e) => e.textContent?.trim());
    expect(hidden).toEqual(['received', 'CKB']);
  });

  it('writes each party on one line, its CKB on the row’s one right edge, the bytes under it', () => {
    atViewportWidth(390);
    const { container } = render(<ActivityRow activity={transfer} age />);
    const parties = Array.from(container.querySelectorAll('[data-role="participant"]'));
    expect(parties).toHaveLength(2);
    for (const p of parties) {
      const line = p.querySelector(':scope > [data-role="party-line"]')!;
      // the address and its lock wrap beside the amount; the amount never leaves the line's end
      expect(line).toHaveClass('flex-nowrap');
      const ckb = line.querySelector(':scope > [data-role="ckb"]')!;
      expect(ckb).toBe(line.lastElementChild);
      expect(ckb).toHaveClass('shrink-0', 'ml-auto');
      // the occupied bytes close the party on the line under it, at the right; re-pinned on
      // purpose (BRIEF-ink-size-roles items 1 and 2): their label quiet, their figure in the reading ink (the whole was quiet)
      const figures = p.querySelector(':scope > [data-role="party-figures"]')!;
      const occupied = figures.querySelector('[data-role="occupied"]') as HTMLElement;
      expect(occupied).toHaveClass('ml-auto');
      expect(occupied).not.toHaveClass('text-text-dim');
      expect(within(occupied).getByText('occupied')).toHaveClass('text-text-dim');
      expect(line.querySelector('[data-role="occupied"]')).toBeNull();
    }
    expect(parties[0].querySelector('[data-role="ckb"]')).toHaveTextContent('−581.71 CKB');
    expect(parties[1].querySelector('[data-role="ckb"]')).toHaveTextContent('+581.66 CKB');
    expect(parties[0].querySelector('[data-role="occupied"]')).toHaveTextContent('occupied −61 B');
  });

  // Re-pinned on purpose (polish lane O, 7.3): the head line is the headline's alone, the mark and
  // its 8 px and 36 characters at 14 px, 326.4 of 328 px at 360: `UTXOSwap · remove liquidity
  // settled` (35) stands on it whole (it was 12 characters beside the widest evidence, 324).
  it('states its head line at 360 px, 326.4 of 328, the mark and 36 characters of headline', () => {
    atViewportWidth(360);
    const { container } = render(<ActivityRow activity={scriptCall} age />);
    const head = container.querySelector('[data-role="row-head"]')!;
    expect(head).toHaveAttribute('data-head-px', '326.4');
    expect(Number(head.getAttribute('data-head-px'))).toBeLessThanOrEqual(PHONE_LINE_PX[360]);
    expect(24 + textPx('UTXOSwap · remove liquidity settled'.length, 14)).toBeLessThanOrEqual(
      Number(head.getAttribute('data-head-px'))
    );
  });

  // Polish lane H (7.2): on the genesis block's row at 390 the lock's name broke in two, "Default /
  // Multisig", beside a long amount. The name is one unit of the party's words: it moves to the
  // next line whole, and wraps inside only where it is wider than the line (no nowrap).
  it('moves a lock name to the next line whole, never split between its words', () => {
    atViewportWidth(390);
    // the genesis row's party: secp256k1/multisig, which the registry names "Default Multisig"
    const MULTISIG_CODE = '0x5c5069eb0857efc65e1bca0c07df34c31663b3622fd3876c876320fc9634e2a8';
    const multisig = {
      ...party('sqz5x4ev', '285600000000000000'),
      address: seededAddress('sqz5x4ev', MULTISIG_CODE),
      lockKind: 'Default Multisig',
    };
    const { container } = render(<ActivityRow activity={row([multisig])} />);
    const lock = container.querySelector('[data-role="party-line"] [data-role="lock-kind"]');
    expect(lock).toHaveTextContent(/^Default Multisig$/);
    expect(lock).toHaveClass('inline-block', 'max-w-full');
    expect(lock).not.toHaveClass('whitespace-nowrap');
  });

  it('keeps the desktop row as it is from sm', () => {
    atViewportWidth(1024);
    const { container } = render(<ActivityRow activity={scriptCall} age />);
    const head = container.querySelector('[data-role="row-head"]')!;
    expect(head).toHaveClass('flex-wrap');
    expect(head).toHaveTextContent('.bit Time Index State');
    expect(container.querySelector('[data-role="head-details"]')).toBeNull();
    expect(container.querySelector('[data-role="party-line"]')).toBeNull();
  });
});
