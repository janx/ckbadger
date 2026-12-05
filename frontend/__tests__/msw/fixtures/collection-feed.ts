// The captured item-feed rows, as a collection feed serves them: each row gains the API's
// `collectionContext` (contracts.md · Lane R · R2, OB-C13) in exactly the documented shape.
import type {
  CollectionFeedActivity,
  CollectionFeedTransaction,
  CursorPaginatedResponse,
} from '@/lib/api';
import {
  itemActivityFeedProducer,
  itemTransactionsProducer,
} from '@/__tests__/msw/fixtures/item-producer';

const strip = <T extends { itemContext?: unknown }>({ itemContext: _, ...row }: T) => row;

export const collectionActivityFeedProducer = {
  ...itemActivityFeedProducer,
  // the captured row as a transfer some holder gained, and a copy of it one transaction later as
  // a cell remade under its lock: the route's two counts (lane M, READ-M4 M4-1)
  data: itemActivityFeedProducer.data.flatMap((row) => [
    {
      ...strip(row),
      collectionContext: {
        action: 'transfer' as const,
        minted: 0,
        burned: 0,
        transferred: 1,
        remadeSameLock: 0,
        updated: 0,
        unread: 0,
        items: [{ id: row.itemContext.itemId, change: 'transferred' as const }],
      },
    },
    {
      ...strip(row),
      txHash: `0x${'ab'.repeat(32)}`,
      txIndex: row.txIndex + 1,
      collectionContext: {
        action: 'remake' as const,
        minted: 0,
        burned: 0,
        transferred: 0,
        remadeSameLock: 1,
        updated: 0,
        unread: 0,
        items: [{ id: row.itemContext.itemId, change: 'remadeSameLock' as const }],
      },
    },
  ]),
} satisfies CursorPaginatedResponse<CollectionFeedActivity>;

export const collectionTransactionsProducer = {
  ...itemTransactionsProducer,
  data: itemTransactionsProducer.data.map((row) => ({
    ...strip(row),
    collectionContext: {
      action: 'mint',
      minted: 1,
      burned: 0,
      transferred: 0,
      remadeSameLock: 0,
      updated: 0,
      unread: 0,
      items: [{ id: row.itemContext.itemId, change: 'minted' }],
    },
  })),
} satisfies CursorPaginatedResponse<CollectionFeedTransaction>;
