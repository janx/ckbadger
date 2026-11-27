import { Suspense } from 'react';
import {
  InventoryPageClient,
  InventoryPageFallback,
  inventoryFirstReads,
} from '../inventory-page-client';

/** The reads its first draw waits for, warmed by its route (lane A3). */
export const firstReads = inventoryFirstReads('token');

export default function TokensInventoryPage() {
  return (
    <Suspense fallback={<InventoryPageFallback />}>
      <InventoryPageClient
        assetType="token"
        title="Tokens"
        subtitle="Browse fungible tokens on the CKB network"
        panelTitle="Token List"
      />
    </Suspense>
  );
}
