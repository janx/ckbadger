/**
 * The homepage's activity numbers: one total, the share of each activity type, and the ranked
 * script calls — all from `/stats/activity-summary-24h` and `/stats/daily-activities` rows.
 */
import { withNameBy } from '@/lib/lock-words';
import { sentField } from '@/lib/api-fields';
import type {
  ActivitySummary24h,
  ScriptCountEntry,
  DailyActivityStats,
  GlobalActivityFilter,
} from '@/lib/api';
import { shortenHash } from '@/lib/shorten';
import { percentOf } from '@/lib/format-unit';

/**
 * The activity kinds a summary or a daily row carries: each non-cellbase transaction in exactly one
 * kind (the one the global filter lists it under), and their total, one number from the API.
 */
export type ActivityCounts = Pick<ActivitySummary24h, 'activityCount' | 'kindCounts'>;

export interface ShareRow {
  key: string;
  label: string;
  count: number;
  /** count / total, in [0, 1]. */
  share: number;
}

/** The activity kinds a share row names, each by its label: a closed set. */
export const ACTIVITY_KINDS = [
  { key: 'script', label: 'Script call', counts: 'script' },
  { key: 'transfer', label: 'Transfer', counts: 'ckb' },
  { key: 'token', label: 'Token', counts: 'token' },
  { key: 'object', label: 'Object', counts: 'object' },
  { key: 'identity', label: 'Identity', counts: 'identity' },
  { key: 'dao', label: 'DAO', counts: 'dao' },
  { key: 'protocol', label: 'Protocol', counts: 'protocol' },
] as const satisfies readonly {
  key: string;
  label: string;
  counts: keyof ActivityCounts['kindCounts'];
}[];

/** Each activity kind's share of the activities, largest first; kinds with none are left out. */
export function activityTypeShares(c: ActivityCounts): ShareRow[] {
  const total = c.activityCount;
  if (total === 0) return [];
  return ACTIVITY_KINDS.map((kind) => ({
    key: kind.key,
    label: kind.label,
    count: c.kindCounts[kind.counts],
  }))
    .filter((row) => row.count > 0)
    .map((row) => ({ ...row, share: row.count / total }))
    .sort((a, b) => b.count - a.count);
}

export interface ScriptShareRow extends ShareRow {
  codeHash: string;
  /** The script's hash type: a row is one script, by its pair. */
  hashType: string;
  name: string | null;
}

export interface ScriptShares {
  /** Script calls in total, across every script. */
  total: number;
  top: ScriptShareRow[];
  /** The scripts beyond the top ones, folded into one row; null when there are none. */
  others: { scripts: number; count: number; share: number } | null;
}

/**
 * A script's name when the API knows one (the registry's name of its pair), else its code hash at
 * the tight size and its hash type: the label of a share bar in the home page's stats card (U-09).
 * A script is its pair (lane rd/api-lock-names), so an unnamed one is never its code hash alone.
 */
export function scriptLabel(
  entry: Pick<ScriptCountEntry, 'name' | 'nameBy' | 'codeHash' | 'hashType'>
): string {
  const name = entry.name?.trim();
  // what follows the name or the code hash, the hash type with its `by` (and a name's separator),
  // is one unit to the name rule that cuts the list's names (lib/name-cut.ts): whole, or not at
  // all, never `0xc6d2…76af b…` (lane R, closing P1-4)
  if (!name) return `${shortenHash(entry.codeHash, 'tight')} ${unbroken(`by ${entry.hashType}`)}`;
  // the code the pair runs, by another reference than the registry's: "xUDT · by data2"
  const named = withNameBy(name, entry.nameBy);
  return named === name ? name : `${name} ${unbroken(named.slice(name.length + 1))}`;
}

/** A phrase as one word: its spaces no-break, so neither the name rule nor a line breaks it. */
const unbroken = (phrase: string) => phrase.replaceAll(' ', '\u00a0');

/** How many scripts the route names before its rest (`scriptRest`): its `SCRIPT_TOP`. */
const SCRIPT_TOP = 5;

/**
 * Script calls as the route ranks and counts them (the page-phase review's SHOULD 5): its five
 * largest by calls, in its order, then its rest as one row; the total is its `scriptCalls`. The
 * page sums nothing: a route whose named rows and rest do not make its total is refused.
 */
export function scriptShares(
  summary: Pick<ActivitySummary24h, 'scriptCounts' | 'scriptCalls' | 'scriptRest'>
): ScriptShares {
  // the route's fields this plan added, refused by name where an older API sends none (the third
  // read's La N6: it read BigInt(undefined))
  const total = sentField(summary.scriptCalls, 'the 24 h activity summary', 'scriptCalls');
  const rest = sentField(summary.scriptRest, 'the 24 h activity summary', 'scriptRest');
  const named = summary.scriptCounts.slice(0, SCRIPT_TOP);
  const parts = [...named.map((e) => e.count), rest?.calls ?? 0];
  if (BigInt(total) !== parts.reduce((sum, n) => sum + BigInt(n), BigInt(0)))
    throw new Error(`script calls: the route's ${total} is not its five named and its rest`);
  if (total === 0) return { total: 0, top: [], others: null };
  return {
    total,
    // each script by its pair: one code hash by type and by data is two rows
    top: named.map((e) => ({
      key: `${e.codeHash}:${e.hashType}`,
      label: scriptLabel(e),
      count: e.count,
      share: e.count / total,
      codeHash: e.codeHash,
      hashType: e.hashType,
      name: e.name,
    })),
    others: summary.scriptRest && {
      scripts: summary.scriptRest.scripts,
      count: summary.scriptRest.calls,
      share: summary.scriptRest.calls / total,
    },
  };
}

/** A count's share of the total, the one percentage (CH-14): `81.40%`, never a false `0.00%`. */
export function formatShare(count: number, total: number): string {
  if (!Number.isSafeInteger(count) || !Number.isSafeInteger(total) || count < 0 || count > total)
    throw new Error(`share: ${count} is not a part of ${total}`);
  return percentOf(BigInt(count), BigInt(total));
}

/** Same fixed UTC+8 calendar used by the indexer's ChainWindow day buckets. */
export function previousChainDay(now = Date.now()): string {
  return new Date(now + 8 * 60 * 60 * 1000 - 24 * 60 * 60 * 1000).toISOString().slice(0, 10);
}
export function completedYesterdayActivities(
  days: readonly DailyActivityStats[],
  now = Date.now()
): DailyActivityStats | undefined {
  const yesterday = previousChainDay(now);
  return days.find((day) => day.date.replace(/^(\d{4})(\d{2})(\d{2})$/, '$1-$2-$3') === yesterday);
}
/**
 * Each filter chip's count: its kind's activities (what that filter lists) and All, the day's
 * activities. One kind per activity, so the kinds make All.
 */
export function activityFilterCounts(
  summary: ActivityCounts
): Partial<Record<GlobalActivityFilter, number>> {
  return { all: summary.activityCount, ...summary.kindCounts };
}
