import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { render } from '../utils/test-utils';
import { stubLayoutWidths } from '@/__tests__/utils/phone-row';
import { pagedRead } from '@/__tests__/utils/paged-read';
import fixture from '@/__tests__/fixtures/scripts/joyid-family-detail.json';
import ScriptDetailPage from '@/app/scripts/[name]/client-page';
import { api, type ScriptFamilyDetail } from '@/lib/api';

const route = vi.hoisted(() => ({ name: 'JoyID' }));

vi.mock('@/lib/api', () => ({
  api: {
    getScriptFamilyDetail: vi.fn(),
    getScriptUsage: vi.fn(),
    getScriptCapacityChart: vi.fn(),
    getScriptCapacityChartByCodeHash: vi.fn(),
    getCell: vi.fn(),
    getCellsByScriptRef: vi.fn(),
    getCodeCells: vi.fn(),
    lookupScripts: vi.fn(),
    // the protocols this explorer reads as items (protocol drift round, lane W): none here
    getProtocolReads: vi.fn(async () => ({ network: 'mainnet', protocols: [] })),
  },
  isNotFoundApiError: () => false,
}));
vi.mock('@/components/layout/header', () => ({ Header: () => <div /> }));
vi.mock('@/src/navigation', () => ({
  useParams: () => ({ name: route.name }),
  usePathname: () => `/scripts/${encodeURIComponent(route.name)}`,
  useSearchParams: () => new URLSearchParams(),
}));

type Reference = NonNullable<ScriptFamilyDetail['references']>[number];

const joyid = fixture.family as unknown as ScriptFamilyDetail;
const live = joyid.references![0];

/** A retired type reference, as the API answers it: no current code, custody class `retired`. */
function retiredReference(referenceHash: string, liveCellsCount: number): Reference {
  return {
    ...live,
    referenceHash,
    hashType: 'type',
    liveCellsCount,
    cellsCount: liveCellsCount,
    currentVersionHash: null,
    custody: {
      ...live.custody!,
      class: 'retired',
      lockCodeHash: null,
      lockHashType: null,
      lockArgs: null,
      witnessState: 'unavailable',
      keyHashes: [],
      owners: [],
    },
  } as Reference;
}

const DECLARED = '0xe305abb02155db4393497ac45377808b7210bee5a0fe9b28f3e793d35714fec2';

/** The family a registry declaration of a retired Type ID makes (registry 14): no version. */
const firstDeployment = {
  ...joyid,
  familyId: 'bit-account-first-deployment',
  name: '.bit Account (first deployment)',
  description:
    'The first mainnet deployment of the .bit AccountCell type, July 2021. Its Type ID code cell was consumed at block 4,919,802 with no successor, and .bit moved to a new Type ID; no transaction can run this script again, so the cells under it can never be spent.',
  category: null,
  scriptKind: 'type',
  website: null,
  liveCellsCount: 65,
  cellsCount: 138,
  ownedCapacitySum: '1775499940000',
  ownedKnowledgeSum: '1702100000000',
  versionsCount: 0,
  versions: [],
  history: [],
  references: [retiredReference(DECLARED, 65)],
  codeClasses: [
    { class: 'retired', lockCellsCount: 0, lockOwnedCapacitySum: '0', referenceCount: 1 },
  ],
} as unknown as ScriptFamilyDetail;

/** JoyID with one more reference, a retired Type ID, beside the live one. */
const RETIRED_IN_JOYID = '0x' + '7a'.repeat(32);
const joyidWithRetired = {
  ...joyid,
  references: [...joyid.references!, retiredReference(RETIRED_IN_JOYID, 3)],
  codeClasses: [
    ...joyid.codeClasses!,
    { class: 'retired', lockCellsCount: 0, lockOwnedCapacitySum: '0', referenceCount: 1 },
  ],
} as unknown as ScriptFamilyDetail;

