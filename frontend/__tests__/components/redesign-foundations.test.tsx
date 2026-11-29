import { JOYID_CODE_HASH, seededAddress } from '@/__tests__/utils/ckb-address';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, fireEvent, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { latestActivities } from '@/__tests__/msw/fixtures/home';
import { DetailLayout, DetailSection } from '@/components/ui/detail-layout';
import { ListTable } from '@/components/ui/list-table';
import { ClassMark } from '@/components/ui/class-mark';
import { CapacityPartition } from '@/components/ui/capacity-partition';
import { CellBar } from '@/components/ui/cell-bar';
import { CellTile, type CellTileData } from '@/components/ui/cell-tile';
import { sealedTile } from '@/__tests__/utils/cell-tile-seal';
import { HexMap } from '@/components/ui/hex-map';
import { DnaStrip } from '@/components/ui/dna-strip';
import { SequencingGel } from '@/components/ui/sequencing-gel';
import { Chart } from '@/components/ui/chart';
import { TxStructure } from '@/components/transaction/tx-structure';
import { ScriptGroupMatrix, type MatrixGroup } from '@/components/transaction/script-group-matrix';
import { ActivityRow } from '@/components/activity/activity-row';
import { CrashPage } from '@/components/crash-page';
import { CELL_COLORS, CLASS_COLORS } from '@/lib/design-tokens';
import { activityRead } from '@/__tests__/utils/activity-read';

vi.mock('@/components/error-vessels', () => ({
  ErrorVessels: () => <div data-testid="error-vessels" />,
  VesselsCaption: () => <span>Bounded live cell sample</span>,
}));

const cell: CellTileData = sealedTile(
  {
    id: 'in:0',
    href: '/cell/0xabc:0',
    label: 'input 0',
    owner: 'Alice',
    lockKind: 'JoyID',
    kind: 'tokens',
    content: 'USDI',
    capacity: '10000000000',
    occupiedBytes: '61',
    state: 'consumed',
  },
  'ink'
);

