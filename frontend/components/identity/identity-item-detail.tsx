'use client';
import { queryOptions, useQuery } from '@tanstack/react-query';
import type { FirstReads } from '@/lib/first-reads';
import type {
  CursorPaginatedResponse,
  MnftItemActivity,
  CollectionItem,
  CollectionItemDetail,
  DotbitBitCellRef,
} from '@/lib/api';
import { isNotFoundApiError } from '@/lib/api';
import { createdTime } from '@/lib/created-time';
import { isBadRequestApiError } from '@/lib/api-errors';
import { normalizeAssetId } from '@/lib/asset-utils';
import { askIdentityReads, CanonicalIdentityDetail } from '@/components/asset/identity-detail';
import { AssetDetailShell } from '@/components/asset/detail-shell';
import { DetailSkeletonPage } from '@/components/ui/detail-skeleton';
import { NotFoundPage } from '@/components/not-found-page';
import { ReadFailure } from '@/components/read-failure';
import { retryTransientOnly } from '@/lib/query-client';
import { ITEM_PROTOCOL_FAMILY } from '@/components/asset/protocol-read-note';
export interface IdentityItemDetailConfig {
  standard: 'dotbit' | 'did_ckb' | 'bit_cell';
  /** `.bit` details also carry `bitCells` (contracts L3; null while not derived). */
  fetchDetail: (
    identityId: string
  ) => Promise<CollectionItemDetail & { bitCells?: DotbitBitCellRef[] | null }>;
  detailEndpoint: (identityId: string) => string;
  fetchActivities: (
    identityId: string,
    params: { limit: number; cursor?: string }
  ) => Promise<CursorPaginatedResponse<MnftItemActivity>>;
  labels: {
    standardDisplay: string;
    nameLabel: string;
    idLabel: string;
    backLabel: string;
    backHref: string;
    defaultTitle: string;
    notFoundMsg: string;
    showExpiry: boolean;
    showVisualization?: boolean;
  };
}

interface Props {
  config: IdentityItemDetailConfig;
  identityId: string;
}
/**
 * A `.bit` detail always carries `bitCells` (contracts L3): the list, or null while the indexer has
 * not derived the index (then the page says nothing of them). A response without the key is wrong.
 */
function dotbitBitCells(item: CollectionItem & { bitCells?: DotbitBitCellRef[] | null }) {
  if (item.bitCells === undefined) throw new Error(`.bit ${item.nftId}: detail has no bitCells`);
  return item.bitCells;
}

export function IdentityItemDetail({ config, identityId }: Props) {
  const id = normalizeAssetId(identityId);
  return <ScopedIdentity key={id} config={config} identityId={id} />;
}
/** An identity item's detail, by its standard's fetcher. */
const itemDetailQuery = (config: IdentityItemDetailConfig, identityId: string) =>
  queryOptions({
    queryKey: [`${config.standard}-item-detail`, identityId] as const,
    queryFn: () => config.fetchDetail(identityId),
    retry: retryTransientOnly,
  });

/** The identity's item protocol, as `/protocol-reads` names it (lane U). */
const STANDARD_FAMILY: Record<IdentityItemDetailConfig['standard'], string> = {
  dotbit: ITEM_PROTOCOL_FAMILY.dotbit,
  bit_cell: ITEM_PROTOCOL_FAMILY.bitCell,
  did_ckb: ITEM_PROTOCOL_FAMILY.didCkb,
};

/** The identity's kind, as its standard names it. */
const identityKindOf = (standard: IdentityItemDetailConfig['standard']) =>
  standard === 'did_ckb' ? 'did' : standard === 'bit_cell' ? 'bit-cell' : 'dotbit';

/**
 * The reads an identity item page's first draw waits for (lane A3: warmed by its route before the
 * navigation commits): the item's detail, then its identity's protocol, versions and servers.
 */
export function identityItemFirstReads(config: IdentityItemDetailConfig): FirstReads {
  return async ({ identityId = '' }, warm) => {
    const item = await warm.ask(itemDetailQuery(config, normalizeAssetId(identityId)));
    if (item !== undefined)
      await askIdentityReads(identityKindOf(config.standard), item.nftId, warm);
  };
}

function ScopedIdentity({ config, identityId }: Props) {
  const detail = useQuery(itemDetailQuery(config, identityId));
  const item = detail.data;
  if (!item && isNotFoundApiError(detail.error)) {
    return (
      <NotFoundPage
        entity={{
          kind: 'identity',
          identifier: identityId,
          checkedEndpoint: config.detailEndpoint(identityId),
          itemProtocols: [STANDARD_FAMILY[config.standard]],
        }}
      />
    );
  }
  if (!item && isBadRequestApiError(detail.error))
    return <NotFoundPage notAnId={{ kind: 'identity', reason: detail.error.apiMessage }} />;
  if (!item) {
    if (!detail.error) return <DetailSkeletonPage />;
    return (
      <AssetDetailShell
        title={config.labels.defaultTitle}
        kind="identities"
        breadcrumb={[{ label: config.labels.backLabel, href: config.labels.backHref }]}
      >
        <ReadFailure what="identity" error={detail.error} />
      </AssetDetailShell>
    );
  }
  return (
    <CanonicalIdentityDetail
      kind={identityKindOf(config.standard)}
      id={item.nftId}
      title={item.name ?? config.labels.defaultTitle}
      isLive={item.isLive}
      createdAtBlock={item.createdAtBlock}
      error={detail.error}
      bitCells={config.standard === 'dotbit' ? dotbitBitCells(item) : undefined}
      // a `.bit` account's registration is its item's, what the stored row has; none where the
      // item carries no `registeredAt`
      registeredAt={config.standard === 'dotbit' ? (item.registeredAt ?? null) : undefined}
      // its creating block's own time, what "date · #block" says, as the list row does (READ-L L11)
      createdBlockTimestamp={
        config.standard === 'dotbit'
          ? createdTime(item.createdBlockTimestamp, `.bit account ${item.nftId}`)
          : undefined
      }
      // a `.bit` account no witness has named: the head names it by its id
      namelessId={config.standard === 'dotbit' && item.name === null ? item.nftId : undefined}
      // an identity this explorer has not read since a block (lane U)
      unread={item.unread}
    />
  );
}
