'use client';
import { QueryClientProvider } from '@tanstack/react-query';
import { useEffect, useState, type ReactNode } from 'react';
import { NetworkInitializingBanner } from '@/components/ui/network-initializing-banner';
import { DerivePendingBanner, StoreCatchingUpBanner } from '@/components/ui/store-state-banner';
import { WarmupPendingBanner } from '@/components/ui/warmup-pending-banner';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import { useRealtimeStore } from '@/hooks/useRealtimeStore';
import { dropQueryClient, holdQueryClient, queryClientFor } from '@/lib/network-query-client';

function ScopedQueryClient({ network, children }: { network: string; children: ReactNode }) {
  // the network's one client (lib/network-query-client): a route's warm-up of a page's first reads
  // fills the same cache the page reads (lane A3)
  const [queryClient] = useState(() => queryClientFor(network));
  useEffect(() => {
    holdQueryClient(network, queryClient);
    return () => {
      dropQueryClient(network, queryClient);
      // Realtime block/transaction snapshots are module-global too. Reset them
      // at this keyed boundary even on routes that never mount useRealtimeData.
      useRealtimeStore.getState().reset();
    };
  }, [network, queryClient]);

  return (
    <QueryClientProvider client={queryClient}>
      <WarmupPendingBanner />
      <NetworkInitializingBanner />
      <StoreCatchingUpBanner />
      <DerivePendingBanner />
      {children}
    </QueryClientProvider>
  );
}

/**
 * Gives each active-network mount its own query client. The key forces every
 * observer below this boundary to unmount before the next network's observers
 * are created, so network-neutral query keys can never remain attached to a
 * switched-away network's cache entry.
 */
export function NetworkQueryScope({ children }: { children: ReactNode }) {
  const network = useActiveNetwork();

  return (
    <ScopedQueryClient key={network} network={network}>
      {children}
    </ScopedQueryClient>
  );
}
