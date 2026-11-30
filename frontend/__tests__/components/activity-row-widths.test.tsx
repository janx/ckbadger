// Responsive fix plan 2026-11-01, lane A: the activity participant grid across widths. jsdom does
// not lay out, so these assert the structure and the breakpoint classes that decide the layout.
import { fireEvent, render, within } from '@/__tests__/utils/test-utils';
import { ActivityRow, type ActivityRowData } from '@/components/activity/activity-row';
import type { ItemDelta } from '@/lib/api';
import { activityRead, ITEM_TYPE, type WrittenParty } from '@/__tests__/utils/activity-read';

/** A real JoyID address (RFC 0021 full format): a row names its lock, the default lock it leaves unnamed (B4). */
const JOYID_ADDRESS =
  'ckb1qrgqep8saj8agswr30pls73hra28ry8jlnlc3ejzh3dl2ju7xxpjxqgqqxeeh0qtxeeu05my2z7pfn7d45k4t8rvvsfavygk';

function party(over: Partial<WrittenParty> = {}): WrittenParty {
  return {
    lockHash: '0x' + '01'.repeat(32),
    lockHashPrefix: null,
    sent: true,
    address:
      'ckb1qzda0cr08m85hc8jlnfp3zer7xulejywt49kt2rr0vthywaa50xwsqfs6k9ygrwtdrn828l4a04ns9fnes960jg3x8k26',
    roles: [],
    tags: 0,
    lockKind: 'Default Lock',
    ckbDelta: '-13300006408',
    usedDelta: '32400000000',
    itemDeltas: [],
    ...over,
  };
}

const objectArrived: ItemDelta = {
  kind: 'object',
  role: 'spore',
  objectId: '0x8e3821' + '00'.repeat(26) + '7e6f',
  delta: 1,
  collection: { name: '.cell deeds' },
} as ItemDelta;

function activity(
  participants: WrittenParty[],
  // the row's item types as its caller states them, as the route would (the third read's T SHOULD-1)
  over: Pick<ActivityRowData, 'recognizedTypes'> = { recognizedTypes: [] }
): ActivityRowData {
  return activityRead({
    txHash: '0x' + 'cd'.repeat(32),
    blockNumber: 20757774,
    timestamp: '1700000000000',
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],

    participants,
    ...over,
  });
}

/** Every Tailwind class in the participants box, the box itself included. */
function gridClasses(container: HTMLElement): string[] {
  const grid = container.querySelector('[data-role="participants"]') as HTMLElement;
  expect(grid).not.toBeNull();
  return [grid, ...grid.querySelectorAll<HTMLElement>('*')].flatMap((e) =>
    typeof e.className === 'string' ? e.className.split(/\s+/) : []
  );
}

describe('activity participant lines (A1 → T7: one wrapping line at every width)', () => {
  // A1 kept the 4/5-track grid off the 640 band (it pushed the page 100–150 px sideways, report
  // B#1–5) and the 136 px party track clipped roles to "ow" (B#11). Option A (T7) has no tracks:
  // one wrapping line per participant at every width, so there is no breakpoint to get wrong.
  // B4 second fix round: the `lockColumn` prop, which changed nothing since Option A, is gone
  // (the type refuses it); its case, "the prop no longer changes the row", went with it.
  it('draws a flex column of wrapping lines, no grid, no sm:/md: track', () => {
    const { container } = render(
      <ActivityRow
        activity={activity(
          [
            party({ roles: ['owner_from'], itemDeltas: [objectArrived] }),
            party({ roles: ['owner_to', 'manager_to'], ckbDelta: '13300000000' }),
          ],
          { recognizedTypes: [ITEM_TYPE.spore] }
        )}
      />
    );
    const box = container.querySelector('[data-role="participants"]') as HTMLElement;
    expect(box).toHaveClass('flex', 'flex-col');
    const classes = gridClasses(container);
    expect(classes.filter((c) => /grid|col-start|col-span|contents/.test(c))).toEqual([]);
    expect(classes.filter((c) => c.startsWith('sm:'))).toEqual([]);
    for (const line of container.querySelectorAll('[data-role="participant"]'))
      expect(line).toHaveClass('flex', 'flex-wrap');
    // The role is whole text in the party cell, not a clipped prefix; re-pinned on purpose (polish
    // lane H, 2.4): the roles are words through the one vocabulary, not the store's field names.
    const parties = [...container.querySelectorAll('[data-party]')];
    expect(parties[0]).toHaveTextContent('previous owner');
    expect(parties[1]).toHaveTextContent('new owner and manager');
  });
});

