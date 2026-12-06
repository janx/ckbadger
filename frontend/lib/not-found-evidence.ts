import { useEffect, useState } from 'react';
import { api, type SearchResponse } from '@/lib/api';
import { resolveActiveNetwork } from '@/lib/active-network';
import { readErrorText } from '@/lib/read-error';
import { searchResultTitle } from '@/lib/search-result';
import { formatBlockNumber } from '@/lib/format-block';

export type EntityKind =
  | 'block'
  | 'uncle'
  | 'transaction'
  | 'cell'
  | 'address'
  | 'script'
  | 'script-family'
  | 'token'
  | 'object'
  | 'collection'
  | 'identity'
  | 'class'
  | 'cluster'
  | 'fork'
  | 'fiber-channel';

export interface NotFoundEntity {
  kind: EntityKind;
  identifier: string;
  /** Exact relative API path used by the owning entity query that returned 404. */
  checkedEndpoint: string;
  /**
   * The item protocols whose items the page shows (`/protocol-reads`' `familyId`s; protocol drift
   * round, lane U): an item this explorer did not read may be in a cell one of their reads refused,
   * so the page asks what they could not read before it says no cell carries the id.
   */
  itemProtocols?: readonly string[];
}

export interface NotFoundEvidence {
  /** The entity request that returned HTTP 404. This is the only absence claim. */
  checkedEndpoint: string;
  /** A separate, scoped classifier lookup; null where no exact lookup is suitable. */
  query: string | null;
  /**
   * Every search asked, in order, as its request (encoded; the page writes it decoded): the
   * classifier lookup and, for a missing cell that search does not list, its transaction's
   * (polish lane O, 6.5). Empty where no exact lookup was run.
   */
  searchEndpoints: readonly string[];
  /**
   * What /search said, as the tail of the not-found page's one diagnostics line (after
   * "checked … → 404"); null where no exact lookup was run.
   */
  finding: string | null;
  /**
   * The same finding in plain words, the second line of the page's verse (the readability plan's
   * P3: the concrete reason, where the routes stand in the note); null where no exact lookup was
   * run, and the page says what it knows without one.
   */
  reason: string | null;
  alternative?: {
    label: string;
    href: string;
    resultType: 'block' | 'transaction';
    matchKind: 'exact_hash';
  };
}

const HASH = /^0x[0-9a-fA-F]{64}$/;
const OUTPOINT = /^(0x[0-9a-fA-F]{64})-(0|[1-9][0-9]*)$/;