function serve(family: ScriptFamilyDetail, versionsUsage: unknown[]) {
  route.name = family.name;
  vi.mocked(api.getScriptFamilyDetail).mockResolvedValue(family as never);
  vi.mocked(api.getScriptUsage).mockResolvedValue({
    ...fixture.usage,
    name: family.name,
    byDeployment: versionsUsage,
  } as never);
  vi.mocked(api.getScriptCapacityChart).mockResolvedValue({ ...fixture.chart, data: [] } as never);
  vi.mocked(api.getCell).mockResolvedValue(null as never);
  vi.mocked(api.getCellsByScriptRef).mockResolvedValue(
    pagedRead({ data: [], hasMore: false, nextCursor: null, limit: 20 }) as never
  );
  vi.mocked(api.lookupScripts).mockResolvedValue({});
}

async function renderFamily(family: ScriptFamilyDetail) {
  render(<ScriptDetailPage name={family.name} />);
  await screen.findByRole('heading', { name: family.name, level: 1 });
}

const tier2 = () => document.querySelector('[data-tier="2"]') as HTMLElement;
const scriptFacts = () =>
  within(tier2()).getByRole('heading', { name: 'The script' }).closest('section') as HTMLElement;
/** A reference's row of Registered references, by its code hash's title. */
const referenceRow = (hash: string) =>
  within(within(scriptFacts()).getByRole('table', { name: 'Registered references' }))
    .getAllByRole('row')
    .slice(1)
    .find((row) => row.getAttribute('title')!.includes(hash)) as HTMLElement;
/** A reference's definition list in "Each reference in full", by its code hash. */
const referenceFacts = (hash: string) =>
  [
    ...within(scriptFacts())
      .getByText('Each reference in full')
      .closest('details')!
      .querySelectorAll('dl'),
  ].find((dl) => dl.textContent!.includes(hash)) as HTMLElement;
const dd = (list: HTMLElement, term: string) =>
  within(list)
    .getAllByRole('term')
    .find((t) => t.textContent === term)?.nextElementSibling as HTMLElement | undefined;

// Registry 14, D4: the page says nothing untrue of a retired reference. Its code cell is gone:
// nothing can run its code, nor replace it, and it follows no upgrade; the page says so by the
// reference's code class, `retired`, with the words it already has for one.
describe('a retired reference on the script page (registry 14, D4)', () => {
  beforeEach(() => stubLayoutWidths({ chart: 900, list: 1248 }));
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('heads a family whose every reference is retired retired, never upgradable', async () => {
    serve(firstDeployment, []);
    await renderFamily(firstDeployment);
    const hero = screen.getByRole('region', { name: firstDeployment.name });
    expect(hero).toHaveTextContent('type script · retired');
    const metrics = within(hero.parentElement!).getByLabelText('Script figures');
    expect(metrics).toHaveTextContent('Retired · no current code cell');
    expect(metrics).toHaveTextContent('138 cells');
    await waitFor(() =>
      expect(within(tier2()).getByTestId('script-summary')).toHaveTextContent(
        'Retired: no current code cell, so nothing can run its code.'
      )
    );
    expect(document.body).not.toHaveTextContent(/upgradable/i);
    expect(document.body).not.toHaveTextContent('follows every upgrade');
    expect(document.body).not.toHaveTextContent('pins this exact binary');
    // Fix round, P4: no version is registered to it, its code cell is gone, and the binaries it
    // held are no versions of it; never "0 binaries" or a table of no records
    const words =
      'No version is registered to .bit Account (first deployment): its code cell is gone, and the binaries it held are no versions of this script.';
    expect(within(tier2()).getAllByText(words).length).toBeGreaterThan(0);
    expect(document.body).not.toHaveTextContent('Code versions: 0 binaries');
    expect(document.body).not.toHaveTextContent('No records');
    // last round, Q5: the Versions heading carries no count and no order note; the note is the
    // heading's sibling (`PromptHeading`), so it is asked of itself (closing commits, F2)
    const versionsRegion = screen.getByRole('region', { name: 'Code versions' });
    expect(within(versionsRegion).getByRole('heading', { level: 2 })).not.toHaveTextContent('0');
    expect(versionsRegion.querySelector('[data-prompt-note]')).toBeNull();
    expect(versionsRegion).not.toHaveTextContent('newest first');
  });

  it('says the retired reference is retired, with no pin note, in its row and in full', async () => {
    serve(firstDeployment, []);
    await renderFamily(firstDeployment);
    const row = referenceRow(DECLARED);
    expect(row.getAttribute('title')).toMatch(/^type · retired · /);
    expect(row).toHaveTextContent('retired');
    const facts = referenceFacts(DECLARED);
    expect(dd(facts, 'hash type')).toHaveTextContent(/^type · retired · 65 live cells$/);
    expect(dd(facts, 'current code')).toHaveTextContent('Retired · no current code cell');
    expect(dd(facts, 'pin instead')).toBeUndefined();
    expect(scriptFacts()).not.toHaveTextContent('follows every upgrade');
  });

  it('says a retired reference beside a live one is retired, the live one still follows upgrades', async () => {
    serve(joyidWithRetired, fixture.usage.byDeployment);
    await renderFamily(joyidWithRetired);
    // the family's code is the live reference's: upgradable by its multisig
    expect(screen.getByRole('region', { name: 'JoyID' })).toHaveTextContent('upgradable');
    const retired = referenceRow(RETIRED_IN_JOYID);
    expect(retired.getAttribute('title')).toMatch(/^type · retired · /);
    const liveRow = referenceRow(live.referenceHash);
    expect(liveRow.getAttribute('title')).toMatch(/^type · follows every upgrade · /);
    expect(dd(referenceFacts(RETIRED_IN_JOYID), 'hash type')).toHaveTextContent(
      /^type · retired · 3 live cells$/
    );
    expect(dd(referenceFacts(RETIRED_IN_JOYID), 'pin instead')).toBeUndefined();
    expect(dd(referenceFacts(live.referenceHash), 'hash type')).toHaveTextContent(
      /^type · follows every upgrade · /
    );
    // the note speaks of the live type reference, which still follows every upgrade
    expect(scriptFacts()).toHaveTextContent(
      'A type reference whose code cell is live follows every upgrade'
    );
  });
});

