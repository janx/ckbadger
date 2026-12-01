'use client';

import { queryOptions, useQuery } from '@tanstack/react-query';
import type { FirstReads } from '@/lib/first-reads';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import Link from '@/components/ui/link';
import { FiberChannelBoard } from '@/components/fiber/fiber-channel-board';
import { api, isNotFoundApiError } from '@/lib/api';
import { isBadRequestApiError } from '@/lib/api-errors';
import { readErrorText } from '@/lib/read-error';
import { ReadFailure } from '@/components/read-failure';
import { NotFoundPage } from '@/components/not-found-page';
import { useParams } from '@/src/navigation';
import { DocumentTitle, titleHash } from '@/lib/use-document-title';
import { Facts, Separator, unitText } from '@/components/ui/units';

/** The channel: its parties, its funding and its state. */
const channelQuery = (channelId: string) =>
  queryOptions({
    queryKey: ['fiber-channel', channelId] as const,
    queryFn: () => api.getFiberChannel(channelId),
  });

/** The channel's on-chain evidence: its funding, its commitments and its closing. */
const evidenceQuery = (channelId: string) =>
  queryOptions({
    queryKey: ['fiber-channel-evidence', channelId] as const,
    queryFn: () => api.getFiberChannelEvidence(channelId),
  });

/** The token a channel is funded in. */
const fundingTokenQuery = (udtTypeHash: string | null) =>
  queryOptions({
    queryKey: ['token', udtTypeHash] as const,
    queryFn: () => api.getToken(udtTypeHash!),
  });

/**
 * The reads the page's first draw waits for (lane A3: warmed by its route before the navigation
 * commits): the channel, then its evidence and its funding token.
 */
export const firstReads: FirstReads = async ({ id = '' }, { ask }) => {
  const channel = await ask(channelQuery(id));
  if (channel === undefined) return;
  await Promise.all([
    ask(evidenceQuery(id)),
    channel.udtTypeHash === null ? undefined : ask(fundingTokenQuery(channel.udtTypeHash)),
  ]);
};

export default function FiberChannelDetailPage() {
  const { id } = useParams();
  const channelId = String(id);
  const channel = useQuery(channelQuery(channelId));
  const evidence = useQuery({ ...evidenceQuery(channelId), enabled: Boolean(channel.data) });
  const udtTypeHash = channel.data?.udtTypeHash ?? null;
  const token = useQuery({ ...fundingTokenQuery(udtTypeHash), enabled: udtTypeHash !== null });
  // The board is drawn once the channel, its evidence and its funding token have answered (polish
  // 2026-11-26, M1 step 4; finding 1.2): drawn with the evidence and the token still on their way,
  // its sections grew under the first screen and pushed the evidence tier down (0.12 on the
  // review's run). All three are fast reads (5–28 ms there); a read not asked is not awaited.
  const waiting = !useAnsweredOnce([channel, evidence, token].some(isAwaited));
  if (!channel.data && isNotFoundApiError(channel.error)) {
    return (
      <NotFoundPage
        entity={{
          kind: 'fiber-channel',
          identifier: channelId,
          checkedEndpoint: `/fiber/channels/${encodeURIComponent(channelId)}`,
        }}
      />
    );
  }
  if (!channel.data && isBadRequestApiError(channel.error)) {
    return <NotFoundPage notAnId={{ kind: 'fiber-channel', reason: channel.error.apiMessage }} />;
  }
  return (
    <div className="min-h-screen">
      <main className="container mx-auto max-w-[1280px] pb-[72px] pt-7">
        <DocumentTitle
          parts={
            channel.data ? [titleHash(channel.data.channelId), 'Fiber channel'] : ['Fiber channel']
          }
        />
        {/* The way back up is a link inside the breadcrumb's line (as the chart pages' is): it
            reads in the line's ink, underlined, not quiet (R3: a link reads). */}
        <nav aria-label="Breadcrumb" className="text-small">
          <Facts>
            <Link href="/fiber/channels" look="inline">
              Fiber
            </Link>
            {/* the slash keeps with the crumb before it (wave A's ask 5) */}
            <Separator mark={<span className="text-text-ghost">/</span>} />{' '}
            <span className="text-text-dim">channels</span>
          </Facts>
        </nav>
        {/* Hierarchy v3: once loaded, the board's hero section holds the title, state and id. */}
        {(!channel.data || waiting) && (
          <>
            <h1 className="text-text-bright text-entity max-md:text-index mt-2.5 font-medium">
              Fiber channel
            </h1>
            {/* The id the address asked for, a value in the reading ink (R3), wrapped, never
                scrolled; the head's designed lines (HeadId) take it once the API has answered with
                a channel, since a malformed address is not yet known to be a hex id here. */}
            <p className="text-text text-small max-w-measure mt-1.5 break-all">{channelId}</p>
          </>
        )}
        {waiting && <p className="text-text text-body py-8">Loading channel evidence…</p>}
        {channel.error && <ReadFailure what="channel" error={channel.error} />}
        {!waiting && token.isError && (
          <p role="alert" className="text-rouge text-small max-w-measure mt-2">
            Funding token could not be loaded: {unitText(readErrorText(token.error))}
          </p>
        )}
        {!waiting && channel.data && (
          <div className="mt-2.5">
            <FiberChannelBoard
              channel={channel.data}
              evidence={evidence.data}
              evidenceError={evidence.isError ? readErrorText(evidence.error) : undefined}
              token={
                token.data
                  ? { symbol: token.data.symbol, decimals: token.data.decimals }
                  : undefined
              }
            />
          </div>
        )}
      </main>
    </div>
  );
}