function checkedPath(entity: NotFoundEntity): string {
  const path = entity.checkedEndpoint;
  if (!/^\/(?!\/)[^#]*$/.test(path) || path.split('?')[0].split('/').includes('..')) {
    throw new Error(`Invalid entity evidence endpoint: ${path}`);
  }
  return path;
}

type ExactSearchKind = 'block' | 'transaction' | 'cell';

function exactSearch(entity: NotFoundEntity): { kind: ExactSearchKind; query: string } | null {
  const id = entity.identifier;
  if (entity.kind === 'block' && HASH.test(id)) return { kind: 'transaction', query: `tx:${id}` };
  if (entity.kind === 'transaction' && HASH.test(id))
    return { kind: 'block', query: `block:${id}` };
  if (entity.kind === 'cell' && OUTPOINT.test(id)) return { kind: 'cell', query: `cell:${id}` };
  return null;
}

/** Reuses /search's typed classifier, with exact form and URL validation before linking. */
export async function resolveNotFoundEvidence(
  entity: NotFoundEntity,
  search: (query: string) => Promise<SearchResponse> = api.search
): Promise<NotFoundEvidence> {
  const checkedEndpoint = checkedPath(entity);
  const plan = exactSearch(entity);
  if (!plan) {
    return {
      checkedEndpoint,
      query: null,
      searchEndpoints: [],
      finding: null,
      reason: null,
    };
  }
  const response = await asked(search, plan.query);
  const base = {
    checkedEndpoint,
    query: plan.query,
    searchEndpoints: [searchEndpoint(plan.query)],
  };
  if (plan.kind === 'cell') {
    const outpoint = entity.identifier.toLowerCase();
    const hit = response.results.find(
      (result) =>
        result.resultType === 'cell' &&
        result.matchKind === 'outpoint' &&
        result.id.toLowerCase() === outpoint &&
        result.url.toLowerCase() === `/cell/${outpoint}`
    );
    if (hit) {
      return {
        ...base,
        finding: `/search lists it as “${searchResultTitle(hit)}”, so this 404 does not prove the cell never existed`,
        reason: `search knows it as “${searchResultTitle(hit)}”, so it may yet be indexed.`,
      };
    }
  } else {
    const hash = entity.identifier.toLowerCase();
    const url = plan.kind === 'block' ? `/blocks/${hash}` : `/tx/${hash}`;
    const hit = response.results.find(
      (result) =>
        result.resultType === plan.kind &&
        result.matchKind === 'exact_hash' &&
        result.url.toLowerCase() === url &&
        (plan.kind === 'block'
          ? /^(0|[1-9][0-9]*)$/.test(result.id)
          : result.id.toLowerCase() === hash)
    );
    if (hit) {
      return {
        ...base,
        finding: `/search: this hash is a ${plan.kind}`,
        reason: `this hash is a ${plan.kind}’s.`,
        alternative: {
          // its name as the search row writes it: `Block #12`, the number in the site's form
          label: searchResultTitle(hit),
          href: hit.url,
          resultType: plan.kind,
          matchKind: 'exact_hash',
        },
      };
    }
  }
  if (plan.kind === 'cell') return missingCell(entity.identifier, base, search);
  // The search asks the other namespace (a transaction's hash as a block's, a block's as a
  // transaction's), so a miss says that kind, with "either": the 404 already said this one.
  return {
    ...base,
    finding: `/search: no ${plan.kind} has this hash either`,
    reason: `no ${plan.kind} has this hash either.`,
  };
}

/** A search's request as the page records it. */
const searchEndpoint = (query: string) => `/search?q=${encodeURIComponent(query)}`;

/** One search, refused where its answer is not of the query asked. */
async function asked(
  search: (query: string) => Promise<SearchResponse>,
  query: string
): Promise<SearchResponse> {
  const response = await search(query);
  if (response.query !== query || !Array.isArray(response.results)) {
    throw new Error(`Search response for ${query} did not match the requested query`);
  }
  return response;
}

/**
 * A cell neither its route nor the search lists (polish lane O, 6.5: the page's two lines said
 * one thing, "no cell at this out point." / "the index has seen no cell at this out point."): the
 * second line asks its transaction, by the out point's hash. A committed transaction is in a block
 * and has no output at the index; one not yet in a block has no cells yet; else no transaction
 * has the hash either. A transaction found is the way on.
 */
async function missingCell(
  outpoint: string,
  base: Pick<NotFoundEvidence, 'checkedEndpoint' | 'query' | 'searchEndpoints'>,
  search: (query: string) => Promise<SearchResponse>
): Promise<NotFoundEvidence> {
  const [, txHash, index] = OUTPOINT.exec(outpoint) ?? [];
  if (txHash === undefined) throw new Error(`${outpoint} is not an out point`);
  const hash = txHash.toLowerCase();
  const query = `tx:${hash}`;
  const response = await asked(search, query);
  const searched = { ...base, searchEndpoints: [...base.searchEndpoints, searchEndpoint(query)] };
  const hit = response.results.find(
    (result) =>
      result.resultType === 'transaction' &&
      result.matchKind === 'exact_hash' &&
      result.id.toLowerCase() === hash &&
      result.url.toLowerCase() === `/tx/${hash}`
  );
  if (!hit)
    return {
      ...searched,
      finding: '/search: no cell at this out point, and no transaction has its hash',
      reason: 'no transaction has this hash either.',
    };
  const block =
    hit.blockNumber === undefined || hit.blockNumber === null
      ? null
      : formatBlockNumber(hit.blockNumber);
  return {
    ...searched,
    finding:
      block === null
        ? '/search: no cell at this out point; its transaction is not in a block yet'
        : `/search: no cell at this out point; its transaction is in block ${block}`,
    reason:
      block === null
        ? 'its transaction is not in a block yet; its outputs are cells once it is.'
        : `its transaction is in block ${block} and has no output ${index}.`,
    alternative: {
      label: searchResultTitle(hit),
      href: hit.url,
      resultType: 'transaction',
      matchKind: 'exact_hash',
    },
  };
}

export type NotFoundEvidenceState =
  | { status: 'idle' | 'loading'; evidence?: never; error?: never }
  | { status: 'checked'; evidence: NotFoundEvidence; error?: never }
  | { status: 'error'; evidence?: never; error: string };

/** Provider-independent because route error elements can render outside QueryClientProvider. */
export function useNotFoundEvidence(entity?: NotFoundEntity): NotFoundEvidenceState {
  const network = resolveActiveNetwork();
  const key = entity
    ? JSON.stringify([network, entity.kind, entity.identifier, entity.checkedEndpoint])
    : null;
  const [state, setState] = useState<{ key: string | null; value: NotFoundEvidenceState }>({
    key: null,
    value: { status: 'idle' },
  });
  useEffect(() => {
    if (!entity) {
      setState({ key: null, value: { status: 'idle' } });
      return;
    }
    let current = true;
    setState({ key, value: { status: 'loading' } });
    resolveNotFoundEvidence(entity)
      .then((evidence) => {
        if (current) setState({ key, value: { status: 'checked', evidence } });
      })
      .catch((error: unknown) => {
        // the failure's own words, never its class name ("Error: …")
        const said = error instanceof Error ? readErrorText(error) : String(error);
        if (current) setState({ key, value: { status: 'error', error: said } });
      });
    return () => {
      current = false;
    };
  }, [key]);
  return state.key === key ? state.value : { status: key === null ? 'idle' : 'loading' };
}
