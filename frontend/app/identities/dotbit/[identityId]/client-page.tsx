'use client';

import {
  IdentityItemDetail,
  identityItemFirstReads,
  type IdentityItemDetailConfig,
} from '@/components/identity/identity-item-detail';
import { api } from '@/lib/api';

const dotbitConfig: IdentityItemDetailConfig = {
  standard: 'dotbit',
  fetchDetail: (identityId) => api.getDotbitItemDetail(identityId),
  detailEndpoint: (identityId) =>
    `/assets/identities/dotbit/items/${encodeURIComponent(identityId)}`,
  fetchActivities: (identityId, params) => api.getDotbitItemActivities(identityId, params),
  labels: {
    standardDisplay: 'DOTBIT',
    nameLabel: '.bit Name',
    idLabel: 'Account ID',
    backLabel: 'Back to .bit Collection',
    backHref: '/identities/dotbit',
    defaultTitle: '.bit account',
    notFoundMsg: '.bit item not found',
    recycledMsg: 'Recycled .bit account has no live cell.',
    showExpiry: true,
  },
};

/** The reads its first draw waits for, warmed by its route (lane A3). */
export const firstReads = identityItemFirstReads(dotbitConfig);

export interface DotbitItemDetailPageProps {
  identityId: string;
}

export default function DotbitItemDetailPage({ identityId }: DotbitItemDetailPageProps) {
  return <IdentityItemDetail config={dotbitConfig} identityId={identityId} />;
}
