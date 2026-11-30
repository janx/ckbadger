// Lane L3 fix round (2): every m-NFT token a feed row named linked to `/objects/<its id>`, a
// 28-byte id the object route refuses ("NOT AN ID · 400 … an object id is 64 hex digits (a Spore
// or a cluster) or 48 (an m-NFT class)"), on the global feed, an m-NFT class's own feed and an
// address's. A token's page is `/objects/mnft/<id>`, where the class's own list links it.
// Re-pinned on purpose (fix round 3, READ-L3 L3-3): the page of every item is now the one builder's
// (`itemPageHref`, from what the API says of the item, `itemDeltaPage`), which every place that
// links an item calls; an object the API cannot name yet (a pool row's, `role: null`) is text. The
// title "the one builder of a token's address" claimed it before it was one. The row below is a live one (block
// 20,183,370, transaction 0x81e66dcc…cc30f721, an OMNI Lock moving thirteen m-NFT tokens): its
// parties and its first two token deltas as the route sent them.
import { render } from '@/__tests__/utils/test-utils';
import { ActivityRow } from '@/components/activity/activity-row';
import { itemPageHref } from '@/lib/detail-routes';
import { activityRead, type WrittenParty } from '@/__tests__/utils/activity-read';
import type { ItemDelta } from '@/lib/api';

const TOKEN = '0x34d5b504e5b30b88843462146da44a92be0ed083000000020000009c';
const OTHER = '0x34d5b504e5b30b88843462146da44a92be0ed0830000000100000059';
const delta = (
  objectId: string,
  tokenIndex: number,
  delta: 1 | -1,
  role: 'mnft_token' | null
): ItemDelta => ({
  kind: 'object',
  objectId,
  delta,
  collection: { id: objectId.slice(0, 50), name: null },
  class: 'object',
  composition: null,
  role,
  tokenIndex,
});
const party = (over: Partial<WrittenParty>): WrittenParty => ({
  address: null,
  lockHash: null,
  lockHashPrefix: null,
  lockKind: 'OMNI Lock',
  roles: [],
  ckbDelta: '0',
  usedDelta: '0',
  tags: 2,
  sent: false,
  itemDeltas: [],
  ...over,
});

/** The live row; `role: null` is how a pool row states an object the store does not hold yet. */
const liveRow = (role: 'mnft_token' | null = 'mnft_token') =>
  activityRead({
    txHash: '0x81e66dcc30d0786156affd0c73cc68336fd538d1b1f9684aff32b9e8cc30f721',
    blockNumber: 20_183_370,
    txIndex: 3,
    timestamp: '1786961798625',
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [
      {
        typeCodeHash: '0x2b24f0d644ccbdd77bbf86b27c8cca02efa0ad051e447c212636d9ee7acaaec9',
        typeHashType: 'type',
        scriptName: 'm-NFT',
        scriptNameBy: null,
      },
    ],
    participants: [
      party({
        address:
          'ckb1qzdcr9un5ezx8tkh03s46m9jymh22jruelq8svzr5krj2nx69dhjvqgyy5cgcwsnwm3p00pl54chwjwv9wf0jaqkqq3dy472',
        lockHash: '0x435d18091b8d0f57e74fb7d6dea7801773932fe9173f2580bcc9ffd35f00394a',
        ckbDelta: '-175600003662',
        usedDelta: '-175500000000',
        tags: 258,
        sent: true,
        itemDeltas: [delta(TOKEN, 156, -1, role), delta(OTHER, 89, -1, role)],
      }),
      party({
        address:
          'ckb1qzdcr9un5ezx8tkh03s46m9jymh22jruelq8svzr5krj2nx69dhjvqgyf3xrr4tz0d3ayktr25km2jjv4psz5nc7qqfd5xph',
        lockHash: '0xbc63a9fc5416d50bfebeacf627c6cbeac4aca7b5f581886c461ee02a8ab6fbe9',
        ckbDelta: '175600000000',
        usedDelta: '175500000000',
        itemDeltas: [delta(TOKEN, 156, 1, role), delta(OTHER, 89, 1, role)],
      }),
    ],
  });

describe('an m-NFT token in a feed row links to its own page (fix round, 2)', () => {
  it('links each token to /objects/mnft/<id>, never to the object route that refuses its id', () => {
    const { container } = render(<ActivityRow activity={liveRow()} />);
    const hrefs = [...container.querySelectorAll('[data-role="participant"] a')]
      .map((a) => a.getAttribute('href')!)
      .filter((href) => href.includes('/objects/'));
    expect(hrefs).toEqual([TOKEN, OTHER, TOKEN, OTHER].map((id) => `/mainnet/objects/mnft/${id}`));
  });

  it('takes the token’s page from the one builder of an item’s page', () => {
    expect(itemPageHref({ kind: 'mnft-token', id: TOKEN })).toBe(`/objects/mnft/${TOKEN}`);
  });

  it('draws as text, no link, an object the API cannot name yet (a pool row’s, role null)', () => {
    const { container } = render(<ActivityRow activity={liveRow(null)} />);
    const hrefs = [...container.querySelectorAll('[data-role="participant"] a')]
      .map((a) => a.getAttribute('href')!)
      .filter((href) => href.includes('/objects/'));
    expect(hrefs).toEqual([]);
    expect(container.querySelector('[data-role="participant"]')).toHaveTextContent(/departed/);
  });
});
