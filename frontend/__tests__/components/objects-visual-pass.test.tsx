// F2 group `objects` (round 2, visual pass on the live services): what the 1440 / 390 screenshots
// showed against the boards — the history readout defaulting to "No completed weekly total"
// (OB-C6), a gel caption clipped at 16 lanes, tier-2 headings in tier-1 style, "bytes 32–32",
// an m-NFT lock footnote saying "at minting", occupied changes wrapping in the lock-column grid,
// and Newest rows five lines tall at 390.
import { ckbAddress, namedLockCodeHash, seededAddress } from '@/__tests__/utils/ckb-address';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { AssetHistory } from '@/components/asset/asset-history';
import { AlleleGel } from '@/components/ui/allele-gel';
import { ObjectGeneticsEvidence } from '@/components/asset/genetics';
import { MnftPermissions } from '@/components/asset/identity-document';
import { lockFootnote } from '@/components/asset/object-hero';
import { ActivityRow } from '@/components/activity/activity-row';
import { DetailTier2 } from '@/components/ui/detail-layout';
import { alleleLanes, geneOrder } from '@/lib/dob-genes';
import {
  mnftProtocolProducer,
  sporeCellVersionsProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { nervape3xGenetics, nervape3xInsights } from '@/__tests__/fixtures/objects/nervape3x';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { fullText } from '@/__tests__/utils/full-text';
import { activityRead } from '@/__tests__/utils/activity-read';

it('reads the latest complete week by default instead of "No completed weekly total" (OB-C6)', () => {
  render(
    <AssetHistory
      assetClass="objects"
      daily={[
        { date: '2026-10-27', capacity: '100', occupiedCapacity: '60', freeCapacity: '40' },
        { date: '2026-10-29', capacity: '100', occupiedCapacity: '60', freeCapacity: '40' },
      ]}
      weekly={[{ weekStart: '2026-10-19', count: 5 }]}
      weeklyNoun="transfers"
      completeThrough="2026-10-29"
    />
  );
  const readout = screen.getByLabelText('History readout');
  expect(readout).toHaveTextContent('Latest complete week, from 2026-10-19: 5 transfers');
  expect(readout).not.toHaveTextContent('No completed weekly total');
});

it('writes the allele gel caption as wrapping text, not clipped SVG text', () => {
  const lanes = alleleLanes(
    nervape3xInsights.genetics,
    geneOrder(nervape3xInsights.currentPattern),
    'Nervape 3x'
  );
  stubChartWidth(900);
  render(<AlleleGel lanes={lanes} total={90} figure={90} subject="Nervape 3x" />);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  // the count is one unit (B3 round 4, task 3): the caption is read across its span
  // re-pinned on purpose (polish lane H, 2.3): no count in it where the page's figure states it
  const caption = screen.getByText(fullText(/band thickness = share of all objects/));
  expect(caption.closest('svg')).toBeNull();
});

// Fix round (READ-F F4): the gel counts the DOB objects, which is not the page's figure where the
// collection also holds objects of no DOB: the caption then names its base.
it('names the gel’s base where it is not the page’s figure', () => {
  const lanes = alleleLanes(
    nervape3xInsights.genetics,
    geneOrder(nervape3xInsights.currentPattern),
    'Nervape 3x'
  );
  stubChartWidth(900);
  render(<AlleleGel lanes={lanes} total={90} figure={92} subject="Nervape 3x" />);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  expect(
    screen.getByText(fullText(/band thickness = share of the 90 DOB objects, common/))
  ).toBeInTheDocument();
  expect(screen.queryByText(fullText(/share of all objects/))).toBeNull();
});

it('styles tier-2 evidence headings as tier 2 and names one byte as "byte N"', () => {
  render(
    <DetailTier2>
      <ObjectGeneticsEvidence evidence={nervape3xGenetics} subject="Nervape 3x" />
      <MnftPermissions
        permissions={mnftProtocolProducer.versions[0].decoded.permissions}
        configure={mnftProtocolProducer.versions[0].decoded.configure}
      />
    </DetailTier2>
  );
  expect(screen.getByRole('heading', { name: 'DNA evidence' })).toHaveClass('text-body');
  expect(screen.getByRole('heading', { name: 'What its configuration permits' })).toHaveClass(
    'text-body'
  );
  const evidence = screen.getByLabelText('DNA evidence');
  // Lane E (C5): the gene's row (was a definition list) says "byte 32", never "bytes 32–32".
  expect(within(evidence).getByRole('row', { name: /^Color/ })).toHaveTextContent('byte 32');
  expect(evidence).not.toHaveTextContent('bytes 32–32');
  // the DNA drawn to scale, one part per gene that owns bytes
  expect(within(evidence).getByRole('group', { name: 'Object DNA byte map' })).toBeInTheDocument();
  expect(
    within(evidence).getByText(fullText('All 53 bytes of DNA as hex')).closest('details')
  ).not.toHaveAttribute('open');
});

it('says "at issue" for an m-NFT token’s lock footnote', () => {
  const v = sporeCellVersionsProducer.data[0];
  // re-pinned on purpose (lane P2's follow-up, item 6): the footnote reads each lock through the
  // one decision, which refuses an owner address that spells another lock, so the second version's
  // owner is the address of its own args (it kept the first version's)
  const args = '0x' + '02'.repeat(20);
  const versions = [
    { ...v, lockName: 'UniPass', isLive: false },
    {
      ...v,
      lockName: 'PW Lock',
      lock: { ...v.lock, args },
      ownerAddress: ckbAddress({ codeHash: v.lock.codeHash, args }),
    },
  ];
  // re-pinned on purpose (lane P2's third round, item 15): the footnote says where the lock
  // changed, the day the cell went under it ("since", it is live), where it said "now"
  expect(lockFootnote(versions, 'token')).toBe(
    'Lock: UniPass with 20-byte args at issue → PW Lock with 20-byte args since 2023-11-15. Type and data never changed.'
  );
  expect(lockFootnote(versions, 'object')).toContain('at minting');
});

it('keeps an occupied change on one line in the lock-column grid', () => {
  const { container } = render(
    <ActivityRow
      activity={activityRead({
        txHash: '0x' + 'cd'.repeat(32),
        blockNumber: 1,
        timestamp: '1700000000000',
        isCellbase: false,
        protocolActions: [],
        typeCalls: [],
        lockCalls: [],
        recognizedTypes: [],
        participants: [
          {
            lockHash: '0x' + '01'.repeat(32),
            lockHashPrefix: null,
            // its lock's address (round 2 of lane "address without a length limit": a party whose
            // lock the API names comes with its address; it was null): the project's encoder over
            // a lock of that kind's code hash
            address: seededAddress('unipass', namedLockCodeHash('UniPass')),
            roles: [],
            tags: 0,
            lockKind: 'UniPass',
            ckbDelta: '-267999759670',
            usedDelta: '-266000000000',
            itemDeltas: [],
            sent: true,
          },
        ],
      })}
    />
  );
  expect(container.querySelector('[data-role="occupied"]')).toHaveClass('whitespace-nowrap');
});