/**
 * JoyID as if its one Type ID reference were retired: its last code cell (`0x673e1843…:0`)
 * consumed at block 18,000,000 with no successor, as the route sends a retired registered Type ID:
 * the reference's code class `retired`, no current version, and in `history` the deployed and
 * consumed markers of every version (fix round, P7: a retired type reference WITH history).
 */
function retiredJoyid(): ScriptFamilyDetail {
  const family = structuredClone(joyid) as ScriptFamilyDetail;
  const lastDeployed = family.history!.at(-1)!;
  family.history!.push({
    ...lastDeployed,
    event: 'consumed',
    blockNumber: 18_000_000,
    timestamp: lastDeployed.timestamp + 86_400_000,
    chainTimeMs: lastDeployed.timestamp + 86_400_000,
    indexedDay: '2025-11-22',
    eventTxHash: '0x' + 'ee'.repeat(32),
  });
  const version = family.versions.at(-1)!;
  version.deployments = version.deployments.map((deployment) => ({
    ...deployment,
    status: 'consumed',
    consumedAtBlock: 18_000_000,
  }));
  family.references = family.references!.map((reference) => ({
    ...retiredReference(reference.referenceHash, reference.liveCellsCount),
  }));
  family.codeClasses = [
    { class: 'retired', lockCellsCount: 161049, lockOwnedCapacitySum: '0', referenceCount: 1 },
  ] as ScriptFamilyDetail['codeClasses'];
  return family;
}

