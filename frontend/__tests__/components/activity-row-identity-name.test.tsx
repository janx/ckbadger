// Polish 2026-11-26, finding 2.4 (lane H, item 4): a name's activity names the name. On
// verification.cell's own page every row said `.cell 0x0b340d49…485ce4 arrived` and never the
// name, while the row's own `.cell` action carries it (`metadata.name`, with the id it names). A
// standard whose actions carry no name (.bit, .bit Cell, did:ckb) keeps its id: the page derives
// none.
import { describe, expect, it } from 'vitest';
import { render } from '@/__tests__/utils/test-utils';
import { ActivityRow, type ActivityRowData } from '@/components/activity/activity-row';
import type { ActivityProtocolAction, ParticipantInfo } from '@/lib/api';
import { activityRead, ITEM_TYPE } from '@/__tests__/utils/activity-read';
import { dotcellNames } from '@/lib/protocol-action-meta';

const ID = '0x0b340d49874bf09f050bf079b862d61a3e485ce4';
const ADDRESS =
  'ckb1qrgqep8saj8agswr30pls73hra28ry8jlnlc3ejzh3dl2ju7xxpjxqgqqxeeh0qtxeeu05my2z7pfn7d45k4t8rvvsfavygk';

function party(standard: 'dotcell' | 'dotbit', identityId: string, delta: number): ParticipantInfo {
  return {
    address: ADDRESS,
    lockHash: `0x${'07'.repeat(32)}`,
    lockHashPrefix: null,
    lockKind: 'JoyID',
    roles: delta > 0 ? ['owner_to', 'manager_to'] : ['owner_from'],
    tags: 0,
    ckbDelta: '0',
    usedDelta: '0',
    itemDeltas: [{ kind: 'identity', standard, identityId, delta, movement: 'transfer' } as never],
    sent: delta < 0,
  };
}

const action = (metadata: Record<string, string>): ActivityProtocolAction =>
  ({
    protocol: 'dotcell',
    protocolName: '.cell',
    action: 'transfer',
    metadata,
  }) as ActivityProtocolAction;

const row = (
  participants: ParticipantInfo[],
  protocolActions: ActivityProtocolAction[],
  standard: 'dotcell' | 'dotbit'
): ActivityRowData =>
  activityRead({
    txHash: `0x${'ab'.repeat(32)}`,
    blockNumber: 20518589,
    timestamp: String(Date.now() - 60_000),
    isCellbase: false,
    protocolActions,
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [ITEM_TYPE[standard]],
    participants,
  });

describe("a name's activity names the name (polish lane H, 2.4)", () => {
  it('writes a .cell name the row’s action carries, where it wrote the name’s id', () => {
    const { container } = render(
      <ActivityRow
        activity={row(
          [party('dotcell', ID, 1)],
          [action({ label: 'verification', name: 'verification.cell', id: ID, changes: '[]' })],
          'dotcell'
        )}
      />
    );
    const line = container.querySelector('[data-role="participant"]') as HTMLElement;
    // re-pinned on purpose (fix round, READ-F F7): the name ends in its standard, so the leading
    // standard goes (".cell verification.cell" said .cell twice in three words)
    expect(line).toHaveTextContent('verification.cell arrived');
    expect(line).not.toHaveTextContent('.cell verification.cell');
    expect(line).not.toHaveTextContent('0x0b340d49');
    // still the name's page, by its id
    const link = [...line.querySelectorAll('a')].find((a) => a.textContent === 'verification.cell');
    expect(link?.getAttribute('href')).toContain(`/identities/dotcell/${ID}`);
  });

  it('keeps the id of a .bit account, whose actions carry no name', () => {
    const accountId = '0x0000006c18b43833ffdfbdd5aba20c28c9affdc6';
    const { container } = render(
      <ActivityRow activity={row([party('dotbit', accountId, -1)], [], 'dotbit')} />
    );
    const line = container.querySelector('[data-role="participant"]') as HTMLElement;
    expect(line).toHaveTextContent(/\.bit 0x0000006c…affdc6 departed/);
  });
});

describe('a .cell name names only a .cell change', () => {
  it('never writes a .cell action’s name on another standard’s change that shares its id', () => {
    const { container } = render(
      <ActivityRow
        activity={row(
          [party('dotbit', ID, 1)],
          [action({ label: 'verification', name: 'verification.cell', id: ID, changes: '[]' })],
          'dotbit'
        )}
      />
    );
    const line = container.querySelector('[data-role="participant"]') as HTMLElement;
    expect(line).not.toHaveTextContent('verification.cell');
    expect(line).toHaveTextContent(/\.bit 0x0b340d49…485ce4 arrived/);
  });
});

describe('dotcellNames', () => {
  it('reads each .cell action’s name by the id it names, any case', () => {
    const names = dotcellNames([
      action({ name: 'verification.cell', id: ID.toUpperCase().replace('0X', '0x') }),
      { protocol: 'dao', protocolName: 'Nervos DAO', action: 'deposit', metadata: {} } as never,
    ]);
    expect(names.get(ID)).toBe('verification.cell');
    expect(names.size).toBe(1);
  });

  it('refuses a .cell action without its name or its id, and two names for one id', () => {
    expect(() => dotcellNames([action({ id: ID })])).toThrow(/dotcell:transfer metadata.name/);
    expect(() => dotcellNames([action({ name: 'a.cell' })])).toThrow(
      /dotcell:transfer metadata.id/
    );
    expect(() =>
      dotcellNames([action({ name: 'a.cell', id: ID }), action({ name: 'b.cell', id: ID })])
    ).toThrow(/both "a\.cell" and "b\.cell"/);
  });
});

// Fix round (READ-F F6): a name is minted by anyone, any length, no break point: it breaks inside
// its item rather than push the row sideways (measured in Chrome: impl/lane-h/heads.cjs, a
// 60-character name at 360 and 390)
describe('a long .cell name in a row', () => {
  it('may break anywhere inside its item', () => {
    const long = 'anameanyonecouldregisterwithnobreakopportunityanywhere0.cell';
    const { container } = render(
      <ActivityRow
        activity={row(
          [party('dotcell', ID, 1)],
          [action({ label: long.slice(0, -5), name: long, id: ID, changes: '[]' })],
          'dotcell'
        )}
      />
    );
    const link = [...container.querySelectorAll('a')].find((a) => a.textContent === long)!;
    expect(link).toHaveClass('[overflow-wrap:anywhere]');
  });
});
