'use client';

import { create } from 'zustand';
import { wsUrlFor } from '@/lib/active-network';
import type { IndexerStatus } from '@/lib/api';
import type { SocketStatus } from '@/lib/chain-mode';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import { useQueryClient } from '@tanstack/react-query';
import { useEffect, useRef, useCallback } from 'react';

interface SyncStatus {
  isSyncing: boolean;
  syncedBlock: number;
  tipBlock: number;
  progress: number;
  estimatedTime: string | null;
  chartDataMayBeIncomplete: boolean;
  blocksPerSecond: number | null;
  emaBlocksPerSecond: number | null;
  txsPerSecond?: number | null;
  emaTxsPerSecond?: number | null;
  syncMode: string;
  startedAt: number | null;
  elapsedTime: string | null;
  totalTime: string | null;
  /** The push's two facts beside the verdict, as `/statistics/network` states them (lib/api.ts). */
  blocksBehind?: number;
  indexer?: IndexerStatus;
}

export interface Block {
  number: number;
  hash: string;
  timestamp: string;
  transactionsCount: number;
  epochNumber: number;
  epochIndex: number;
  epochLength: number;
  syncStatus: SyncStatus;
}

interface Transaction {
  hash: string;
  blockNumber: number;
  inputsCount: number;
  outputsCount: number;
  fee: string;
  timestamp: string;
}

interface WebSocketMessage {
  type: string;
  data?: unknown;
}

interface RealtimeState {
  /**
   * The socket over the page's hold (lib/chain-mode.ts `SocketStatus`): `connecting` from a new
   * hold (the first subscriber, or another network) until its first attempt has an outcome, `open`
   * while a socket is open, `down` from a close until the next open (through the wait and every
   * retry's handshake) and while nothing holds the socket.
   */
  socketStatus: SocketStatus;
  /** `socketStatus === 'open'`, set with it by `setSocketStatus` and nowhere else. */
  isConnected: boolean;
  /**
   * Whether the current page holds the realtime socket (mounts useRealtimeData), whatever the
   * socket's state. Pages without it never connect by design. Set only by useRealtimeData, from
   * the same subscriber count that opens and closes the socket; reset() leaves it alone.
   */
  socketHeld: boolean;
  latestBlock: Block | null;
  latestTx: Transaction | null;
  /** Advances for every canonical block signal or reorg, including duplicate heights. */
  chainRevision: number;
  reorgRevision: number;
  setSocketStatus: (status: SocketStatus) => void;
  setLatestBlock: (block: Block) => void;
  setLatestTx: (tx: Transaction) => void;
  reset: () => void;
}

export const useRealtimeStore = create<RealtimeState>((set) => ({
  socketStatus: 'down',
  isConnected: false,
  socketHeld: false,
  latestBlock: null,
  latestTx: null,
  chainRevision: 0,
  reorgRevision: 0,
  setSocketStatus: (status) => set({ socketStatus: status, isConnected: status === 'open' }),
  setLatestBlock: (block) => set({ latestBlock: block }),
  setLatestTx: (tx) => set({ latestTx: tx }),
  reset: () =>
    set({
      socketStatus: 'down',
      isConnected: false,
      latestBlock: null,
      latestTx: null,
      chainRevision: 0,
      reorgRevision: 0,
    }),
}));

let wsInstance: WebSocket | null = null;
// The network the current socket targets, so we can detect a network switch and
// reconnect instead of silently streaming the wrong network's data.
let wsNetwork: string | null = null;
let wsSubscribers = 0;
// Failed reconnects since the last open (or network switch). It picks the wait before the next
// retry; it never stops one: while a page holds the socket, the socket keeps coming back (review
// 45fd ruling D5). Only the subscriber count and a cleared timer stop reconnection.
let reconnectAttempts = 0;
let reconnectTimeout: NodeJS.Timeout | null = null;
const FAST_RECONNECT_ATTEMPTS = 10;
const FAST_RECONNECT_INTERVAL_MS = 3000;
const SLOW_RECONNECT_INTERVAL_MS = 30_000;