describe('activity participant line (A3 → T7: party, tag, amount wrap as whole items)', () => {
  // Report A#15: the lock label wrapped alone or split "Default / Lock" beside a long amount. On
  // the T7 line the address, the lock tag and the amount are each one unbreakable item; the line
  // wraps between them, in that order.
  function plainRow(p: WrittenParty) {
    const { container } = render(<ActivityRow activity={activity([p])} />);
    const row = container.querySelector('[data-role="participant"]') as HTMLElement;
    expect(row).not.toBeNull();
    return row;
  }

  it('keeps the address, then its lock tag, then the amount, each whole', () => {
    // B4 (re-pinned): a JoyID party, since a default-lock party's line names no lock (R9)
    const row = plainRow(
      party({ ckbDelta: '67073483600000000', lockKind: 'JoyID', address: JOYID_ADDRESS })
    );
    expect(row).toHaveClass('flex', 'flex-wrap');
    expect([...row.children].map((e) => e.getAttribute('data-role'))).toEqual([
      'party',
      'lock-kind',
      'ckb',
      'occupied',
    ]);
    expect(row.querySelector('[data-party]')).toHaveTextContent('ckb1…vsfavygk'); // R9
    // re-pinned (A4 Chrome sweep): the lock kind is an item of the wrapping row, so it moves to
    // the next line whole; its words are not made one unit
    expect(within(row).getByText('JoyID')).not.toHaveClass('whitespace-nowrap');
    expect(row.querySelector('[data-ckb-amount]')).toHaveClass('whitespace-nowrap');
    expect(row.querySelector('[data-role="occupied"]')).toHaveClass('whitespace-nowrap');
    expect(row.querySelector('[data-role="occupied"]')).not.toHaveClass('basis-full');
  });

  it('never lets the party cell shrink below its content or clip it', () => {
    // An overflow-hidden flex item may shrink to nothing and clip the address; the party is never
    // clipped, at any width (the md grid's 136 px clip went with the grid).
    const cell = plainRow(party()).querySelector('[data-party]') as HTMLElement;
    expect(cell).not.toHaveClass('min-w-0');
    expect(cell).not.toHaveClass('overflow-hidden');
    expect([...cell.classList].filter((c) => c.startsWith('md:'))).toEqual([]);
  });

  it('lets the roles wrap under the address instead of being clipped to "ow"', () => {
    // At md and up the party track is 136 px: "ckb1q…nunp36 owner_from" is 185 px (B#11 at 1280).
    // Re-pinned on purpose (polish lane H, 2.4): the role is the words "previous owner".
    const cell = plainRow(party({ roles: ['owner_from'] })).querySelector('[data-party]')!;
    const ref = within(cell as HTMLElement).getByText('previous owner')
      .parentElement as HTMLElement;
    expect(ref).toHaveClass('flex-wrap');
    expect(ref).not.toHaveClass('shrink-0');
  });
});

describe('activity lock kind at every width (A8 → T7: the tag is on every line)', () => {
  // Report C#8: the Activities page dropped each participant's lock kind at 390 (its column was
  // `hidden` below the grid breakpoint). On the T7 line the tag is the item right after the
  // party, with no breakpoint class, so no width can hide it.
  // Material pass v2 (move 5): the lock kind is dim words after the address, not a chip.
  // Readability B4 (re-pinned on purpose): plain words, no small caps; a JoyID party, since the
  // default lock is named on no line (R9).
  it('shows the lock kind in plain words right after the address, at every width', () => {
    const { container } = render(
      <ActivityRow activity={activity([party({ lockKind: 'JoyID', address: JOYID_ADDRESS })])} />
    );
    const kinds = container.querySelectorAll('[data-role="lock-kind"]');
    expect(kinds).toHaveLength(1);
    const kind = kinds[0] as HTMLElement;
    expect(kind).toHaveTextContent('JoyID');
    expect(kind.previousElementSibling).toHaveAttribute('data-party');
    expect([...kind.classList].filter((c) => /hidden|^(sm|md|lg):/.test(c))).toEqual([]);
    // re-pinned (A4 Chrome sweep): no nowrap; an item of the wrapping line moves whole
    const words = kind.querySelector('[data-lock-kind]') as HTMLElement;
    expect(words).toHaveClass('text-text-dim');
    expect(words).not.toHaveClass('small-caps');
    expect(kind).not.toHaveClass('whitespace-nowrap');
    expect(words).not.toHaveClass('whitespace-nowrap');
    expect(kind).not.toHaveClass('border');
    // Not repeated in the party cell.
    expect(container.querySelector('[data-party]')).not.toHaveTextContent('JoyID');
  });

  it('wraps a lock kind that cannot follow the address and roles to the next line, whole', () => {
    // Gate at 390 (cluster): with "owner_to, manager_to" the unit shrank, the roles wrapped inside
    // the party cell, and the lock kind sat at the far end of the line, away from its address.
    // The tag is its own unbreakable item: when it cannot follow the party, it starts the next
    // line whole; the party cell never exceeds the line.
    const { container } = render(
      <ActivityRow
        activity={activity([
          party({
            roles: ['owner_to', 'manager_to'],
            lockKind: 'InputTypeProxyLock',
            address: JOYID_ADDRESS,
          }),
        ])}
      />
    );
    const line = container.querySelector('[data-role="participant"]') as HTMLElement;
    expect(line).toHaveClass('flex-wrap');
    expect(line.querySelector('[data-party]')).toHaveClass('max-w-full');
    // re-pinned (A4 Chrome sweep): the lock kind is an item of the wrapping line, so it moves to
    // the next line whole; a registered name is words, never made nowrap
    expect(line.querySelector('[data-role="lock-kind"]')).not.toHaveClass('whitespace-nowrap');
  });
});

