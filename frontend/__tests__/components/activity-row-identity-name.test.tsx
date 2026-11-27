// Polish 2026-11-26, finding 2.4 (lane H, item 4): a name's activity names the name. On
// verification.cell's own page every row said `.cell 0x0b340d49…485ce4 arrived` and never the
// name. Lane H named a `.cell` change from its row's `.cell` action; `.bit`, `.bit Cell` and
// did:ckb changes kept their ids, their actions carrying no name.
// Re-pinned on purpose (polish lane O, the API item): every identity delta carries the name its
// page is titled by (`name`: the identity row's, a did:ckb identity's DID; docs/API.md, "Item
// deltas"), the one source of an identity's name in a row; an identity the store holds no name for
// keeps its id.
import { describe, expect, it, vi } from 'vitest';
import { render } from '@/__tests__/utils/test-utils';
import { ActivityRow, type ActivityRowData } from '@/components/activity/activity-row';
import type { ParticipantInfo } from '@/lib/api';
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';

const ID = '0x0b340d49874bf09f050bf079b862d61a3e485ce4';
const ADDRESS =
  'ckb1qrgqep8saj8agswr30pls73hra28ry8jlnlc3ejzh3dl2ju7xxpjxqgqqxeeh0qtxeeu05my2z7pfn7d45k4t8rvvsfavygk';

type Standard = 'dotcell' | 'dotbit' | 'bit_cell' | 'did_ckb';

function party(
  standard: Standard,
  identityId: string,
  delta: number,
  name: string | null | undefined
): ParticipantInfo {
  return {
    address: ADDRESS,
    lockHash: `0x${'07'.repeat(32)}`,
    lockHashPrefix: null,
    lockKind: 'JoyID',
    roles: delta > 0 ? ['owner_to', 'manager_to'] : ['owner_from'],
    tags: 0,
    ckbDelta: '0',
    usedDelta: '0',
    itemDeltas: [
      {
        kind: 'identity',
        standard,
        identityId,
        delta,
        ...(name === undefined ? {} : { name }),
        movement: 'transfer',
      } as never,
    ],
    sent: delta < 0,
  };
}

const row = (participants: ParticipantInfo[], standard: Standard): ActivityRowData =>
  activityRead({
    txHash: `0x${'ab'.repeat(32)}`,
    blockNumber: 20518589,
    timestamp: String(Date.now() - 60_000),
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [
      ITEM_TYPE[standard === 'bit_cell' || standard === 'did_ckb' ? 'dotbit' : standard],
    ],
    participants,
  });

/** The row's one party line (the party changed an item, so it is drawn). */
const lineOf = (activity: ActivityRowData) => {
  const { container } = render(<ActivityRow activity={activity} />);
  return container.querySelector('[data-role="participant"]') as HTMLElement;
};

describe("a name's activity names the name (polish lane H, 2.4; lane O)", () => {
  it('writes a .cell name its delta carries, where it wrote the name’s id', () => {
    const line = lineOf(row([party('dotcell', ID, 1, 'verification.cell')], 'dotcell'));
    // the name ends in its standard, so the leading standard goes (fix round, READ-F F7)
    expect(line).toHaveTextContent('verification.cell arrived');
    expect(line).not.toHaveTextContent('.cell verification.cell');
    expect(line).not.toHaveTextContent('0x0b340d49');
    // still the name's page, by its id
    const link = [...line.querySelectorAll('a')].find((a) => a.textContent === 'verification.cell');
    expect(link?.getAttribute('href')).toContain(`/identities/dotcell/${ID}`);
  });

  // re-pinned on purpose (READ-O O11): a `.bit Cell`'s name ends in `.bit` too, so it keeps its
  // standard's words before it; it read `eleven.bit departed`, as the `.bit` account of the same
  // name does, and a row that retires the account and makes its Cell read as one thing leaving
  // and coming back
  it.each([
    ['dotbit', 'alice.bit', 'alice.bit departed'],
    ['bit_cell', 'eleven.bit', '.bit Cell eleven.bit departed'],
    [
      'did_ckb',
      'did:ckb:almulti2h2t75bci2u6spnnslvav36s7',
      'did:ckb:almulti2h2t75bci2u6spnnslvav36s7 departed',
    ],
  ] as const)('writes a %s change by its name, %s', (standard, name, words) => {
    const line = lineOf(row([party(standard, ID, -1, name)], standard));
    expect(line).toHaveTextContent(words);
    expect(line).not.toHaveTextContent('0x0b340d49');
  });

  it('keeps the id of a .bit account the store holds no name for', () => {
    const accountId = '0x0000006c18b43833ffdfbdd5aba20c28c9affdc6';
    const line = lineOf(row([party('dotbit', accountId, -1, null)], 'dotbit'));
    expect(line).toHaveTextContent(/\.bit 0x0000006c…affdc6 departed/);
  });

  it('refuses a delta that states no name, the API’s contract broken', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() => lineOf(row([party('dotbit', ID, 1, undefined)], 'dotbit'))).toThrow(
      `identity ${ID}: its delta states no name`
    );
    vi.restoreAllMocks();
  });
});

// Fix round (READ-F F6): a name is minted by anyone, any length, no break point: it breaks inside
// its item rather than push the row sideways (measured in Chrome: impl/lane-h/heads.cjs, a
// 60-character name at 360 and 390)
describe('a long .cell name in a row', () => {
  it('may break anywhere inside its item', () => {
    const long = 'anameanyonecouldregisterwithnobreakopportunityanywhere0.cell';
    const { container } = render(
      <ActivityRow activity={row([party('dotcell', ID, 1, long)], 'dotcell')} />
    );
    const link = [...container.querySelectorAll('a')].find((a) => a.textContent === long)!;
    expect(link).toHaveClass('[overflow-wrap:anywhere]');
  });
});
