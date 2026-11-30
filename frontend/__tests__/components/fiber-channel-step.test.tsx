import { fullText } from '@/__tests__/utils/full-text';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '../utils/test-utils';
import { http, HttpResponse } from 'msw';
import { server } from '../msw/server';
import { FiberChannelStep } from '@/components/fiber/fiber-channel-step';
import { scriptLookupKey } from '@/lib/script-pair';
import fixture from '../fixtures/fiber-channel-c07e.json';
import { canvasLines, seamLines } from '@/__tests__/utils/tx-lines';
import { boxOf, connectorEnd, inBox, stubBoxes } from '@/__tests__/utils/layout-boxes';

vi.mock('@/components/layout/header', () => ({ Header: () => null }));

// The API's names, by pair (lane rd/api-lock-names, T N7): each of these locks by `type`; the
// same code hash by another hash type is another script, which the lookup does not name.
const NAMES: Record<string, string> = {
  [scriptLookupKey('0xe45b1f8f21bff23137035a3ab751d75b36a981deec3e7820194b9c042967f4f1', 'type')]:
    'Fiber Funding Lock',
  [scriptLookupKey('0x2d45c4d3ed3e942f1945386ee82a5d1b7e4bb16d7fe1ab015421174ab747406c', 'type')]:
    'Fiber Commitment Lock',
  [scriptLookupKey('0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8', 'type')]:
    'Default Lock',
};
function serve() {
  server.use(
    http.get('/api/:network/v1/transactions/:hash/detail', ({ params }) =>
      HttpResponse.json(
        (fixture.transactions as Record<string, unknown>)[String(params.hash)] ?? null,
        {
          status: (fixture.transactions as Record<string, unknown>)[String(params.hash)]
            ? 200
            : 404,
        }
      )
    ),
    http.post('/api/:network/v1/scripts/lookup', async ({ request }) => {
      // asked by pairs (lane rd/api-lock-names), answered by pair
      const { scripts } = (await request.json()) as {
        scripts: { codeHash: string; hashType: string }[];
      };
      return HttpResponse.json(
        Object.fromEntries(
          scripts.map(({ codeHash, hashType }) => [
            scriptLookupKey(codeHash, hashType),
            { codeHash, name: NAMES[scriptLookupKey(codeHash, hashType)] ?? 'Unknown' },
          ])
        )
      );
    })
  );
}
const { channel, evidence } = fixture;