describe('activity detail lines (A12c: repeats collapse, long call runs fold)', () => {
  // Report B#26: a .bit "Registered" entry printed 18 identical ".bit · confirm proposal" lines
  // (the actions differ only in metadata the row does not show) and 29 lock calls one per line at
  // 390 — about 900 px for one entry.
  function dotbitRegistration(): ActivityRowData {
    const confirm = (i: number) => ({
      protocol: 'dotbit',
      protocolName: '.bit',
      action: 'confirm_proposal',
      metadata: { accountId: '0x' + String(i).padStart(40, '0') },
    });
    const lock = (i: number) => ({
      lockCodeHash: '0x' + '93'.repeat(32),
      lockHashType: 'type',
      lockArgs: '0x' + String(i).padStart(4, '0') + 'ab'.repeat(20),
      scriptHash: '0x' + String(i).padStart(64, '0'),
      lockScriptName: '.bit Lock',
      decoded: null,
      decodeError: null,
    });
    return activityRead({
      ...activity([party()]),
      protocolActions: [
        { protocol: 'dotbit', protocolName: '.bit', action: 'register', metadata: {} },
        ...Array.from({ length: 18 }, (_, i) => confirm(i)),
      ],
      lockCalls: Array.from({ length: 29 }, (_, i) => lock(i)),
    }) as ActivityRowData;
  }

  it('says a repeated action line once with its count', () => {
    const { container } = render(<ActivityRow activity={dotbitRegistration()} />);
    const lines = [...container.querySelectorAll('[data-role="detail"]')].map((l) => l.textContent);
    // PA-25 (re-pinned): a run carries the separator before it, hidden when the run starts a line
    // re-pinned on purpose (polish lane L's fix round, READ-L L2): the vocabulary's word for a
    // .bit confirm_proposal (it printed the raw action, "confirm proposal")
    // re-pinned on purpose (lane L3 fix round 4, READ-L3-2 M5): the count is joined to what it
    // counts by a no-break space, so it never opens a line
    // re-pinned (wave A's ask 5): each dot closes the item before it, so a run ends with its dot
    expect(lines.filter((t) => t?.includes('Registered'))).toEqual([
      '.bit · Registered\u00a0×18 · ',
    ]);
  });

  it('says 29 calls of one lock once, ×29, every call with its args in the hover', () => {
    // T7: names only on the row. The 29 ".bit Lock" calls of report B#26 differ only in args, so
    // the row names the lock once with its count; each call stays whole in the hover.
    const { container } = render(<ActivityRow activity={dotbitRegistration()} />);
    // PA-25 (re-pinned): a run carries the separator before it, hidden when the run starts a line
    // re-pinned on purpose (the tests review, MUST-1's lines): a called lock's words are the one
    // lock decision's (lockNoun): each name says it is a lock and the run's "lock " label went
    const lockLine = [...container.querySelectorAll('[data-role="detail"]')].find((l) =>
      l.textContent?.includes('.bit Lock')
    ) as HTMLElement;
    // re-pinned (wave A's ask 5): each dot closes the item before it, so a run ends with its dot
    expect(lockLine).toHaveTextContent(/^\.bit Lock ×29$/);
    const link = within(lockLine).getByRole('link', { name: '.bit Lock' });
    const calls = link.getAttribute('title')!.split('\n');
    expect(calls).toHaveLength(29);
    expect(calls[0]).toBe(`.bit Lock(0x0000${'ab'.repeat(20)})`);
    expect(calls[28]).toBe(`.bit Lock(0x0028${'ab'.repeat(20)})`);
  });

  it('folds a run of more than six lock names behind "+N more locks" and opens it in place', () => {
    const named = dotbitRegistration();
    const distinct = {
      ...named,
      lockCalls: named.lockCalls.map((l, i) => ({
        ...l,
        lockCodeHash: '0x' + String(i).padStart(64, '0'),
        lockScriptName: `Lock ${i}`,
      })),
    } as ActivityRowData;
    const { container } = render(<ActivityRow activity={distinct} />);
    // re-pinned on purpose: found by its locks' names, the decision's words ("Lock 0 lock"), no
    // longer by the run's "lock " label
    const lockLine = () =>
      [...container.querySelectorAll('[data-role="detail"]')].find((l) =>
        l.textContent?.includes('Lock 0 lock')
      ) as HTMLElement;
    expect(lockLine().querySelectorAll('a[href*="/script"]')).toHaveLength(5);
    // re-pinned on purpose (the lead's final round, item 3): the inline fold, one button that
    // stays, names what it opens and folds back ("fewer"); it was a button that went once pressed
    // the fold is the head's part joined after the last name shown (its own item, so it stays)
    const head = container.querySelector('[data-role="head-main"]') as HTMLElement;
    const more = within(head).getByRole('button', { name: /^\+24\smore\slocks$/ });
    expect(more).toHaveAttribute('aria-expanded', 'false');
    const names = document.getElementById(more.getAttribute('aria-controls')!)!;
    expect(names).toContainElement(lockLine());
    more.focus();
    fireEvent.click(more);
    expect(lockLine().querySelectorAll('a[href*="/script"]')).toHaveLength(29);
    expect(within(head).getByRole('button', { name: 'fewer' })).toBe(more);
    expect(more).toHaveAttribute('aria-expanded', 'true');
    expect(document.activeElement).toBe(more);
    fireEvent.click(more);
    expect(lockLine().querySelectorAll('a[href*="/script"]')).toHaveLength(5);
  });

  // The lead's final round, item 2: a head names its scripts by ONE rule, a row's and a folded
  // run's alike: one list (a run's item types first, then the type calls, then the lock calls) of
  // at most six names; over six, the first five and "+N more", the inline fold. Per run, three
  // types and four locks were seven names on one head.
  it('names six scripts at most on a row’s head, types and locks one list, the rest behind "+N more"', () => {
    const named = dotbitRegistration();
    const typeCall = (i: number) => ({
      typeCodeHash: '0x' + String(i).padStart(64, 'e'),
      typeHashType: 'type',
      typeArgs: '0x',
      scriptHash: '0x' + String(i).padStart(64, 'f'),
      scriptName: `Type ${i}`,
    });
    const row = activityRead({
      ...named,
      protocolActions: [],
      typeCalls: [typeCall(0), typeCall(1), typeCall(2)],
      lockCalls: named.lockCalls.slice(0, 4).map((l, i) => ({
        ...l,
        lockCodeHash: '0x' + String(i).padStart(64, '0'),
        lockScriptName: `Lock ${i}`,
      })),
    }) as ActivityRowData;
    const { container } = render(<ActivityRow activity={row} />);
    const head = () => container.querySelector('[data-role="head-main"]') as HTMLElement;
    expect(head().querySelectorAll('a[href*="/script"]')).toHaveLength(5);
    expect(head()).toHaveTextContent(
      /Type 0 · Type 1 · Type 2 · Lock 0 lock · Lock 1 lock \+2\smore\slocks/
    );
    const more = within(head()).getByRole('button', { name: /^\+2\smore\slocks$/ });
    fireEvent.click(more);
    expect(head().querySelectorAll('a[href*="/script"]')).toHaveLength(7);
    // six names are six: no fold for one name
    const six = { ...row, lockCalls: row.lockCalls.slice(0, 3) } as ActivityRowData;
    const again = render(<ActivityRow activity={six} />);
    const sixHead = again.container.querySelector('[data-role="head-main"]') as HTMLElement;
    expect(sixHead.querySelectorAll('a[href*="/script"]')).toHaveLength(6);
    expect(within(sixHead).queryByRole('button')).toBeNull();
  });

  it('says "+N more scripts" where the fold holds types and locks', () => {
    const named = dotbitRegistration();
    const typeCall = (i: number) => ({
      typeCodeHash: '0x' + String(i).padStart(64, 'e'),
      typeHashType: 'type',
      typeArgs: '0x',
      scriptHash: '0x' + String(i).padStart(64, 'f'),
      scriptName: `Type ${i}`,
    });
    const row = activityRead({
      ...named,
      protocolActions: [],
      typeCalls: Array.from({ length: 6 }, (_, i) => typeCall(i)),
      lockCalls: named.lockCalls.slice(0, 1).map((l) => ({ ...l, lockScriptName: 'Lock 0' })),
    }) as ActivityRowData;
    const { container } = render(<ActivityRow activity={row} />);
    const head = container.querySelector('[data-role="head-main"]') as HTMLElement;
    expect(within(head).getByRole('button', { name: /^\+2\smore\sscripts$/ })).toBeInTheDocument();
  });
});
