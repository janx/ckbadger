import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { ObjectMedia } from '@/components/asset/object-media';
import type { SporeDetail, SporeDobDecoded } from '@/lib/api';
import { bitcoinTxHref, omigaDobHref, parseBtcfsUri } from '@/lib/btcfs';
import { fullText } from '@/__tests__/utils/full-text';

// A Bitcoin txid shaped like the Nervape 3x one (0bfb…5719); the middle digits are a fixture.
const txid = '0bfb6dd6b0ac0fa8d8a9a0c8ad66d33c63cb34e08cf8ea76b8b6a1fbd2f15719';
const object: SporeDetail = {
  sporeId: '0x' + '12'.repeat(32),
  txHash: '0x' + '23'.repeat(32),
  outputIndex: 0,
  clusterId: null,
  contentType: 'image/png',
  contentSize: 1,
  ownerLockHash: null,
  isLive: true,
  createdAtBlock: 1,
  ownedCapacity: '6100000000',
  ownedKnowledge: '6100000000',
  typeScriptHash: '0x303e7b5e16db979e24e79690a8f3a3436cffd00e8c60b40e067db097136cc998',
  mediaProfile: {
    tier: 'btc_ckb',
    sources: [
      {
        uri: `btcfs://${txid}i0`,
        scheme: 'btcfs',
        // the location the decode worker writes (fix round, READ-M M2: the fixture said 'DOB
        // trait', which no indexer writes, and the plate takes only a decoded trait's source)
        sourceLocation: 'dob_decoded_trait',
        dependencyTier: 'btc_ckb',
      },
    ],
    issues: [],
  },
};
/**
 * A decoded DOB/0 whose render hints name its picture (prev.type image, prev.bg it): the one way a
 * DOB/0 object names a picture off CKB (second fix round, READ-M2 M2-4: a media source alone names
 * none, so each plate test below names its picture so).
 */