describe('detail and list foundations', () => {
  it('keeps domain content above a 96 px evidence boundary and raw data collapsed', () => {
    const { container } = render(
      <DetailLayout
        title="Transaction"
        identity="0xabc"
        facts={[{ label: 'Block', value: '12' }]}
        tier2={<DetailSection title="Script groups">Script evidence</DetailSection>}
        rawData={<code>0x0012</code>}
      >
        <DetailSection title="Activity">A transfer</DetailSection>
      </DetailLayout>
    );
    // Tier-2 headings are the quieter body 13 px #a0a8be; tier 1 takes section 17 px (TX-16, R1).
    expect(screen.getByRole('heading', { name: 'Script groups' })).toHaveClass(
      'text-body',
      'text-text'
    );
    expect(screen.getByRole('heading', { name: 'Script groups' })).not.toHaveClass('text-section');
    expect(screen.getByRole('heading', { name: 'Activity' })).not.toHaveClass('text-body');
    expect(screen.getByRole('heading', { name: 'Transaction' })).toHaveClass('text-entity');
    expect(container.querySelector('[data-tier="2"]')).toHaveClass(
      'mt-24',
      'border-t',
      'border-base-border'
    );
    expect(container.querySelector('details')).not.toHaveAttribute('open');
    // the raw data scrolls sideways itself, inside the disclosure (lane cd-fixes-controls)
    expect(screen.getByText('0x0012').parentElement).toHaveClass('overflow-x-auto');
    expect(container.querySelector('dt')).toHaveTextContent('Block');
    expect(container.querySelector('dd')).toHaveTextContent('12');
    expect(screen.getByRole('heading', { name: 'Activity' })).toHaveClass('text-section');
  });
  it('sets index titles to 26 px and omits tier two on developer-only pages', () => {
    const { container } = render(
      <DetailLayout title="Blocks" kind="index">
        rows
      </DetailLayout>
    );
    expect(screen.getByRole('heading', { name: 'Blocks' })).toHaveClass('text-index');
    expect(container.querySelector('[data-tier="2"]')).toBeNull();
  });
  it('budgets fixed columns and prints the entire exact value, in the table and the phone row', () => {
    const amount = '900719925474099300.12345678';
    const holdings = () => (
      <ListTable
        label="Holdings"
        columns={[
          { key: 'name', label: 'Name', minWidth: 180, render: (r) => r.name },
          {
            key: 'amount',
            label: 'Capacity',
            minWidth: 240,
            numeric: true,
            render: (r) => r.amount,
          },
        ]}
        rows={[{ name: 'Token', amount }]}
        rowKey={(r) => r.name}
        mobileRow={(r) => `${r.name} ${r.amount}`}
      />
    );
    const { unmount } = render(holdings());
    const table = screen.getByRole('table', { name: 'Holdings' });
    expect(table).toHaveClass('table-fixed');
    expect(table).toHaveStyle({ minWidth: '420px' });
    expect(within(table).getByRole('cell', { name: amount })).toHaveClass(
      'text-right',
      'tabular-nums'
    );
    unmount();
    // R7: below the column minimums the designed phone row, never a generic label/value sheet.
    stubChartWidth(358);
    render(holdings());
    expect(screen.getByRole('list', { name: 'Holdings, compact' })).toHaveTextContent(amount);
    expect(document.querySelector('dl')).toBeNull();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  it('uses canonical class marks without borrowing gold for token/object/identity', () => {
    render(
      <>
        {(['dao', 'tokens', 'objects', 'identities'] as const).map((kind) => (
          <ClassMark key={kind} kind={kind} />
        ))}
      </>
    );
    // The approved marks colour their own parts (ring, coin top, cube, head); each mark uses
    // only its class colour, so gold stays with DAO.
    for (const kind of ['dao', 'tokens', 'objects', 'identities'] as const) {
      const svg = screen.getByRole('img', { name: `${kind} class` });
      const inks = Array.from(svg.querySelectorAll('[fill],[stroke]'))
        .flatMap((e) => [e.getAttribute('fill'), e.getAttribute('stroke')])
        .filter((v) => v && v !== 'none');
      expect(new Set(inks)).toEqual(new Set([CLASS_COLORS[kind]]));
    }
  });
});

describe('exact capacity and cell anatomy', () => {
  // Re-pinned on purpose and renamed (polish lane V's fix round, READ-V V3: the partition's DAO
  // part, "DAO free" in gold, was passed by no caller and is gone; it was "… neutral free and DAO
  // gold", free 29 % beside a DAO part of 10 %)
  it('draws the supplied partition with jade occupied and neutral free', () => {
    const { container } = render(
      <CapacityPartition
        subject="Alice"
        total="10000000000"
        occupied="6100000000"
        free="3900000000"
      />
    );
    expect(container.querySelector('[data-part="occupied"]')).toHaveStyle({
      width: '61%',
      backgroundColor: 'var(--c-jade)',
    });
    expect(container.querySelector('[data-part="free"]')).toHaveStyle({
      width: '39%',
      backgroundColor: 'var(--c-slate-ckb)',
    });
    expect(container.querySelector('[data-part="DAO free"]')).toBeNull();
    expect(screen.getByText('61.00%')).toBeInTheDocument();
    // re-pinned on purpose (polish lane L, 6.1; R5: the column form is a table column's, and this is
    // a legend of figures): the summary form, exact in the title (it was "61.00000000 CKB")
    expect(container.textContent).toContain('61 CKB');
    expect(container.textContent).not.toContain('61.00000000');
  });
  // Polish lane L (6.1, the owner: percentages in a pair add up to 100; its fix round, §1):
  // occupied and free are a pair, occupied the cut and free what is left. Re-pinned on purpose and
  // renamed (polish lane V's fix round, READ-V V3): the three-part case (a DAO part, each part the
  // cut) is gone with the DAO part no caller passed; it was "…, three parts each by its cut"
  it('writes occupied and free as a pair that reads as 100 (lane L, 6.1)', () => {
    render(<CapacityPartition subject="Carol" total="1000000" occupied="571666" free="428334" />);
    expect(screen.getByText('57.16%')).toBeInTheDocument();
    expect(screen.getByText('42.84%')).toBeInTheDocument();
    render(<CapacityPartition subject="Dan" total="1000000" occupied="999999" free="1" />);
    expect(screen.getByText('99.99%')).toBeInTheDocument();
    expect(screen.getByText('<0.01%')).toBeInTheDocument();
  });
  it('fails with subject context instead of repairing a broken capacity partition', () => {
    expect(() =>
      render(<CapacityPartition subject="cell 0xabc:0" total="100" occupied="61" free="40" />)
    ).toThrow('cell 0xabc:0: capacity partition does not equal total 100');
  });
  it('accounts for the capacity field and all script/data bytes in canonical colours', () => {
    const { container } = render(
      <CellBar subject="0xabc:0" anatomy={{ lock: '53', type: '33', data: '16' }} />
    );
    expect(screen.getByRole('img')).toHaveAccessibleName('0xabc:0: 110 occupied bytes');
    for (const part of ['capacity', 'lock', 'type', 'data'] as const)
      expect(container.querySelector(`[data-part="${part}"]`)).toHaveStyle({
        backgroundColor: CELL_COLORS[part],
      });
    expect(container.querySelector('[data-part="capacity"]')).toHaveAttribute(
      'title',
      'capacity: 8\u00a0bytes'
    );
  });
  it('keeps exact capacity and the evidence link on cell tiles', () => {
    const { container } = render(<CellTile cell={cell} />);
    expect(screen.getByRole('link', { name: 'input 0' })).toHaveAttribute(
      'href',
      '/mainnet/cell/0xabc:0'
    );
    expect(container.textContent).toContain('100.00000000 CKB');
    expect(screen.getByText('JoyID')).toBeInTheDocument();
    // B4 second fix round: a cell's occupied bytes, 101 of them, past its 100 CKB of capacity
    expect(() => render(<CellTile cell={{ ...cell, occupiedBytes: '101' }} />)).toThrow(
      'in:0: occupied 101 bytes (10100000000 shannons) exceed capacity 10000000000 shannons'
    );
  });
});

describe('byte and DNA inspection', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const fields = [
    {
      id: 'flags',
      label: 'Flags',
      offset: 0,
      length: 1,
      description: 'Protocol version byte',
      color: CELL_COLORS.type,
    },
    {
      id: 'body',
      label: 'Body',
      offset: 1,
      length: 2,
      description: 'Payload bytes',
      color: CELL_COLORS.data,
    },
  ];
  it('maps bytes to source offsets and links field hover/focus to its exact explanation', () => {
    const onHover = vi.fn();
    const { container } = render(
      <HexMap hex="0x0102ff" fields={fields} subject="tx 0xabc" onFieldHover={onHover} />
    );
    fireEvent.focus(screen.getByRole('button', { name: 'Body bytes 1–2' }));
    expect(screen.getByText('Payload bytes')).toBeInTheDocument();
    expect(container.querySelector('[data-byte-offset="1"]')).toHaveAttribute(
      'data-highlighted',
      'true'
    );
    expect(container.querySelector('[data-byte-offset="0"]')).toHaveAttribute(
      'data-highlighted',
      'false'
    );
    expect(onHover).toHaveBeenCalledWith('body');
  });
  it('pins a field on click, so its highlight outlasts the pointer until a second click or Escape', () => {
    // Review 2026-11-03: every byte viewer keeps a highlight after a click (the shared touch rule,
    // docs/RESPONSIVE_LAYOUT.md: a tap pins a readout under the figure).
    const onHover = vi.fn();
    const { container } = render(
      <HexMap hex="0x0102ff" fields={fields} subject="tx 0xabc" onFieldHover={onHover} />
    );
    const readout = screen.getByRole('status', { name: 'tx 0xabc byte readout' });
    const body = screen.getByRole('button', { name: 'Body bytes 1–2' });
    const flags = screen.getByRole('button', { name: 'Flags bytes 0–0' });
    const byte0 = container.querySelector('[data-byte-offset="0"]')!;
    const byte1 = container.querySelector('[data-byte-offset="1"]')!;
    expect(readout).toHaveTextContent('3 bytes · inspect a field or byte');
    fireEvent.mouseEnter(body);
    fireEvent.click(body);
    fireEvent.mouseLeave(body);
    expect(body).toHaveAttribute('aria-pressed', 'true');
    expect(byte1).toHaveAttribute('data-highlighted', 'true');
    expect(readout).toHaveTextContent('selected Payload bytes');
    expect(onHover).toHaveBeenLastCalledWith('body');
    // hovering another field shows it; leaving returns to the pin
    fireEvent.mouseEnter(flags);
    expect(readout).toHaveTextContent('Protocol version byte');
    expect(byte0).toHaveAttribute('data-highlighted', 'true');
    expect(byte1).toHaveAttribute('data-highlighted', 'false');
    expect(onHover).toHaveBeenLastCalledWith('flags');
    fireEvent.mouseLeave(flags);
    expect(byte1).toHaveAttribute('data-highlighted', 'true');
    expect(readout).toHaveTextContent('selected Payload bytes');
    expect(onHover).toHaveBeenLastCalledWith('body');
    // a byte pins (and unpins) its field too
    fireEvent.click(byte1);
    expect(body).toHaveAttribute('aria-pressed', 'false');
    expect(byte1).toHaveAttribute('data-highlighted', 'false');
    expect(onHover).toHaveBeenLastCalledWith(null);
    fireEvent.click(byte0);
    expect(flags).toHaveAttribute('aria-pressed', 'true');
    expect(readout).toHaveTextContent('selected Protocol version byte');
    // Escape clears the pin
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(flags).toHaveAttribute('aria-pressed', 'false');
    expect(byte0).toHaveAttribute('data-highlighted', 'false');
    expect(readout).toHaveTextContent('3 bytes · inspect a field or byte');
  });

  it('rejects malformed hex and field ranges outside the payload', () => {
    expect(() => render(<HexMap hex="0xabc" fields={[]} subject="cell X" />)).toThrow(
      'cell X: expected byte-aligned'
    );
    expect(() => render(<HexMap hex="0x00" fields={fields} subject="cell X" />)).toThrow(
      'field body range 1+2 exceeds 1 bytes'
    );
  });
  it('draws every real nibble in its lane in a DNA strip', () => {
    const { container } = render(<DnaStrip dna="0x0af1" />);
    const marks = container.querySelectorAll('[data-nibble]');
    expect(marks).toHaveLength(4);
    expect(marks[1]).toHaveAttribute('y', '20');
    expect(marks[2]).toHaveAttribute('y', '30');
    expect(screen.getByRole('img')).toHaveAccessibleName('Object DNA: 2\u00a0bytes, 0af1');
  });
  // F2 objects (round 2): the single-object gel moved from `ui/allele-gel` (now the collection's
  // allele gel) to `ui/sequencing-gel`; the same linking contract is kept here.
  it('links a decoded trait to its gene bands without inventing a decode', () => {
    // the gel lays itself out for its measured box (V3); 896 px holds the side-by-side map
    stubChartWidth(896);
    const onHover = vi.fn();
    // a gene's raw is its bytes as hex, never empty for a gene of one byte or more: the gel
    // shortens it as an id (U-09), which fails fast on an empty value
    const gene = (
      key: string,
      name: string,
      offset: number,
      length: number,
      value: string,
      raw: string
    ) => ({
      key,
      name,
      offset,
      length,
      rule: 'rawString',
      raw,
      owns: true,
      color: CELL_COLORS.type,
      value,
      declared: { offset: String(offset), length: String(length) },
      truncated: false,
      ruleName: 'rawString',
      ruleArguments: null,
    });
    const layout = {
      bytes: ['01', '02', 'ff'],
      genes: [
        gene('0:0', 'flags', 0, 1, 'v1', '01'),
        gene('0:1', 'body', 1, 2, 'raw payload', '02ff'),
      ],
      owners: ['0:0', '0:1', '0:1'],
      unmapped: [],
      unsupported: [],
      unreadable: [],
      declaredNotRead: [],
    };
    const { container, rerender } = render(
      <SequencingGel layout={layout} subject="Object X" active={null} onActive={onHover} />
    );
    fireEvent.focus(container.querySelector('[data-gene="body"]')!);
    expect(onHover).toHaveBeenCalledWith('body');
    rerender(<SequencingGel layout={layout} subject="Object X" active="body" onActive={onHover} />);
    expect(container.querySelector('[data-nibble="0"]')).toHaveAttribute('opacity', '0.15');
    expect(container.querySelector('[data-nibble="2"]')).toHaveAttribute('opacity', '1');
    expect(screen.getByText('raw payload')).toBeInTheDocument();
  });
});

describe('transaction and activity foundations', () => {
  // Re-pinned on purpose (lane D3, PA-24): the cell page's script groups were TxStructure's own
  // list; they are the transaction page's rows (ScriptGroupMatrix) on both pages, and the three
  // tests below read them there. A dep's out point is written short now (U-16), so the column's
  // test holds a long code line in a shrinkable cell rather than a full out point.
  const groupRow = (over: Partial<MatrixGroup> = {}): MatrixGroup => ({
    id: 'lock:long',
    kind: 'lock',
    name: 'long dependency',
    href: '/scripts/long',
    sub: () => 'args 0x55c5…a0b9',
    ran: true,
    cellIds: [cell.id],
    witness: null,
    code: () => <span data-testid="code">{`0x${'ab'.repeat(32)}:4294967295 dep group`}</span>,
    cycles: null,
    ...over,
  });
  const column = { id: 'in:0', top: 'plain', label: 'in #0', cap: BigInt(6100000000) };
  it('keeps a full dependency outpoint inside a shrinkable script-group column', () => {
    const { container } = render(
      <ScriptGroupMatrix
        txHash="0xlong-dependency"
        inputs={[column]}
        outputs={[]}
        groups={[groupRow()]}
      />
    );
    const group = container.querySelector('[data-group-row="lock:long"]')!;
    const code = screen.getByTestId('code');
    // the code column shrinks with the row: its cell is min-w-0, and the line stays whole in it
    expect(code.closest('[role="cell"]')).toHaveClass('min-w-0');
    expect(group).toContainElement(code);
    expect(code).toHaveTextContent(`0x${'ab'.repeat(32)}:4294967295 dep group`);
  });
  it('cross-highlights resolved script groups, cells and continuity using hover and keyboard focus', () => {
    const output = { ...cell, id: 'out:0', label: 'output 0', state: 'live' };
    // the rows report a group's focus to the page, which owns the linking (TX-14)
    const onHover = vi.fn();
    const { container: rows } = render(
      <ScriptGroupMatrix
        txHash="0xtx"
        inputs={[column]}
        outputs={[]}
        groups={[groupRow({ id: 'lock:0', name: 'JoyID', cellIds: ['in:0'] })]}
        onHover={onHover}
      />
    );
    fireEvent.focus(rows.querySelector('[data-group-row="lock:0"]')!);
    expect(onHover).toHaveBeenLastCalledWith({ t: 'group', id: 'lock:0' });
    // the page lights the group's cells; the structure sets the others back in the dim ink (R4)
    const { container } = render(
      <TxStructure
        txHash="0xtx"
        inputs={[cell]}
        outputs={[output]}
        fee="100"
        continuity={[{ from: 'in:0', to: 'out:0', label: 'USDI' }]}
        linking="page"
        focusedCellIds={['in:0']}
      />
    );
    expect(container.querySelector('[data-cell-id="in:0"]')).toHaveAttribute(
      'data-highlighted',
      'true'
    );
    expect(container.querySelector('[data-cell-id="out:0"]')).toHaveClass('quiet');
    // a hovered cell lights its continuity partner
    const { container: linked } = render(
      <TxStructure
        txHash="0xtx"
        inputs={[cell]}
        outputs={[output]}
        fee="100"
        continuity={[{ from: 'in:0', to: 'out:0', label: 'USDI' }]}
      />
    );
    fireEvent.mouseEnter(linked.querySelector('[data-cell-id="in:0"]')!);
    expect(linked.querySelector('[data-cell-id="out:0"]')).toHaveAttribute(
      'data-highlighted',
      'true'
    );
  });
  it('rejects a dangling script membership with transaction context', () => {
    expect(() =>
      render(
        <ScriptGroupMatrix
          txHash="0xbroken"
          inputs={[column]}
          outputs={[]}
          groups={[groupRow({ id: 'g', cellIds: ['missing'] })]}
        />
      )
    ).toThrow('0xbroken: script group g references unknown cell missing');
  });
  it('keeps participant pool evidence nullable and never creates a block link', () => {
    const activity = latestActivities[0];
    const { container } = render(
      <ActivityRow
        // a pool row states no item types, null and null, as the route sends it (the third read's
        // T SHOULD-1: it inherited the committed row's [])
        activity={activityRead({
          ...activity,
          blockNumber: null,
          timestamp: null,
          recognizedTypes: [],
          poolStatus: 'proposed',
          timeAddedToPool: new Date().toISOString(),
          interpretation: {
            status: 'partial',
            reasons: [{ code: 'unresolved_input', detail: '0xabc:1' }],
          },
        })}
        mode="participant"
        participant={activity.participants[0]}
      />
    );
    expect(screen.getByText('Proposed')).toBeInTheDocument();
    expect(screen.getByText(/in pool for/)).toBeInTheDocument();
    expect(screen.getByText(/partial: input not yet resolvable/)).toBeInTheDocument();
    expect(container.querySelector('a[href*="/blocks/"]')).toBeNull();
  });
  it('can omit the partition total when the detail hero already displays it', () => {
    render(
      <CapacityPartition
        subject="Address"
        total="10000000000"
        occupied="6100000000"
        free="3900000000"
        showTotal={false}
      />
    );
    expect(screen.queryByText('CKB held')).not.toBeInTheDocument();
    expect(screen.getByText('occupied')).toBeInTheDocument();
    expect(screen.getByText('free')).toBeInTheDocument();
  });
  it('shares cross-user and participant activity grammar, including registered lock kind', () => {
    const activity = latestActivities[0];
    // B4 (re-pinned): a JoyID address, since a default-lock party's line names no lock (R9)
    const participant = {
      ...activity.participants[0],
      address: seededAddress('joyid1', JOYID_CODE_HASH),
      lockKind: 'JoyID',
    };
    const { container } = render(
      <ActivityRow activity={activity} mode="participant" participant={participant} />
    );
    expect(container.querySelectorAll('[data-party]')).toHaveLength(1);
    expect(screen.getByText('JoyID')).toBeInTheDocument();
    expect(container.querySelector('[data-role="evidence"]')).toHaveTextContent('#20,819,142');
  });
  it('prints crash context and recovery actions without claiming a missing chain entity', () => {
    render(<CrashPage message="block 12: invalid DAO field" />);
    expect(screen.getByRole('alert')).toHaveTextContent('block 12: invalid DAO field');
    expect(screen.getByRole('button', { name: '↻ try again' })).toBeInTheDocument();
    // re-pinned on purpose (lists lane P3, the link-look gate): a way onward, its arrow the look's
    expect(screen.getByRole('link', { name: /^back to the explorer/ })).toHaveAttribute(
      'href',
      '/mainnet'
    );
  });
});

describe('one chart grammar', () => {
  beforeEach(() => stubChartWidth(390));
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const data = [
    { label: 'Oct 24', values: { rate: '2.5' } },
    { label: 'Oct 25', values: { rate: '3.0' } },
  ];
  it('uses physical units, nice ticks and keyboard exact readout with hardfork evidence', () => {
    const { container } = render(
      <Chart
        title="Hash rate"
        subtitle="Daily"
        data={data}
        series={[{ key: 'rate', label: 'Rate' }]}
        unit="PH/s"
        markers={[{ index: 0, label: 'Mirana', href: '/hardforks' }]}
        formatValue={(v) => v}
      />
    );
    const chart = screen.getByRole('img', { name: 'Hash rate, PH/s' });
    expect(chart).toHaveAttribute('viewBox', '0 0 390 220');
    expect(chart).toHaveTextContent('2.4 PH/s');
    fireEvent.keyDown(chart, { key: 'ArrowLeft' });
    expect(container.querySelector('[aria-live]')).toHaveTextContent('Oct 24: Rate 2.5 PH/s');
    expect(screen.getByRole('link', { name: 'Mirana · Oct 24' })).toHaveAttribute(
      'href',
      '/mainnet/hardforks'
    ); // the markers' legend: links, at 13 px (lane cd-fixes-controls, the ink and size round: 12)
    expect(screen.getByRole('link', { name: 'Mirana · Oct 24' }).parentElement).toHaveClass(
      'text-small'
    );
  });
  it('retains exact large decimal readouts independently of geometry precision', () => {
    render(
      <Chart
        title="Capacity"
        subtitle="Daily"
        data={[{ label: 'Today', values: { v: '9007199254740993.12345678' } }]}
        series={[{ key: 'v', label: 'Capacity' }]}
        unit="CKB"
        formatValue={(v) => v}
      />
    );
    expect(screen.getByText('9007199254740993.12345678')).toBeInTheDocument();
  });
  it('draws canonical class stacks and ranked composition without a rainbow', () => {
    const { container } = render(
      <Chart
        title="Classes"
        subtitle="Daily"
        data={[{ label: 'Today', values: { t: '12', o: '4' } }]}
        series={[
          { key: 't', label: 'Tokens', assetClass: 'tokens' },
          { key: 'o', label: 'Objects', assetClass: 'objects' },
        ]}
        kind="stacked"
        unit="CKB"
        formatValue={(v) => v}
      />
    );
    expect(container.querySelector(`path[fill="${CLASS_COLORS.tokens}"]`)).not.toBeNull();
    expect(container.querySelector(`path[fill="${CLASS_COLORS.objects}"]`)).not.toBeNull();
  });
  it('supports a shared time axis and controlled hover without changing exact readouts', () => {
    const onActive = vi.fn();
    const { container } = render(
      <Chart
        title="Shared"
        subtitle="Daily"
        data={[
          { label: 'First', x: 100, values: { v: '10000000000000001' } },
          { label: 'Last', x: 300, values: { v: '2' } },
        ]}
        series={[{ key: 'v', label: 'Value' }]}
        unit="CKB"
        xDomain={[100, 300]}
        activeIndex={0}
        onActiveIndexChange={onActive}
        hideCaption
        formatValue={(v) => v}
      />
    );
    expect(container.querySelector('[aria-live]')).toHaveTextContent(
      'First: Value 10000000000000001 CKB'
    );
    fireEvent.keyDown(screen.getByRole('img', { name: 'Shared, CKB' }), { key: 'ArrowRight' });
    expect(onActive).toHaveBeenCalledWith(1);
  });
  it('fails loudly for missing series instead of drawing a default zero', () => {
    expect(() =>
      render(
        <Chart
          title="Capacity"
          subtitle="Daily"
          data={[{ label: 'Oct 25', values: {} }]}
          series={[{ key: 'v', label: 'Capacity' }]}
          unit="CKB"
          formatValue={(v) => v}
        />
      )
    ).toThrow('Capacity: missing v at Oct 25');
  });
});