describe('FiberChannelStep (one txviz per on-chain step, FF-C4)', () => {
  it('names the locks, gives the channel cells their role, and carries the channel onward', async () => {
    serve();
    const { container } = render(
      <FiberChannelStep
        n={2}
        title="Force close"
        txHash={channel.closeTxHash}
        blockNumber={channel.closeBlock}
        timestamp={channel.closeTimestamp}
        description="One side posted the commitment."
        epoch="11639+836/1434"
        consumes={{ txHash: channel.fundingTxHash, index: 0, role: 'Fiber funding' }}
        carries={{ index: evidence.currentCommitment.outputIndex, role: 'Fiber commitment' }}
        box={{ head: '→ step 3, after 6\u00a0epochs', lines: ['the commitment lock waits'] }}
      />
    );
    expect(await screen.findByText('Fiber Funding Lock')).toBeInTheDocument();
    expect(screen.getByText('Fiber Commitment Lock')).toBeInTheDocument();
    const step = screen.getByRole('heading', { name: /^2 · Force close/ });
    expect(step).toHaveTextContent('#15,634,497');
    expect(step).toHaveTextContent('2025-03-14 14:15:32 UTC+8');
    // R2b-b-16: the stage's epoch beside its block (FF-C4)
    expect(step).toHaveTextContent('epoch 11,639 · 836 / 1,434');
    const input = container.querySelector('[data-cell-id="in:0"]') as HTMLElement;
    expect(within(input).getByText('Fiber funding')).toBeInTheDocument();
    const output = container.querySelector('[data-cell-id="out:0"]') as HTMLElement;
    expect(within(output).getByText('Fiber commitment')).toBeInTheDocument();
    expect(container.querySelector('[data-onward-legend="out:0"]')).toHaveTextContent(
      'the channel, onward'
    );
    expect(screen.getByText(fullText(/in:0 → out:0 · the channel continues/))).toBeInTheDocument();
    // C11 round 3: across the seam, only that link (the funding cell continuing as the
    // commitment). Re-pinned on purpose (polish lane G, 4.1): the line that carries the channel on
    // is the step's connector, from the commitment cell's tile to the step's box (it was a bridge
    // in the canvas that stopped 17 px short of the box); the canvas draws the link alone
    const links = seamLines(container);
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveAttribute('data-continuity-kind', 'file');
    expect(canvasLines(container)).toEqual(links);
    const onward = container.querySelector('[data-connector="the channel, onward"]')!;
    expect(onward.querySelectorAll('path[fill="none"]')).toHaveLength(1);
    // C11: the step's two sheets end their heads with the API's exact totals (inputsCapacity,
    // outputsCapacity), and the fee closes the created sheet; round 2: the consumed total is no
    // longer repeated as a "Capacity entering the pool" line under the sheets
    const consumed = container.querySelector('[data-sheet="consumed"]') as HTMLElement;
    const created = container.querySelector('[data-sheet="created"]') as HTMLElement;
    expect(within(consumed).getByRole('heading', { name: '1 cell consumed' })).toBeInTheDocument();
    // re-pinned on purpose (polish lane H2): a total sums two cells or more; a sheet of one cell has its capacity in its cell
    expect(consumed.querySelector('[data-sheet-total]')).toBeNull();
    expect(created.querySelector('[data-sheet-total]')).toBeNull();
    expect(within(created).getByTestId('tx-fee')).toHaveTextContent(/^fee0\.00000455 CKB$/);
    expect(screen.queryByText(/entering the pool/i)).toBeNull();
    // the step's box: each line as wide as its words (R16: a text box is its words)
    expect(screen.getByText('→ step 3, after 6 epochs').parentElement).toHaveClass('items-start');
    // the step's one caption, at caption width (R14)
    expect(screen.getByText('One side posted the commitment.')).toHaveClass(
      'text-body',
      // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
      'max-w-measure'
    );
    // script groups stay out of tier 1 (FF-C5)
    expect(screen.queryByText('Script groups')).toBeNull();
    // Re-pinned on purpose (lane P4, the link-look gate: a link states its look through
    // components/ui/link.tsx and writes no ink by hand): the step's transaction is its key, the
    // bright ink of the `key` look (it was the link cyan through --ink, by hand), its block a link
    // inside the header's line, and the header's values read in the reading ink (they were quiet);
    // the box's dashed edge stays in the quiet slate; no bracket-hex class
    const tx = within(step).getByRole('link', { name: /^0x/ });
    expect(tx).toHaveClass('text-text-bright');
    expect(tx.style.getPropertyValue('--ink')).toBe('');
    expect(tx.style.color).toBe('');
    // re-pinned (lane C6's fix round): the link is the first fact of the header's run, its box the
    // helper's; the line that holds the run is the reading ink at 13 px
    const line = tx.closest('[data-facts]')!.parentElement!;
    expect(tx.closest('[data-fact]')!.parentElement).toBe(tx.closest('[data-facts]'));
    expect(line).toHaveClass('text-text', 'text-small');
    expect(line).not.toHaveClass('text-text-dim');
    expect(screen.getByText('→ step 3, after 6 epochs').parentElement).toHaveStyle({
      borderColor: 'var(--c-ink-quiet)',
    });
    expect(container.innerHTML).not.toMatch(/(text|bg|border)-\[#/);
  });

  // Polish lane G (4.1): the line that carries the channel on stopped 17 px short of the box that
  // says where it went; it is one path from the channel cell's tile that arrives on the box.
  describe('the channel, onward', () => {
    afterEach(() => {
      vi.restoreAllMocks();
    });
    const step = (carries?: { index: number; role: string }) => (
      <FiberChannelStep
        n={2}
        title="Force close"
        txHash={channel.closeTxHash}
        blockNumber={channel.closeBlock}
        timestamp={channel.closeTimestamp}
        description="One side posted the commitment."
        consumes={{ txHash: channel.fundingTxHash, index: 0, role: 'Fiber funding' }}
        carries={carries}
        box={{ head: '→ step 3, after 6\u00a0epochs', lines: ['the commitment lock waits'] }}
      />
    );

    it('draws one line from the channel cell onto the step’s box beside it (from lg)', async () => {
      serve();
      // the 1440 layout: the transaction, then the box in its 300 px column, its top at the step's
      stubBoxes([
        ['[data-step-body]', { left: 104, top: 1342, width: 1232, height: 985 }],
        ['[data-cell-id="out:0"]', { left: 600, top: 1427, width: 407, height: 131 }],
        ['[data-step-box]', { left: 1036, top: 1342, width: 300, height: 108 }],
      ]);
      const { container } = render(
        step({ index: evidence.currentCommitment.outputIndex, role: 'Fiber commitment' })
      );
      await screen.findByText('Fiber Commitment Lock');
      const svg = container.querySelector('[data-connector="the channel, onward"]')!;
      // the svg lies over the step's body, the transaction and its box, and covers exactly it
      // (READ-B B3: it carries no margin of its own)
      expect(svg.parentElement).toHaveAttribute('data-step-body');
      expect(boxOf(svg)).toEqual(boxOf(svg.parentElement!));
      expect(svg.querySelectorAll('path[fill="none"]')).toHaveLength(1);
      const box = container.querySelector('[data-step-box]')!;
      expect(box).toHaveTextContent('→ step 3, after 6 epochs');
      // it arrives on the box: its last point on the box's left side, at the point nearest the
      // tile's middle (the box ends above it)
      const end = connectorEnd(svg);
      expect(inBox(end, box)).toBe(true);
      expect(end).toEqual([1036, 1342 + 108 - 12]);
      // and leaves the tile from its right edge, level with its middle (in the svg's box)
      expect(svg.querySelector('path')!.getAttribute('d')!.startsWith('M903 150.5')).toBe(true);
    });

    it('draws no line from a step that carries the channel nowhere', async () => {
      serve();
      const { container } = render(step());
      await screen.findByText('Fiber Funding Lock');
      expect(container.querySelector('[data-connector]')).toBeNull();
      expect(container.querySelector('[data-onward-legend]')).toBeNull();
      expect(container.querySelector('[data-step-box]')).toHaveTextContent('→ step 3');
    });
  });

  it('fails loudly when the channel cell it follows is not an input of the step', async () => {
    serve();
    render(
      <FiberChannelStep
        n={3}
        title="Settle"
        txHash={channel.settlementTxHash}
        blockNumber={channel.settlementBlock}
        timestamp={channel.settlementTimestamp}
        description=""
        consumes={{ txHash: channel.fundingTxHash, index: 0, role: 'Fiber funding' }}
        box={{ head: 'Closed', lines: [] }}
      />
    );
    expect(await screen.findByRole('alert')).toHaveTextContent(
      /does not spend the Fiber funding cell 0xbcba6519.*:0/
    );
  });
});
