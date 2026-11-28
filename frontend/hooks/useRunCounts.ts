'use client';
import { useQueries } from '@tanstack/react-query';
import { api } from '@/lib/api';
import type { LaneRow } from '@/lib/dob-pattern';
import { retryTransientOnly } from '@/lib/query-client';
import type { ReadState } from '@/lib/query-state';
import type { RunCount } from '@/components/asset/object-gene-lanes';

/**
 * How many of a collection's objects carry this object's values over each folded run of its gene
 * lanes (polish lane M, 4.7): a run's variant is its values read together, and its share is the
 * objects that carry all of them, which the collection's per-gene counts cannot say. One read a
 * run: the gallery filtered by every gene of the run (its count of the live decoded objects that
 * match, the base the per-gene counts are of). The page awaits these reads with its first ones, so
 * a lane draws once, whole. A run whose read fails, or for which this object has no value of a
 * gene, fails in its place.
 */
export function useRunCounts(
  clusterId: string | null,
  rows: readonly LaneRow[] | null,
  own: ReadonlyMap<string, string>
): { counts: Map<string, RunCount>; reads: ReadState[] } {
  const runs = (rows ?? []).filter((row) => row.genes.length > 1);
  const missing = runs.map((row) => row.genes.find((gene) => !own.has(gene)));
  const results = useQueries({
    queries: runs.map((row, at) => {
      const traits = Object.fromEntries(row.genes.map((gene) => [gene, own.get(gene) ?? '']));
      return {
        queryKey: ['collection-run-count', clusterId, traits],
        queryFn: async () => {
          const page = await api.getCollectionGallery(clusterId!, { limit: 1, traits });
          if (page.total === undefined)
            throw new Error(`the gallery of ${clusterId} answered no count for ${row.label}`);
          return page.total;
        },
        enabled: clusterId !== null && missing[at] === undefined,
        retry: retryTransientOnly,
      };
    }),
  });
  const counts = new Map<string, RunCount>();
  runs.forEach((row, at) => {
    const read = results[at];
    const gap = missing[at];
    counts.set(
      row.label,
      gap !== undefined
        ? { state: 'failed', error: new Error(`this object has no value for ${gap}`) }
        : read.data !== undefined
          ? { state: 'answered', count: read.data }
          : read.error
            ? { state: 'failed', error: read.error }
            : { state: 'reading' }
    );
  });
  return { counts, reads: results };
}