/** The wait before the next retry: 3 s for the first ten failed reconnects, 30 s after. */
function reconnectDelay(failedAttempts: number): number {
  return failedAttempts < FAST_RECONNECT_ATTEMPTS
    ? FAST_RECONNECT_INTERVAL_MS
    : SLOW_RECONNECT_INTERVAL_MS;
}

type MessageHandler = (message: WebSocketMessage) => void;
const messageHandlers = new Set<MessageHandler>();

function connectWebSocket(network: string) {
  // Already connected to the right network — nothing to do.
  if (
    wsInstance &&
    wsNetwork === network &&
    (wsInstance.readyState === WebSocket.CONNECTING || wsInstance.readyState === WebSocket.OPEN)
  )
    return;

  // A socket exists but targets a different network (or is stale): tear it down
  // WITHOUT letting its onclose auto-reconnect to the old network.
  const replaced = wsInstance !== null;
  if (wsInstance) {
    wsInstance.onclose = null;
    wsInstance.onerror = null;
    wsInstance.close();
    wsInstance = null;
  }
  if (reconnectTimeout) {
    clearTimeout(reconnectTimeout);
    reconnectTimeout = null;
  }
  if (wsNetwork !== network) {
    reconnectAttempts = 0;
    useRealtimeStore.setState({
      latestBlock: null,
      latestTx: null,
      chainRevision: 0,
      reorgRevision: 0,
    });
    // A new hold (the first subscriber, or another network): its first attempt has no outcome
    // yet, so the socket is connecting, whatever an earlier one left behind. Not down: nothing
    // has failed.
    useRealtimeStore.getState().setSocketStatus('connecting');
  } else if (replaced) {
    // The hold's own socket was found closing or closed, and its close, detached above, will
    // never report: that attempt has ended, so the socket is down until one opens.
    useRealtimeStore.getState().setSocketStatus('down');
  }
  // Otherwise this is the retry after a close, which said `down`: it stays down through the
  // retry's handshake, until an open.
  wsNetwork = network;

  const wsUrl = wsUrlFor(network);

  try {
    wsInstance = new WebSocket(wsUrl);

    wsInstance.onopen = () => {
      useRealtimeStore.getState().setSocketStatus('open');
      reconnectAttempts = 0;
      wsInstance?.send(JSON.stringify({ action: 'subscribe', channel: 'new_block' }));
      wsInstance?.send(JSON.stringify({ action: 'subscribe', channel: 'new_transaction' }));
      wsInstance?.send(JSON.stringify({ action: 'subscribe', channel: 'reorg' }));
    };

    wsInstance.onmessage = (event) => {
      try {
        const message = JSON.parse(event.data) as WebSocketMessage;
        if (message.type === 'new_block' || message.type === 'reorg') {
          useRealtimeStore.setState((current) => ({
            chainRevision: current.chainRevision + 1,
            reorgRevision: current.reorgRevision + (message.type === 'reorg' ? 1 : 0),
            latestBlock: message.type === 'reorg' ? null : current.latestBlock,
          }));
        }
        messageHandlers.forEach((handler) => handler(message));
      } catch {
        console.error('Failed to parse WebSocket message');
      }
    };

    wsInstance.onclose = () => {
      useRealtimeStore.getState().setSocketStatus('down');
      wsInstance = null;

      if (wsSubscribers > 0) {
        reconnectTimeout = setTimeout(() => {
          reconnectAttempts++;
          connectWebSocket(network);
        }, reconnectDelay(reconnectAttempts));
      }
    };

    wsInstance.onerror = () => {
      wsInstance?.close();
    };
  } catch (error) {
    console.error('WebSocket connection error:', error);
    // No socket was made, so no close will report it: the attempt ended here.
    useRealtimeStore.getState().setSocketStatus('down');
  }
}

