import { Suspense } from 'react';
import {
  InventoryPageClient,
  InventoryPageFallback,
  inventoryFirstReads,
} from '../inventory-page-client';

/** The reads its first draw waits for, warmed by its route (lane A3). */
export const firstReads = inventoryFirstReads('identity');

export default function IdentitiesInventoryPage() {
  return (
    <Suspense fallback={<InventoryPageFallback />}>
      <InventoryPageClient
        assetType="identity"
        title="Identities"
        subtitle="Browse identity registrations on the CKB network"
        panelTitle="Identity List"
      />
    </Suspense>
  );
}
