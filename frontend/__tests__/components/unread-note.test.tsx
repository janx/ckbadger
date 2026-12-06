import { describe, expect, it } from 'vitest';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { UnreadNote } from '@/components/asset/unread-note';
import { ProtocolReadNote } from '@/components/asset/protocol-read-note';
import { StatusNote } from '@/components/ui/status-note';
import type { UnreadMark } from '@/lib/api';
import { DOTCELL_READ_WITH_UNREADABLE_CELLS } from '@/__tests__/utils/protocol-reads';

// Protocol drift round, lane U: the notes that say what the read could not read, in the status
// note's one frame (the charts' sync note's). The marks are the API's detail form
// (`utils::unread::mark_response`): every output of the freezing transaction the read refused, any
// protocol's (lane U's first hand-back's real answer lists five of one transaction).
const TX = '0x' + 'a1'.repeat(32);
const cell = (outputIndex: number, protocol: string, reason: string) => ({
  txHash: TX,
  outputIndex,
  protocolCode: 1,
  protocol,
  reasonCode: 2,
  detail: 8,
  reason,
});

describe('UnreadNote', () => {
  it('lists every refused cell of the transaction, never calling each the item’s', () => {
    const mark: UnreadMark = {
      blockNumber: 2,
      txIndex: 1,
      txHash: TX,
      cells: [
        cell(0, 'Spore', 'data (8 bytes) is not a SporeData table'),
        cell(
          3,
          '.cell name',
          'dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84)'
        ),
      ],
    };
    render(<UnreadNote mark={mark} />);
    const note = screen.getByTestId('unread-note');
    expect(note).toHaveTextContent(
      'Not read since block #2: what this page shows is the last state this explorer read. Transaction 0xa1a1a1a1…a1a1a1 consumed its cell and created 2 cells this explorer could not read: 0xa1a1a1a1…a1a1a1:0 (Spore): data (8 bytes) is not a SporeData table; 0xa1a1a1a1…a1a1a1:3 (.cell name): dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84).'
    );
    expect(
      within(note)
        .getAllByRole('link')
        .map((link) => link.getAttribute('href'))
    ).toEqual([
      '/mainnet/blocks/2',
      `/mainnet/tx/${TX}`,
      `/mainnet/cell/${TX}-0`,
      `/mainnet/cell/${TX}-3`,
    ]);
    // a long reason or id breaks anywhere: no note widens a 390 px page
    expect(note.className).toContain('[overflow-wrap:anywhere]');
  });
  it('refuses a mark that names no refused cell: the API holds every mark to one', () => {
    expect(() =>
      render(<UnreadNote mark={{ blockNumber: 2, txIndex: 1, txHash: TX, cells: [] }} />)
    ).toThrow('names no cell the read refused');
  });
});

describe('ProtocolReadNote', () => {
  it('draws nothing where every cell was read', () => {
    const { container } = render(
      <ProtocolReadNote
        read={{
          ...DOTCELL_READ_WITH_UNREADABLE_CELLS,
          unreadableCells: { total: 0, live: 0, first: null, last: null, byReason: [] },
          unreadItems: 0,
        }}
      />
    );
    expect(container).toBeEmptyDOMElement();
  });
  it('says none live where every refused cell is spent, and nothing of items it does not count', () => {
    render(
      <ProtocolReadNote
        read={{
          ...DOTCELL_READ_WITH_UNREADABLE_CELLS,
          unreadableCells: { ...DOTCELL_READ_WITH_UNREADABLE_CELLS.unreadableCells, live: 0 },
          unreadItems: null,
        }}
      />
    );
    const note = screen.getByTestId('protocol-read-note');
    expect(note).toHaveTextContent('(none live now)');
    expect(note).not.toHaveTextContent('items');
  });
  // BRIEF-5 item 3: at 390 px "… (expected 3) (" ended a line and "97 cells)." began the next. A
  // reason's count is one unbreakable unit with its parentheses, so no line ends on "(" (the line
  // may still break before it).
  it('holds a reason’s count to its parentheses, one unit no line breaks', () => {
    const one = DOTCELL_READ_WITH_UNREADABLE_CELLS.unreadableCells.byReason[0];
    render(
      <ProtocolReadNote
        read={{
          ...DOTCELL_READ_WITH_UNREADABLE_CELLS,
          unreadableCells: {
            ...DOTCELL_READ_WITH_UNREADABLE_CELLS.unreadableCells,
            byReason: [
              { ...one, total: 79, live: 79 },
              {
                ...one,
                reasonCode: 21,
                detail: 97,
                reason: 'dotcell name data too short: len=97',
                total: 97,
                live: 97,
              },
            ],
          },
        }}
      />
    );
    const note = screen.getByTestId('protocol-read-note');
    expect(note).toHaveTextContent(
      'Why: dotcell first byte 0x05 unsupported (the read knows 0x03, 0x04, 0x83, 0x84) (79 cells); dotcell name data too short: len=97 (97 cells).'
    );
    const units = [...note.querySelectorAll('[data-nobreak]')].map((unit) => unit.textContent);
    expect(units).toEqual(expect.arrayContaining(['(79 cells)', '(97 cells)']));
    for (const unit of note.querySelectorAll('[data-nobreak]'))
      expect(unit).toHaveClass('whitespace-nowrap');
  });
  it('refuses counts that do not add up', () => {
    expect(() =>
      render(
        <ProtocolReadNote
          read={{
            ...DOTCELL_READ_WITH_UNREADABLE_CELLS,
            unreadableCells: { ...DOTCELL_READ_WITH_UNREADABLE_CELLS.unreadableCells, total: 177 },
          }}
        />
      )
    ).toThrow('add up to 176, not 177');
  });
});

describe('StatusNote', () => {
  it('is the charts’ note’s frame: a status, the warning ink in its box, on the measure', () => {
    render(<StatusNote testId="note">words</StatusNote>);
    const note = screen.getByTestId('note');
    expect(note).toHaveAttribute('role', 'status');
    expect(note).toHaveClass(
      'text-warning',
      'border-warning/30',
      'bg-warning/10',
      'text-small',
      'max-w-measure'
    );
  });
});
