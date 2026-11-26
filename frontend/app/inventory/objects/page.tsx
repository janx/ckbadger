import { Suspense } from 'react';
import {
  InventoryPageClient,
  InventoryPageFallback,
  inventoryFirstReads,
} from '../inventory-page-client';

/** The reads its first draw waits for, warmed by its route (lane A3). */
export const firstReads = inventoryFirstReads('object');

export default function ObjectsInventoryPage() {
  return (
    <Suspense fallback={<InventoryPageFallback />}>
      <InventoryPageClient
        assetType="object"
        title="Objects"
        subtitle="Browse digital objects and collections on the CKB network"
        panelTitle="Object List"
      />
    </Suspense>
  );
}
