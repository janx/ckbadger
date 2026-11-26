'use client';

import {
  IdentityItemDetail,
  identityItemFirstReads,
  type IdentityItemDetailConfig,
} from '@/components/identity/identity-item-detail';
import { api } from '@/lib/api';

const didCkbConfig: IdentityItemDetailConfig = {
  standard: 'did_ckb',
  fetchDetail: (identityId) => api.getDidCkbItemDetail(identityId),
  detailEndpoint: (identityId) => `/assets/identities/did/items/${encodeURIComponent(identityId)}`,
  fetchActivities: (identityId, params) => api.getDidCkbItemActivities(identityId, params),
  labels: {
    standardDisplay: 'DID:CKB',
    nameLabel: 'did:ckb Name',
    idLabel: 'DID ID',
    backLabel: 'Back to did:ckb Collection',
    backHref: '/identities/did:ckb',
    defaultTitle: 'did:ckb identity',
    notFoundMsg: 'did:ckb item not found',
    recycledMsg: 'Recycled did:ckb identity has no live cell.',
    showExpiry: false,
    showVisualization: true,
  },
};

/** The reads its first draw waits for, warmed by its route (lane A3). */
export const firstReads = identityItemFirstReads(didCkbConfig);

export interface DidCkbItemDetailPageProps {
  identityId: string;
}

export default function DidCkbItemDetailPage({ identityId }: DidCkbItemDetailPageProps) {
  return <IdentityItemDetail config={didCkbConfig} identityId={identityId} />;
}
