import type {
  ItemCellVersion,
  ItemCellVersions,
  ItemProtocol,
  ItemVersionCreatedBy,
} from '@/lib/api';

/**
 * What made a version, as the versions route states it (fix round, READ-M M4): the action the
 * indexer recorded for the transaction that created it, a self action unless said otherwise.
 */
export const madeBy = (
  action: string,
  over: Partial<ItemVersionCreatedBy> = {}
): ItemVersionCreatedBy => ({
  itemId: '0x',
  action,
  protocolActions: [],
  ringRelink: null,
  actedOn: 'self',
  versionDiff: null,
  neighbourActions: [],
  ...over,
});

/** Versions from cells, each with what made it: one action (or statement) a cell, in order. */
export function versionsOf(
  cells: readonly ItemCellVersion[],
  made: readonly (string | ItemVersionCreatedBy)[]
): ItemCellVersions {
  if (made.length !== cells.length)
    throw new Error(
      `versionsOf: ${cells.length} cells, ${made.length} statements of what made them`
    );
  const data = cells.map((cell, i) => {
    const by = made[i];
    return { ...cell, createdBy: typeof by === 'string' ? madeBy(by) : by };
  });
  return { data, total: data.length };
}

/**
 * What made the first version of an item of each protocol, as the indexer records it: a mint, the
 * item's own protocol action with it where its protocol has them (a `.bit` account's registration,
 * a `.cell` name's).
 */
export const FIRST_MADE = {
  spore: madeBy('mint'),
  'm-nft': madeBy('mint'),
  bit_cell: madeBy('mint'),
  did_ckb: madeBy('mint'),
  dotbit: madeBy('mint', { protocolActions: ['dotbit:confirm_proposal'] }),
  dotcell: madeBy('mint', { protocolActions: ['register'] }),
} as const satisfies Record<ItemProtocol['kind'], ItemVersionCreatedBy>;

/** A protocol producer's versions as the versions route serves them: one version, a mint. */
export function versionsOfProtocol(protocol: ItemProtocol): ItemCellVersions {
  return versionsOf(
    protocol.versions.map((v) => v.cell),
    protocol.versions.map((_, i) => {
      if (i > 0) throw new Error(`${protocol.itemId}: say what made version ${i + 1}`);
      return FIRST_MADE[protocol.kind];
    })
  );
}

/**
 * An m-NFT token's versions from its protocol answer, each with what the route states for it: a
 * cell the class issued is a mint, a cell handed on from the version before it a transfer, with the
 * route's `versionDiff` (the lock and the data compared; READ-M2 M2-1).
 */
export function mnftVersionsOf(
  protocol: Extract<ItemProtocol, { kind: 'm-nft' }>
): ItemCellVersions {
  const cells = protocol.versions.map((v) => v.cell);
  return versionsOf(
    cells,
    cells.map((cell, i) =>
      i > 0 && cells[i - 1].consumedByTx === cell.txHash
        ? madeBy('transfer', {
            versionDiff: {
              ownerChanged: cells[i - 1].ownerLockHash !== cell.ownerLockHash,
              dataChanged: cells[i - 1].dataHash !== cell.dataHash,
            },
          })
        : 'mint'
    )
  );
}