describe('a retired type reference with a lineage (registry 14, fix round P2, P7)', () => {
  beforeEach(() => stubLayoutWidths({ chart: 900, list: 1248 }));
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('says who held the code cell and until which block, never who holds it now', async () => {
    const family = retiredJoyid();
    serve(family, []);
    await renderFamily(family);
    const hero = screen.getByRole('region', { name: 'JoyID' });
    expect(hero).toHaveTextContent('retired');
    const metrics = within(hero.parentElement!).getByLabelText('Script figures');
    expect(metrics).toHaveTextContent('Code cell last held by');
    expect(metrics).toHaveTextContent('until #18,000,000');
    expect(document.body).not.toHaveTextContent('Who can change its code');
    expect(screen.getAllByText(/Who held its code/).length).toBeGreaterThan(0);
    const reading = screen.getByLabelText('Code cell holder reading');
    expect(reading).not.toHaveTextContent('held now by');
    expect(document.body).not.toHaveTextContent('holds the code now');
    expect(document.body).not.toHaveTextContent('Whoever can spend');
    expect(document.body).toHaveTextContent(
      'Its last code cell was consumed at #18,000,000 and no code cell stands under its type id now, so no JoyID cell under it runs now.'
    );
    expect(document.body).toHaveTextContent(
      'JoyID cells under its type id point at their code through one code cell, not at a fixed binary. Its last code cell was consumed at #18,000,000 and no code cell stands under that type id now, so no JoyID cell under it runs now.'
    );
    // never what the class `retired` does not establish (last round, Q3)
    expect(document.body).not.toHaveTextContent('no one can put new code');
    expect(document.body).not.toHaveTextContent(/run its code again/);
    // the last version: retired at the block, nothing replaced it
    expect(document.body).toHaveTextContent('retired at #18,000,000');
    expect(document.body).not.toHaveTextContent('replaced at #18,000,000');
  });

  it('decides immutable by the one function where a data reference runs beside a retired lineage', async () => {
    const family = retiredJoyid();
    family.codeClasses = [
      ...family.codeClasses!,
      { class: 'fixed', lockCellsCount: 3, lockOwnedCapacitySum: '0', referenceCount: 1 },
    ] as ScriptFamilyDetail['codeClasses'];
    serve(family, []);
    vi.mocked(api.getScriptCapacityChart).mockResolvedValue(fixture.chart as never);
    await renderFamily(family);
    expect(screen.getByRole('region', { name: 'JoyID' })).toHaveTextContent('immutable');
    // closing commits, F3: the reading speaks of the type id, beside the data reference
    expect(await screen.findByLabelText('History reading')).toHaveTextContent(
      'none under its type id since #18,000,000'
    );
    // the page says what the hero says: no holder of code that can change
    expect(document.body).toHaveTextContent('Who can change its code');
    // and of each class the family has what is true (last round, Q4)
    expect(screen.getByRole('region', { name: 'Who can change its code' })).toHaveTextContent(
      'No one. JoyID cells name their code by its data hash, so the code they run cannot be replaced. Those under its retired type reference name a code cell that is gone: they run nothing now.'
    );
    expect(document.body).not.toHaveTextContent('Who held its code');
    expect(document.body).not.toHaveTextContent(/upgradable/i);
  });
});

describe('a retired lineage as the history and the summary read it (registry 14, last round Q2, Q3)', () => {
  beforeEach(() => stubLayoutWidths({ chart: 900, list: 1248 }));
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('reads the days after the retirement as no code cell, never a holder', async () => {
    const family = retiredJoyid();
    serve(family, []);
    // the chart the route sends: days after the retirement at 2025-11-22
    vi.mocked(api.getScriptCapacityChart).mockResolvedValue(fixture.chart as never);
    await renderFamily(family);
    const reading = await screen.findByLabelText('History reading');
    expect(reading).toHaveTextContent('none under its type id since #18,000,000');
    expect(reading).not.toHaveTextContent('held by');
  });

  it('says a retired lineage beside a live generic reference ended, never where its cell sits now', async () => {
    const family = retiredJoyid();
    const generic = '0x' + '6e'.repeat(32);
    family.references = [
      ...family.references!,
      {
        ...live,
        referenceHash: generic,
        hashType: 'type',
        liveCellsCount: 2,
        custody: { ...live.custody!, class: 'one_key' },
      },
    ] as ScriptFamilyDetail['references'];
    family.codeClasses = [
      ...family.codeClasses!,
      { class: 'one_key', lockCellsCount: 2, lockOwnedCapacitySum: '0', referenceCount: 1 },
    ] as ScriptFamilyDetail['codeClasses'];
    serve(family, []);
    vi.mocked(api.getScriptCapacityChart).mockResolvedValue(fixture.chart as never);
    await renderFamily(family);
    const summary = screen.getByTestId('script-summary');
    // closing commits, F3: the reading speaks of the type id, beside the live reference
    const reading = await screen.findByLabelText('History reading');
    expect(reading).toHaveTextContent('none under its type id since #18,000,000');
    expect(reading).not.toHaveTextContent('no code cell since');
    expect(summary).toHaveTextContent(
      /Its type id's last code cell, held by .*, was consumed at #18,000,000, and no code cell stands under it now\./
    );
    expect(summary).not.toHaveTextContent('now sits under');
  });
});
