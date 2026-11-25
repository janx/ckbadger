'use client';
import { useQuery } from '@tanstack/react-query';
import type {
  CursorPaginatedResponse,
  MnftItemActivity,
  CollectionItem,
  DotbitBitCellRef,
} from '@/lib/api';
import { isNotFoundApiError } from '@/lib/api';
import { isBadRequestApiError } from '@/lib/api-errors';
import { normalizeAssetId } from '@/lib/asset-utils';
import { CanonicalIdentityDetail } from '@/components/asset/identity-detail';
import { AssetDetailShell } from '@/components/asset/detail-shell';
import { DetailSkeletonPage } from '@/components/ui/detail-skeleton';
import { NotFoundPage } from '@/components/not-found-page';
import { ReadFailure } from '@/components/read-failure';
import { retryTransientOnly } from '@/lib/query-client';
export interface IdentityItemDetailConfig {
  standard: 'dotbit' | 'did_ckb' | 'bit_cell';
  /** `.bit` details also carry `bitCells` (contracts L3; null while not derived). */
  fetchDetail: (
    identityId: string
  ) => Promise<CollectionItem & { bitCells?: DotbitBitCellRef[] | null }>;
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
    recycledMsg: string;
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
function ScopedIdentity({ config, identityId }: Props) {
  const detail = useQuery({
    queryKey: [`${config.standard}-item-detail`, identityId],
    queryFn: () => config.fetchDetail(identityId),
    retry: retryTransientOnly,
  });
  const item = detail.data;
  if (!item && isNotFoundApiError(detail.error)) {
    return (
      <NotFoundPage
        entity={{
          kind: 'identity',
          identifier: identityId,
          checkedEndpoint: config.detailEndpoint(identityId),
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
      kind={
        config.standard === 'did_ckb'
          ? 'did'
          : config.standard === 'bit_cell'
            ? 'bit-cell'
            : 'dotbit'
      }
      id={item.nftId}
      title={item.name ?? config.labels.defaultTitle}
      isLive={item.isLive}
      createdAtBlock={item.createdAtBlock}
      error={detail.error}
      bitCells={config.standard === 'dotbit' ? dotbitBitCells(item) : undefined}
      // a `.bit` account's registration is its item's, what the stored row has; none where the
      // item carries no `registeredAt`
      registeredAt={config.standard === 'dotbit' ? (item.registeredAt ?? null) : undefined}
      // a `.bit` account no witness has named: the head names it by its id
      namelessId={config.standard === 'dotbit' && item.name === null ? item.nftId : undefined}
    />
  );
}