const namedBy = (bg: string): SporeDobDecoded => ({
  status: 'decoded',
  sporeId: object.sporeId,
  contentType: 'dob/0',
  dnaHex: '0x00',
  traits: [
    { name: 'prev.type', value: 'image' },
    { name: 'prev.bg', value: bg },
  ],
  issues: [],
  media: [],
  render: null,
});
// Re-pinned on purpose (polish 2026-11-26, finding 4.6, ruling 5: "the page itself still fetches
// nothing off-chain; the reader clicks once, the image loads in the page; the choice is not
// remembered"): the media column is the plate that says where the image is, at its left edge, over
// the picture's own well holding the one control that loads it; Omiga's page is one quiet way
// onward under it (it was a filled "View image ↗" button over three centred lines, the page's only
// centred text). The plate itself is pinned in __tests__/components/off-chain-picture.test.tsx.
it('presents Bitcoin media as the plate that says where the image is, fetching nothing', () => {
  const fetchSpy = vi.spyOn(globalThis, 'fetch');
  const { container } = render(
    <ObjectMedia
      // a DOB, whose content is its DNA (an image/png content would be drawn from CKB: READ-M M2)
      object={{ ...object, contentType: 'dob/0' }}
      contentHex="0x00"
      decoded={namedBy(`btcfs://${txid}i0`)}
    />
  );
  // OB-2: browsers cannot open btcfs://; the inscription is read on its Bitcoin transaction.
  const inscription = screen.getByRole('link', {
    name: 'Bitcoin tx 0bfb6dd6b0…f15719 · inscription i0 ↗',
  });
  expect(inscription).toHaveAttribute('href', `https://mempool.space/tx/${txid}`);
  expect(inscription).toHaveAttribute('target', '_blank');
  expect(inscription).toHaveAttribute('rel', 'noopener noreferrer');
  const caption = inscription.closest('figcaption')!;
  expect(caption).toHaveTextContent(/^Its image is not on CKB: it is a Bitcoin inscription,/);
  expect(caption).toHaveClass('text-text', 'text-small', 'max-w-measure');
  expect(caption.closest('[class*="text-center"]')).toBeNull();
  // the one control, in the picture's well, over the words
  const load = screen.getByRole('button', { name: 'Load the image' });
  expect(load.closest('[data-picture-frame]')).not.toBeNull();
  expect(load.compareDocumentPosition(caption) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // Omiga's page, a quiet way onward after the plate (lane U follow-up's link, no longer a button)
  const omiga = screen.getByRole('link', { name: 'Omiga’s page for it ↗' });
  expect(omiga).toHaveAttribute(
    'href',
    'https://omiga.io/info/dobs/0x303e7b5e16db979e24e79690a8f3a3436cffd00e8c60b40e067db097136cc998'
  );
  expect(omiga).toHaveClass('text-jade');
  expect(omiga).not.toHaveClass('bg-jade');
  expect(screen.queryByRole('link', { name: 'View image ↗' })).toBeNull();
  // nothing fetched, nothing drawn, before the click
  expect(container.querySelector('img')).toBeNull();
  expect(fetchSpy).not.toHaveBeenCalled();
  fetchSpy.mockRestore();
});
it('centres the class mark in a square placeholder when nothing renders here, Omiga after it', () => {
  render(
    <ObjectMedia object={{ ...object, mediaProfile: undefined } as never} contentHex={null} />
  );
  const frame = screen.getByRole('figure', { name: 'No picture shown here' });
  // re-pinned on purpose (sixth round, closing C1): a square from md up, beside the facts; on a
  // phone as tall as its words, before the facts' turn (a 300 px dark square stood there)
  expect(frame).toHaveClass('md:aspect-square', 'justify-center', 'items-center');
  expect(frame).not.toHaveClass('aspect-square');
  expect(frame.querySelector('[data-class="objects"]')).not.toBeNull();
  expect(frame).toHaveTextContent('No renderable media available.');
  const omiga = screen.getByRole('link', { name: 'Omiga’s page for it ↗' });
  expect(frame).not.toContainElement(omiga);
  expect(frame.compareDocumentPosition(omiga)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(screen.queryByRole('button')).toBeNull();
});
it('keeps Omiga’s link under a picture that renders here', () => {
  const { container } = render(
    <ObjectMedia
      object={{ ...object, mediaProfile: { tier: 'pure_ckb', sources: [], issues: [] } }}
      contentHex="0x89504e47"
    />
  );
  expect(container.querySelector('img')).not.toBeNull();
  const omiga = screen.getByRole('link', { name: 'Omiga’s page for it ↗' });
  expect(container.querySelector('img')!.compareDocumentPosition(omiga)).toBe(
    Node.DOCUMENT_POSITION_FOLLOWING
  );
  expect(screen.queryByRole('button', { name: 'Load the image' })).toBeNull();
});
it('leaves the Omiga link out when asked (omigaLink={false})', () => {
  render(
    <ObjectMedia
      object={{ ...object, mediaProfile: undefined } as never}
      contentHex={null}
      omigaLink={false}
    />
  );
  expect(screen.queryByRole('link', { name: /Omiga/ })).toBeNull();
});
it('does not label pending composition as pure CKB', () => {
  render(
    <ObjectMedia
      object={{ ...object, mediaProfile: { tier: 'decode_pending', sources: [], issues: [] } }}
      contentHex={null}
    />
  );
  expect(screen.getByText(/awaiting DOB execution/)).toBeInTheDocument();
  expect(screen.queryByText('Pure CKB')).not.toBeInTheDocument();
});
it('parses BTCFS inscription URIs strictly (OB-2)', () => {
  expect(parseBtcfsUri(`btcfs://${txid}i0`)).toEqual({ txid, index: 0 });
  expect(parseBtcfsUri(`btcfs://${txid.toUpperCase()}i12`)).toEqual({ txid, index: 12 });
  for (const uri of [
    'btcfs://abc123i0',
    `btcfs://${txid}`,
    `btcfs://${txid}i`,
    `btcfs://${txid}i01`,
    `btcfs://${txid}i-1`,
    `btcfs://0x${txid}i0`,
    `ord://${txid}i0`,
    `btcfs://${txid}i0/extra`,
    `btcfs://${txid}i99999999999999999999`,
  ])
    expect(parseBtcfsUri(uri)).toBeNull();
  expect(bitcoinTxHref(txid, 'mainnet')).toBe(`https://mempool.space/tx/${txid}`);
  expect(bitcoinTxHref(txid, 'testnet')).toBeNull();
  expect(() => bitcoinTxHref(`0x${txid}`, 'mainnet')).toThrow('Invalid Bitcoin txid');
  // The type script hash is our API's own computed value: a bad one is our invariant violation.
  expect(() => omigaDobHref('0x1234', 'mainnet')).toThrow('Invalid spore type script hash');
});
it('shows a malformed minted BTCFS reference as plain text, never a link or a crash', () => {
  // Anyone can mint spore content; a bad URI there must not take the object page down.
  const malformed = 'btcfs://abc123i0';
  render(
    <ObjectMedia
      object={{
        ...object,
        mediaProfile: {
          tier: 'btc_ckb',
          sources: [
            { uri: malformed, scheme: 'btcfs', sourceLocation: 'DNA', dependencyTier: 'btc_ckb' },
            {
              uri: `btcfs://${txid}i1`,
              scheme: 'btcfs',
              sourceLocation: 'DNA',
              dependencyTier: 'btc_ckb',
            },
          ],
          issues: [],
        },
      }}
      contentHex={null}
    />
  );
  expect(screen.getAllByText(malformed).length).toBeGreaterThan(0);
  expect(screen.getByText('Not a recognisable btcfs inscription reference.')).toBeInTheDocument();
  expect(screen.queryByRole('link', { name: /abc123/ })).not.toBeInTheDocument();
  expect(
    screen.getByRole('link', { name: 'Bitcoin tx 0bfb6dd6b0…f15719 · inscription i1 ↗' })
  ).toHaveAttribute('href', `https://mempool.space/tx/${txid}`);
});
// PB-15 (UI review 2026-11-14): with many content references the box printed every raw btcfs://
// URI, centred, before "View image ↗", and a phone's first screen ended inside the hex. The plate
// names the picture's reference; the further references are in the "Media dependencies"
// disclosure that follows it, each with its inscription reading (link or note), so nothing is
// dropped. Re-pinned on purpose (polish 2026-11-26, 4.6): the plate's control and words.
it('names the picture’s reference on the plate, the rest in the disclosure (PB-15)', () => {
  const later = `btcfs://${'ab'.repeat(32)}i3`;
  const malformed = 'btcfs://abc123i0';
  render(
    <ObjectMedia
      object={{
        ...object,
        mediaProfile: {
          tier: 'btc_ckb',
          sources: [
            ...object.mediaProfile!.sources,
            { uri: later, scheme: 'btcfs', sourceLocation: 'DNA', dependencyTier: 'btc_ckb' },
            { uri: malformed, scheme: 'btcfs', sourceLocation: 'DNA', dependencyTier: 'btc_ckb' },
          ],
          issues: [],
        },
      }}
      contentHex={null}
      decoded={namedBy(`btcfs://${txid}i0`)}
    />
  );
  const box = screen.getByRole('figure');
  const follows = (a: Node, b: Node) =>
    Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
  const inscription = within(box).getByRole('link', {
    // U-09 (re-pinned): the txid at the row size (it was 4…4)
    name: 'Bitcoin tx 0bfb6dd6b0…f15719 · inscription i0 ↗',
  });
  const load = within(box).getByRole('button', { name: 'Load the image' });
  expect(follows(load, inscription)).toBe(true);
  expect(within(box).queryByText(`btcfs://${txid}i0`)).toBeNull();
  // the further references are not on the plate
  expect(box).not.toHaveTextContent(later);
  expect(box).not.toHaveTextContent(malformed);
  expect(within(box).queryByText('Not a recognisable btcfs inscription reference.')).toBeNull();
  // they are in the disclosure that follows it, whole: URI and reading
  const details = screen.getByText(fullText('Media dependencies · 3 sources')).closest('details')!;
  expect(follows(box, details)).toBe(true);
  // the library's inner disclosure in tier 1 (lane cd-fixes-controls, the disclosure sweep): its
  // words at the control step, 13 px, and the reading ink; a reference's URI is a value, the
  // reading ink at 13 px; its scheme, location and tier the label at 12
  const words = details.querySelector('summary')!;
  expect(words).toHaveClass('text-small', 'text-text');
  expect(within(details).getByText(later).closest('ul')!.parentElement).toHaveClass(
    'text-small',
    'text-text'
  );
  expect(within(details).getByText(later)).toBeInTheDocument();
  expect(
    within(details).getByRole('link', { name: 'Bitcoin tx ababababab…ababab · inscription i3 ↗' })
  ).toHaveAttribute('href', `https://mempool.space/tx/${'ab'.repeat(32)}`);
  expect(within(details).getByText(malformed)).toBeInTheDocument();
  expect(
    within(details).getByText('Not a recognisable btcfs inscription reference.')
  ).toBeInTheDocument();
  // the picture's is read once, on the plate
  expect(screen.getAllByRole('link', { name: /inscription i0/ })).toHaveLength(1);
});
it('reads the btcfs scheme case-insensitively, as the indexer classifies it (#8)', () => {
  expect(parseBtcfsUri(`BTCFS://${txid.toUpperCase()}I3`)).toEqual({ txid, index: 3 });
  expect(bitcoinTxHref(txid, 'mainnet')).toBe(`https://mempool.space/tx/${txid}`);
  expect(omigaDobHref(object.typeScriptHash, 'testnet')).toBe(
    `https://test.omiga.io/info/dobs/${object.typeScriptHash}`
  );
});
// re-pinned on purpose (third fix round, READ-M3 M3-8 b): the object names its picture, so there is
// a plate on testnet to say it is not loaded (with no decoded traits there was none, and "no
// control" held of nothing)
it('follows the page network: no mainnet links from a testnet object (#8)', () => {
  const { container } = render(
    <MemoryRouter initialEntries={['/testnet/objects/x']}>
      <Routes>
        <Route
          path="/:network/*"
          element={
            <ObjectMedia object={object} contentHex={null} decoded={namedBy(`btcfs://${txid}i0`)} />
          }
        />
      </Routes>
    </MemoryRouter>
  );
  const plate = container.querySelector('[data-off-chain-picture]');
  expect(plate).not.toBeNull();
  expect(plate).toHaveTextContent(
    'The Bitcoin network of testnet inscriptions is not established, so it is not loaded here.'
  );
  // Which Bitcoin network testnet DOB inscriptions name is not established: no explorer link.
  expect(screen.getByRole('region', { name: 'Object media' })).toHaveTextContent(
    'Bitcoin tx 0bfb6dd6b0…f15719 · inscription i0'
  );
  expect(screen.queryByRole('link', { name: /Bitcoin tx/ })).not.toBeInTheDocument();
  expect(
    screen.getByText(/Bitcoin network of testnet inscriptions is not established/)
  ).toBeInTheDocument();
  // nothing to load from: no control (polish 2026-11-26, 4.6)
  expect(screen.queryByRole('button', { name: 'Load the image' })).toBeNull();
  expect(screen.getByRole('link', { name: 'Omiga’s page for it ↗' })).toHaveAttribute(
    'href',
    `https://test.omiga.io/info/dobs/${object.typeScriptHash}`
  );
});

// B3 round 3 (the lead's sweep for plain words cut in the middle): the inscription reading took
// break-all, so "inscription i0" was set "inscript / ion i0" in the media box at 390 and 1280, and
// the notice "Not a recognisable btcfs inscription reference." inherited it from its list item.
// Only a raw URI line breaks anywhere; a label or a sentence of words never takes break-all, own
// or inherited, and the reading's two units hold: "Bitcoin tx" with its id, "inscription i<n>".
it('keeps break-all to the raw URI lines; the readings and the notice break between words', () => {
  const malformed = 'btcfs://abc123i0';
  const { container } = render(
    <ObjectMedia
      object={{
        ...object,
        mediaProfile: {
          tier: 'btc_ckb',
          sources: [
            ...object.mediaProfile!.sources,
            { uri: malformed, scheme: 'btcfs', sourceLocation: 'DNA', dependencyTier: 'btc_ckb' },
          ],
          issues: [],
        },
      }}
      contentHex={null}
    />
  );
  const breaksAll = (el: Element) => Boolean(el.closest('.break-all'));
  // the raw URIs keep it
  const uris = [...screen.getAllByText(`btcfs://${txid}i0`), screen.getByText(malformed)];
  for (const uri of uris) expect(uri).toHaveClass('break-all');
  // the reading and the notice never take it, their own or a parent's
  const reading = screen.getByRole('link', { name: /inscription i0 ↗$/ });
  expect(breaksAll(reading)).toBe(false);
  const notice = screen.getByText('Not a recognisable btcfs inscription reference.');
  expect(breaksAll(notice)).toBe(false);
  // the words of each dependency's head line neither
  for (const head of screen.getAllByText(fullText(/^btcfs · /)))
    expect(breaksAll(head)).toBe(false);
  // the reading's units: "Bitcoin tx" with its id, and "inscription i0", each one NoBreak
  // re-pinned (lane C6's fix round): the two are the facts of one run, each unit in its box, the
  // dot after the first held to it
  const units = Array.from(
    reading.querySelectorAll(':scope > [data-facts] > [data-fact] > [data-nobreak]')
  ).map((u) => u.textContent);
  // re-pinned (lane C6's second fix round, T2): the dot inside the first unit, held to it
  expect(units).toEqual(['Bitcoin tx 0bfb6dd6b0…f15719 ·', 'inscription i0']);
  expect(reading).toHaveTextContent(/^Bitcoin tx 0bfb6dd6b0…f15719 · inscription i0 ↗$/);
  // the link's arrow is the last fact's, in its box: never a line of its own (lane C6's fix round:
  // the probe found "↗" alone on a line at 390, after the run's last box)
  const facts = [...reading.querySelectorAll(':scope > [data-facts] > [data-fact]')];
  expect(facts.map((f) => f.textContent!.replace(/\s+/g, ' '))).toEqual([
    'Bitcoin tx 0bfb6dd6b0…f15719 ·',
    'inscription i0 ↗',
  ]);
  expect(reading.lastChild).toBe(reading.querySelector('[data-facts]'));
  expect(container.querySelector('figure')).not.toBeNull();
});

// B3 round 4, task 2: a value of btcfs inscriptions joined by ';' (the 秦晖 collection's Source,
// which traitDisplay reads as "5 inscriptions") was "Not a recognisable btcfs inscription
// reference." here. It is read through the one path that decides what such a list is, one reading
// per inscription, each the existing label and explorer link; a list with an element that is not
// an inscription keeps the notice.
// Re-pinned on purpose (polish 2026-11-26, 4.6): a list as the first reference names no one
// picture, so the plate says so and offers no load; its readings are in the disclosure.
it('reads a ;-list of inscriptions one reading each, and keeps the notice for a broken list', () => {
  const second = 'cd'.repeat(32);
  const list = `btcfs://${txid}i0;btcfs://${second}i2`;
  const broken = `btcfs://${txid}i0;btcfs://not-one`;
  render(
    <ObjectMedia
      object={{
        ...object,
        mediaProfile: {
          tier: 'btc_ckb',
          sources: [
            {
              uri: list,
              scheme: 'btcfs',
              sourceLocation: 'dob_decoded_trait',
              dependencyTier: 'btc_ckb',
            },
            { uri: broken, scheme: 'btcfs', sourceLocation: 'DNA', dependencyTier: 'btc_ckb' },
          ],
          issues: [],
        },
      }}
      contentHex={null}
      decoded={namedBy(list)}
    />
  );
  const box = screen.getByRole('figure');
  expect(box).toHaveTextContent(
    'Its image is not on CKB: it points to 2 Bitcoin inscriptions, and none is named the picture.'
  );
  expect(within(box).queryByRole('button')).toBeNull();
  const details = screen.getByText(fullText('Media dependencies · 2 sources')).closest('details')!;
  expect(
    within(details).getByRole('link', { name: 'Bitcoin tx 0bfb6dd6b0…f15719 · inscription i0 ↗' })
  ).toHaveAttribute('href', `https://mempool.space/tx/${txid}`);
  expect(
    within(details).getByRole('link', { name: 'Bitcoin tx cdcdcdcdcd…cdcdcd · inscription i2 ↗' })
  ).toHaveAttribute('href', `https://mempool.space/tx/${second}`);
  expect(
    within(details).getByText('Not a recognisable btcfs inscription reference.')
  ).toBeInTheDocument();
});

// Fix round (READ-M M2): what the page draws from CKB comes before any source: the decoder's stored
// image (it ran on the chain's DNA and decoder) is drawn, beside a btcfs source the traits do not
// name as the picture; and a decoded DOB's own prev.bg names its picture before anything else.
it('draws the decoder’s stored image from CKB beside a btcfs source no trait names the picture', () => {
  const { container } = render(
    <ObjectMedia
      object={object}
      contentHex="0x00"
      decoded={{
        status: 'decoded',
        sporeId: object.sporeId,
        contentType: 'dob/0',
        dnaHex: '0x00',
        traits: [],
        issues: [],
        media: [
          { mediaType: 'image/png', size: 1, hash: 'x', step: 0, url: '/spore/objects/x/media/x' },
        ],
        render: null,
      }}
    />
  );
  expect(screen.queryByRole('button', { name: 'Load the image' })).toBeNull();
  expect(container.querySelector('img')).not.toBeNull();
  const named = render(
    <ObjectMedia
      object={object}
      contentHex="0x00"
      decoded={{
        status: 'decoded',
        sporeId: object.sporeId,
        contentType: 'dob/0',
        dnaHex: '0x00',
        traits: [
          { name: 'prev.type', value: 'image' },
          { name: 'prev.bg', value: `btcfs://${txid}i0` },
        ],
        issues: [],
        media: [
          { mediaType: 'image/png', size: 1, hash: 'x', step: 0, url: '/spore/objects/x/media/x' },
        ],
        render: null,
      }}
    />
  );
  expect(
    within(named.container).getByRole('button', { name: 'Load the image' })
  ).toBeInTheDocument();
});

// Second fix round (READ-M2 M2-10): four Nervape collections (543 objects in the sample) name their
// picture by prev.bg at a ckbfs:// address: it is on CKB, and this page does not draw it; the box
// says so (it read "No renderable media available.").
it('says where a picture on CKB at a ckbfs:// address is, which this page does not draw', () => {
  render(
    <ObjectMedia
      object={{
        ...object,
        contentType: 'dob/0',
        mediaProfile: { tier: 'pure_ckb', sources: [], issues: [] },
      }}
      contentHex="0x00"
      decoded={namedBy('ckbfs://ab12cd34i0')}
    />
  );
  const box = screen.getByRole('figure');
  expect(box).toHaveTextContent(
    // re-pinned on purpose (third fix round, READ-M3 M3-8 f): a trait names the address; the page
    // has read no such cell ("Its image is on CKB, at …" stated it as fact)
    'It names its image at ckbfs://ab12cd34i0, a file on CKB, which this page does not draw.'
  );
  expect(box).not.toHaveTextContent('No renderable media available.');
});

// Third fix round (READ-M3 M3-4): an IMAGE trait anyone can write does not freeze the page. A text
// of 1 MB that opens an SVG and goes on `<image <image …` ran the layer expression for about half a
// minute in render; it is read by the XML parser on a bounded text, and said where it cannot be.
it('draws the media column at once for a 1 MB adversarial IMAGE trait, saying it cannot read it', () => {
  const huge = `<svg xmlns="http://www.w3.org/2000/svg" ` + '<image '.repeat(150_000);
  const t0 = performance.now();
  render(
    <ObjectMedia
      object={{
        ...object,
        contentType: 'dob/1',
        mediaProfile: { tier: 'pure_ckb', sources: [], issues: [] },
      }}
      contentHex="0x00"
      decoded={{ ...namedBy('ipfs://unused'), traits: [{ name: 'IMAGE', value: huge }] }}
    />
  );
  expect(performance.now() - t0).toBeLessThan(3000);
  expect(screen.getByRole('figure')).toHaveTextContent(
    'This page cannot read the picture’s layers: its IMAGE trait is longer than this page reads (262,144 characters).'
  );
});

it('says an IMAGE trait that is no well-formed SVG, and draws no layer of it', () => {
  render(
    <ObjectMedia
      object={{
        ...object,
        contentType: 'dob/1',
        mediaProfile: { tier: 'pure_ckb', sources: [], issues: [] },
      }}
      contentHex="0x00"
      decoded={{
        ...namedBy('ipfs://unused'),
        traits: [
          {
            name: 'IMAGE',
            value: `<svg xmlns="http://www.w3.org/2000/svg"><image href="btcfs://${'a'.repeat(64)}i0"></svg>`,
          },
        ],
      }}
    />
  );
  expect(screen.getByRole('figure')).toHaveTextContent(
    'This page cannot read the picture’s layers: its IMAGE trait is not well-formed SVG.'
  );
  expect(screen.queryByRole('button')).toBeNull();
});

// Third fix round (READ-M3 M3-5), and the fourth (READ-M4 M4-7): re-pinned on purpose. One error
// handler for the three previews, each with its own true sentence, in a placeholder of the
// preview's own size (the column does not jump when the error comes: measured in Chrome, the
// hand-back), with no broken-image mark and no tilt or glow around nothing; on both previews (the
// flat one and the fully on-chain one with its tilt). The placeholder was the page's square figure.
describe('a picture on CKB that a browser does not draw', () => {
  const hexOf = (text: string) =>
    '0x' +
    Array.from(new TextEncoder().encode(text), (b) => b.toString(16).padStart(2, '0')).join('');
  const undrawn = (alt: string, sentence: string) => {
    const img = screen.getByRole('img', { name: alt });
    expect(img).toHaveClass('h-80', 'w-80');
    fireEvent.error(img);
    expect(screen.queryByRole('img', { name: alt })).toBeNull();
    const figure = screen.getByRole('figure', { name: 'No picture shown here' });
    expect(figure).toHaveTextContent(sentence);
    // the preview's own size, in its frame; no tilt surface or glow left around the sentence
    expect(figure).toHaveClass('h-80', 'w-80');
    expect(document.querySelector('.preview-ambient-glow')).toBeNull();
    expect(document.querySelector('[style*="perspective"]')).toBeNull();
  };
  for (const tier of ['pure_ckb', 'unknown'] as const) {
    const where = tier === 'pure_ckb' ? 'on-chain' : 'flat';
    it(`says an SVG content a browser does not draw, on the ${where} preview`, () => {
      render(
        <ObjectMedia
          object={{
            ...object,
            contentType: 'image/svg+xml',
            mediaProfile: { tier, sources: [], issues: [] },
          }}
          contentHex={hexOf('<svg><rect width="1" height="1"/></svg>')}
        />
      );
      if (tier === 'pure_ckb')
        expect(document.querySelector('.preview-ambient-glow')).not.toBeNull();
      undrawn(
        'Spore SVG preview',
        'Its content is an SVG on CKB that a browser does not draw as an image.'
      );
    });
    it(`says a text content holding an SVG a browser does not draw, on the ${where} preview`, () => {
      render(
        <ObjectMedia
          object={{
            ...object,
            contentType: 'text/plain',
            mediaProfile: { tier, sources: [], issues: [] },
          }}
          contentHex={hexOf('{"art": "<svg><rect/></svg>"}')}
        />
      );
      undrawn(
        'Spore SVG preview',
        'Its content holds an SVG on CKB that a browser does not draw as an image.'
      );
    });
    it(`says an image content a browser does not draw, on the ${where} preview`, () => {
      render(
        <ObjectMedia
          object={{
            ...object,
            contentType: 'image/png',
            mediaProfile: { tier, sources: [], issues: [] },
          }}
          contentHex="0x89504e470d0a1a0a00"
        />
      );
      undrawn(
        'Spore content preview',
        'Its content is an image/png file on CKB that a browser does not draw.'
      );
    });
    it(`says the site’s render of a decoded DOB that did not draw, on the ${where} preview`, () => {
      render(
        <ObjectMedia
          object={{
            ...object,
            contentType: 'dob/0',
            mediaProfile: { tier, sources: [], issues: [] },
          }}
          contentHex="0x00"
          decoded={{
            ...namedBy('ipfs://unused'),
            traits: [],
            render: { mediaType: 'image/svg+xml', url: '/spore/objects/x/render' },
          }}
        />
      );
      undrawn(
        'Spore decoded media preview',
        'This site’s render of its decoded DOB did not draw as an image.'
      );
    });
  }
});

// Third fix round (READ-M3 M3-8 a): READ-M M2's first case, drawn. An on-chain SVG whose root names
// the xlink namespace: the indexer lists the namespace, found in its text, as a payload_text source
// of http; the page draws the SVG from CKB and says nothing of a file on a web server.
it('draws an on-chain SVG whose text names a URI, with no plate', () => {
  const svg =
    '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><rect width="9" height="9"/></svg>';
  const hex =
    '0x' +
    Array.from(new TextEncoder().encode(svg), (b) => b.toString(16).padStart(2, '0')).join('');
  const { container } = render(
    <ObjectMedia
      object={{
        ...object,
        contentType: 'image/svg+xml',
        mediaProfile: {
          tier: 'centralized_mixture',
          sources: [
            {
              uri: 'http://www.w3.org/1999/xlink',
              scheme: 'http',
              sourceLocation: 'payload_text',
              dependencyTier: 'centralized_mixture',
            },
          ],
          issues: [],
        },
      }}
      contentHex={hex}
    />
  );
  expect(screen.getByRole('img', { name: 'Spore SVG preview' })).toBeInTheDocument();
  expect(container.querySelector('[data-off-chain-picture]')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Load the image' })).toBeNull();
  expect(container.textContent).not.toMatch(/www\.w3\.org.*not on CKB|not on CKB/);
});

// Fourth fix round (READ-M4 M4-5): an IMAGE whose only addresses name no file (empty, blank,
// scheme-less) has no layer off CKB: the page draws what it can from CKB, here the API's render of
// the decoded DOB (it read "Its image is not on CKB: it is a file outside CKB, ." and drew nothing).
it('draws the render from CKB for an IMAGE whose addresses name no file', () => {
  render(
    <ObjectMedia
      object={{
        ...object,
        contentType: 'dob/1',
        mediaProfile: { tier: 'pure_ckb', sources: [], issues: [] },
      }}
      contentHex="0x00"
      decoded={{
        ...namedBy('ipfs://unused'),
        traits: [
          {
            name: 'IMAGE',
            value:
              '<svg xmlns="http://www.w3.org/2000/svg"><image href=""/><image href="a.png"/></svg>',
          },
        ],
        render: { mediaType: 'image/svg+xml', url: '/spore/objects/x/render' },
      }}
    />
  );
  expect(screen.getByRole('img', { name: 'Spore decoded media preview' })).toBeInTheDocument();
  expect(document.querySelector('[data-off-chain-picture]')).toBeNull();
});

// Fifth round (READ-M5 M5-5): one rule for a part the page does not read. An SVG whose only part off
// CKB is a <use> (which an SVG drawn as an image does not draw) is drawn from CKB, here the API's
// render, with the part it does not draw said; it read "a file outside CKB, btcfs://…" and drew
// nothing.
it('draws from CKB a picture whose only part off CKB is a <use>, saying the part', () => {
  render(
    <ObjectMedia
      object={{
        ...object,
        contentType: 'dob/1',
        mediaProfile: { tier: 'pure_ckb', sources: [], issues: [] },
      }}
      contentHex="0x00"
      decoded={{
        ...namedBy('ipfs://unused'),
        traits: [
          {
            name: 'IMAGE',
            value: `<svg xmlns="http://www.w3.org/2000/svg"><use href="btcfs://${txid}i0"/></svg>`,
          },
        ],
        render: { mediaType: 'image/svg+xml', url: '/spore/objects/x/render' },
      }}
    />
  );
  expect(screen.getByRole('img', { name: 'Spore decoded media preview' })).toBeInTheDocument();
  expect(document.querySelector('[data-off-chain-picture]')).toBeNull();
  expect(screen.getByRole('region', { name: 'Object media' })).toHaveTextContent(
    'Its SVG has 1 part drawn by <use> from off CKB, which this page does not draw.'
  );
  expect(screen.getByRole('region', { name: 'Object media' }).textContent).not.toMatch(
    /outside CKB/
  );
});

// Fifth round (READ-M5): the decoder's own stored image that does not draw is said as itself, not
// as "this site's render" (each preview its true sentence).
it('says the decoder’s stored image that did not draw as that image', () => {
  render(
    <ObjectMedia
      object={{
        ...object,
        contentType: 'dob/0',
        mediaProfile: { tier: 'unknown', sources: [], issues: [] },
      }}
      contentHex="0x00"
      decoded={{
        ...namedBy('ipfs://unused'),
        traits: [],
        media: [
          {
            mediaType: 'image/png',
            size: 9,
            hash: '0x00',
            step: 1,
            url: '/spore/objects/x/media/1',
          },
        ],
        render: null,
      }}
    />
  );
  fireEvent.error(screen.getByRole('img', { name: 'Spore decoded media preview' }));
  expect(screen.getByRole('figure', { name: 'No picture shown here' })).toHaveTextContent(
    'The image its DOB’s decoder stored did not draw.'
  );
});