function disconnectWebSocket() {
  // The last subscriber left: no retry may fire (the timer is cleared here) and none is scheduled
  // later (onclose is detached below, and it schedules only while wsSubscribers > 0).
  if (reconnectTimeout) {
    clearTimeout(reconnectTimeout);
    reconnectTimeout = null;
  }
  if (wsInstance) {
    // `close()` delivers `onclose` asynchronously, so a still-attached handler
    // would run AFTER a new socket exists: it would null `wsInstance` (orphaning
    // the new socket while its handlers keep feeding `messageHandlers`) and
    // schedule a reconnect to the closure-captured old network. Detach first.
    wsInstance.onclose = null;
    wsInstance.onerror = null;
    wsInstance.close();
    wsInstance = null;
  }
  wsNetwork = null;
  // The detached onclose will never report it, so report it here.
  useRealtimeStore.getState().setSocketStatus('down');
}

export function useRealtimeData(enabled = true) {
  const queryClient = useQueryClient();
  const network = useActiveNetwork();
  const { isConnected, latestBlock, latestTx, setLatestBlock, setLatestTx } = useRealtimeStore();
  const handlerRef = useRef<MessageHandler | null>(null);

  const handleMessage = useCallback(
    (message: WebSocketMessage) => {
      // A new block or a reorg changes every derived fact of the pipeline snapshot (proposal
      // states, pool stages, the next-block prediction): refetch it now instead of waiting for
      // the next poll.
      if (message.type === 'new_block' || message.type === 'reorg') {
        queryClient.invalidateQueries({ queryKey: ['pipeline'] });
      }
      if (message.type === 'new_block') {
        const blockData = message.data as Block;
        setLatestBlock(blockData);

        // Only what this block itself states. `avgBlockTime` and
        // `estimatedEpochTime` are rolling window averages owned by
        // /statistics/network — overwriting them here replaced that average
        // with whatever a single block-to-block interval happened to be. The
        // tip's number, hash and transaction count move together: the vitals
        // read all three from one header.
        queryClient.setQueryData(
          ['network-stats'],
          (
            old:
              | {
                  latestBlock: number;
                  latestBlockHash?: string;
                  latestBlockTransactionsCount?: number;
                  syncStatus?: SyncStatus;
                  epoch?: string;
                }
              | undefined
          ) => {
            if (!old) return old;

            const epochString = `${blockData.epochNumber}(${blockData.epochIndex}/${blockData.epochLength})`;

            return {
              ...old,
              latestBlock: blockData.number,
              latestBlockHash: blockData.hash,
              latestBlockTransactionsCount: blockData.transactionsCount,
              epoch: epochString,
              syncStatus: blockData.syncStatus ?? old.syncStatus,
            };
          }
        );
      } else if (message.type === 'new_transaction') {
        const txData = message.data as Transaction;
        setLatestTx(txData);

        queryClient.setQueryData(
          ['latest-transactions'],
          (old: { data: Transaction[] } | undefined) => {
            const existingData = old?.data ?? [];
            // Dedupe by hash and keep max 10 items
            const newData = [txData, ...existingData.filter((t) => t.hash !== txData.hash)];
            return {
              ...old,
              data: newData.slice(0, 10),
            };
          }
        );
      }
    },
    [queryClient, setLatestBlock, setLatestTx]
  );

  useEffect(() => {
    if (!enabled) return;
    wsSubscribers++;
    useRealtimeStore.setState({ socketHeld: true });
    handlerRef.current = handleMessage;
    messageHandlers.add(handleMessage);
    connectWebSocket(network);

    return () => {
      wsSubscribers--;
      if (handlerRef.current) {
        messageHandlers.delete(handlerRef.current);
      }
      if (wsSubscribers === 0) {
        disconnectWebSocket();
        useRealtimeStore.setState({ socketHeld: false });
      }
    };
  }, [enabled, handleMessage, network]);

  return { isConnected, latestBlock, latestTx };
}
