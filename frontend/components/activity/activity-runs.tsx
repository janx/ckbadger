'use client';
import { Fragment, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import {
  FoldedActivityRow,
  rowReadFails,
  type ActivityRowData,
} from '@/components/activity/activity-row';
import {
  foldRuns,
  readWindow,
  runKey,
  runSenders,
  runTokens,
  kindCount,
  type RunSubject,
} from '@/lib/activity-runs';
import { readable } from '@/components/activity-event-row';
import { sentField } from '@/lib/api-fields';
import { classifyActivity } from '@/lib/activity-classify';
import { partyIds, rowItems } from '@/lib/activity-parties';

/**
 * What a row's part draws, by which its boundary starts again (B4 third round): its transaction and
 * where it stands, so a row in the pool that commits is drawn anew, never left in an old error.
 */
function versionOf(r: FeedRow): string {
  return `${r.key}@${r.activity.blockNumber ?? 'pool'}`;
}

/** One row of a feed, with what its run is drawn and compared from. */
export interface FeedRow {
  /** The row's transaction hash: its React key, and its run's when it leads one. */
  key: string;
  /**
   * What the row is compared with its neighbours on (`lib/activity-runs.ts`); null for a row the
   * feed could not read, which is never folded and reports itself in its place.
   */
  subject: RunSubject | null;
  activity: ActivityRowData;
  /** Its title as its head draws it (`ActivityTitle`), for the folded run's head. */
  title: ReactNode;
  /** The class the feed gives the row (`ActivityRow`'s), given to its run too (a set-back row). */
  className?: string;
  /** Just arrived (a live feed's highlight). */
  fresh?: boolean;
  /**
   * The row moved, or acted on, the asset its feed is about (the owner's ruling 3 of the polish
   * review, 2026-11-26: a token's, a collection's or an m-NFT class's own feed, and an item's own
   * feed, the lead's follow-up A): it is never folded, but drawn whole, who moved how much and
   * when, and it ends the run before it. The feed reads it from what the route states of the row
   * (`asset-feed.tsx`, `movedFeedAsset`), never from its words. Absent on a feed that is about no
   * asset.
   */
  movedAsset?: boolean;
  /** The ordinary row. */
  row: ReactNode;
  /** Declared for the tests of the owner's ruling of 2026-12-08; read by the next commit. */
  member?: ReactNode;
}

/**
 * What a row is compared on (`lib/activity-runs.ts`): the title in words (`activityTitleText`), its
 * protocol actions and the code its items carry and its scripts called; and what a run counts: its
 * transaction's every party, by the route's ids and tags (`partyIds`, lane feed: the row draws some
 * of them, the address page its own alone), whose senders bit the run counts, and on a token row the
 * tokens its items moved, by their type script's hash (ruling 6 of gate P), from the row's stated
 * items (lane feed, part 4: the route's, of every party; the address page states its own). Null for
 * a row that cannot read one of its protocol actions (`rowReadFails`): it reports the error in its
 * place, so it is never folded (lane B4 fix round, review NOTE 1). Every other row has one, a
 * committed row and a pending row alike: its recognised codes are read from its row
 * (`recognizedTypes`, C7), never resolved per item, so no row stands alone for codes it cannot say
 * (a pending row folds with nothing anyway). A row that states no list is refused: an API older
 * than the page.
 */
export function runSubject(activity: ActivityRowData, title: string): RunSubject | null {
  if (rowReadFails(activity)) return null;
  // the API states the list on every row (empty where no recognised code ran): a row without it
  // is older than this page, refused by name through the one reader; a row whose list is no list
  // is not this API either
  const recognizedTypes = sentField(
    activity.recognizedTypes,
    `transaction ${activity.txHash}`,
    'recognizedTypes'
  );
  if (!Array.isArray(recognizedTypes))
    throw new Error(
      `transaction ${activity.txHash}: the row states recognizedTypes ${String(recognizedTypes)}, not a list`
    );
  return {
    title,
    txHash: activity.txHash,
    blockNumber: activity.blockNumber,
    isCellbase: activity.isCellbase,
    protocolActions: activity.protocolActions,
    typeCalls: activity.typeCalls,
    lockCalls: activity.lockCalls,
    recognizedTypes,
    parties: partyIds(activity),
    tokens:
      classifyActivity(activity).displayType === 'token'
        ? [
            ...new Set(
              rowItems(activity).flatMap((i) => (i.kind === 'token' ? [i.typeScriptHash] : []))
            ),
          ]
        : null,
  };
}

/**
 * What the runs carry to the next render (`ActivityRuns`), bound to the rows in the feed now (the
 * third read's Lb NOTE 9: it kept every row it ever drew, for the feed's life, the shape the stream's
 * day anchors were bound from in 2e): the rows drawn alone, whole (`drawn`, of the last render's,
 * those still in the feed, and this render's lone rows), and each row's run head (`heads`, this
 * render's runs). A row that left the feed is forgotten.
 */
export function runMemory(
  runs: readonly { run: readonly { key: string }[]; head: string | null }[],
  drawn: ReadonlySet<string>
): { drawn: Set<string>; heads: Map<string, string> } {
  const present = new Set(runs.flatMap(({ run }) => run.map((r) => r.key)));
  const next = new Set([...drawn].filter((key) => present.has(key)));
  const heads = new Map<string, string>();
  for (const { run, head } of runs) {
    if (head === null) next.add(run[0].key);
    else for (const r of run) heads.set(r.key, head);
  }
  return { drawn: next, heads };
}

/** A run's row's subject: a row in a run of two or more was compared, so it has one. */
function subjectOf(r: FeedRow): RunSubject {
  if (r.subject === null) throw new Error(`transaction ${r.key}: a row in a run has no subject`);
  return r.subject;
}

/**
 * Whether a row is never compared with its neighbours (`foldRuns`'s `alone`): a row the feed could
 * not read, which reports itself in its place (lane B4 fix round, review NOTE 1), and a row that
 * moved the asset its feed is about (ruling 3).
 */
function standsAlone(r: FeedRow): boolean {
  return r.subject === null || r.movedAsset === true;
}

/**
 * A feed's rows with its runs folded (readability lane B4, §7 point 6; the rule is
 * `lib/activity-runs.ts`, the owner's of Gate B): a run of two or more rows that did the same thing
 * and called the same script code is one `FoldedActivityRow`, opened in place to the ordinary rows;
 * every other row is itself. A run folds within the rows given: a paged feed folds within its page.
 *
 * A live feed adds rows above (a poll) and below (an older page) and never remounts or folds what
 * the reader has in front of them (lane B4 fix round):
 *
 * - each part is keyed by what it is, in one flat list: a row by its transaction (`key`), so a row
 *   that joins a run or leaves one keeps its own state; a run's head by the first of its rows it was
 *   drawn with, which a row arriving above or below it does not change, so its toggle keeps the
 *   focus;
 * - a run is open while any of its rows is one the reader has before them whole: in a run they
 *   opened, or drawn alone. A row arriving above or below an open run joins it open; a row drawn
 *   whole that an older page's first row continues starts a run drawn open, never folded under the
 *   reader; a folded run takes the rows in and stays folded. Folding a run puts all its rows away.
 *
 * A feed of a fixed number of rows (the home feed, the owner's ruling 2 of the polish review,
 * 2026-11-26) reads more rows than it draws and draws its first `maxRuns` runs, a run one row; it
 * opens no run in place (`onward`): its count goes on to the whole list, so the feed's row count
 * never changes under a poll or a click. It also says a routine kind once (`saidOnce`, the owner's
 * ruling on ask 3, 2026-11-27): that kind's runs among the rows read are one, and every other row
 * folds with its neighbours, in its place.
 */
export function ActivityRuns({
  rows,
  more,
  age = false,
  showScriptDetails = true,
  maxRuns,
  onward,
  saidOnce,
  wholeRows,
}: {
  rows: readonly FeedRow[];
  /**
   * Whether rows older than the last given are unread (a next page, the stream's older pages): the
   * last run of the rows given is then not final, the next row may continue it, and its counts
   * say "so far" (the lead's finding, the exactness lane's B9). Every feed that folds says it. A
   * kind said once (`saidOnce`) follows one rule a kind instead (`kindCount`, lane A6): members in
   * whole blocks, those counted in the whole blocks' window; every member in the cut block, "so far".
   */
  more: boolean;
  age?: boolean;
  showScriptDetails?: boolean;
  /**
   * How many runs the feed draws, the first of the rows given (the home feed's 8; absent: every
   * run). The rows after them were read and are not drawn: a run of consecutive rows is final
   * unless it ends at the rows' end with `more`, whether it is drawn last or not.
   */
  maxRuns?: number;
  /**
   * Where a run's count goes on to, for a feed that opens no run in place (the home feed's
   * /activities, where the same transactions stand in their places, their consecutive runs folded
   * by the same rule and opened there): its runs are never drawn open. A run opened there would
   * grow the page beside its neighbour, and the read a poll slides could take the opened run out of
   * the rows drawn, under the reader. Absent: a run opens in place.
   */
  onward?: string;
  /** Declared for the tests of the owner's ruling of 2026-12-08; read by the next commit. */
  lookInto?: { onward: string };
  /**
   * Whether a row's kind is said once among the rows given (`foldRuns`'s `saidOnce`), asked of the
   * row's subject: the home feed alone, which says a routine kind once (the owner's ruling on ask 3
   * of the polish review, 2026-11-27); every other row folds with its neighbours. A kind said once
   * is one run, which holds every row of its key given and stands where its newest stands. Its
   * rows do not stand together in time, so it never opens in place: such a feed goes `onward`. And
   * it may go on in the rows older than the given wherever its rows stand, so with `more` its counts
   * follow one rule a kind (`kindCount`, lane A6's third fix round): a kind with members in whole
   * blocks (`wholeRows`) counts those and says the whole blocks' window (`readWindow`, lane A6, the
   * owner's ruling on board 11's ask 1 as recommended: "87 transactions in 56 min"), in place of
   * "so far"; a kind whose every member lies in the read's cut block counts them "so far", main's
   * words; without `more` every kind counts all its rows.
   */
  saidOnce?: (subject: RunSubject) => boolean;
  /**
   * How many of the rows given, from the newest, lie in whole blocks (`wholeBlockRows`), on a feed
   * that says a kind once: the rest are the read's cut block, drawn where they were read (a row
   * that states one fact claims nothing past itself) and held to no window (lane A6's third fix
   * round, the lead's decision).
   */
  wholeRows?: number;
}) {
  if (maxRuns !== undefined && (!Number.isSafeInteger(maxRuns) || maxRuns <= 0))
    throw new Error(`a feed draws a positive whole number of runs, not ${maxRuns}`);
  if (saidOnce !== undefined && onward === undefined)
    throw new Error(
      'a feed that joins a key’s runs opens none in place: a joined run’s rows do not stand together in time'
    );
  if (
    saidOnce !== undefined &&
    (wholeRows === undefined ||
      !Number.isSafeInteger(wholeRows) ||
      wholeRows < 0 ||
      wholeRows > rows.length)
  )
    throw new Error(
      `a feed that says a kind once says how many of its rows lie in whole blocks, not ${wholeRows}`
    );
  // the list the rows stand in, which each run's toggle names (aria-controls)
  const listId = useId();
  // the rows of the runs the reader opened, by their keys
  const [opened, setOpened] = useState<ReadonlySet<string>>(() => new Set());
  // the rows drawn alone, whole, as the last render committed them
  const drawn = useRef(new Set<string>());
  // a row's run's head, by the row's key: the first of its rows the run was drawn with
  const heads = useRef(new Map<string, string>());
  const taken = new Set<string>();
  // each row's place among the rows given, newest first: whole blocks are the first `wholeRows`
  const at = new Map(rows.map((r, i) => [r.key, i]));
  // a row's kind is said once (asked of a row compared, never of one that stands alone)
  const once = (r: FeedRow) => saidOnce !== undefined && saidOnce(subjectOf(r));
  const everyRun = foldRuns(rows, (r) => runKey(subjectOf(r)), standsAlone, { saidOnce: once });
  const shown = maxRuns === undefined ? everyRun : everyRun.slice(0, maxRuns);
  const lastRow = rows[rows.length - 1];
  // whether a run may go on past the rows read, while older rows are unread: a run of consecutive
  // rows only when it ends at their end; a kind said once wherever its rows stand
  const goesOn = (run: readonly FeedRow[]) =>
    more && (once(run[0]) || run[run.length - 1] === lastRow);
  const runs = shown.map((run) => {
    if (run.length === 1) return { run, head: null, isOpen: true };
    const head =
      run.map((r) => heads.current.get(r.key)).find((h) => h !== undefined && !taken.has(h)) ??
      run[0].key;
    taken.add(head);
    const isOpen =
      onward === undefined && run.some((r) => opened.has(r.key) || drawn.current.has(r.key));
    return { run, head, isOpen };
  });
  useEffect(() => {
    const memory = runMemory(runs, drawn.current);
    drawn.current = memory.drawn;
    heads.current = memory.heads;
  });
  const toggle = (run: readonly FeedRow[], isOpen: boolean) => {
    if (isOpen) for (const r of run) drawn.current.delete(r.key);
    setOpened((was) => {
      const next = new Set(was);
      for (const r of run) {
        if (isOpen) next.delete(r.key);
        else next.add(r.key);
      }
      return next;
    });
  };
  return (
    // one element in every state, so no row remounts as runs open and fold (a block, as the rows)
    <div id={listId} data-role="feed-rows">
      {runs.flatMap(({ run, head, isOpen }) => {
        const [lead] = run;
        // each row, and each run's head, fails in its place (ruling D7): what a row cannot read
        // (a lock the decision refuses) is said where the row stands, the others drawn
        if (head === null)
          return [
            <Fragment key={lead.key}>
              {readable(lead.key, () => lead.row, versionOf(lead))}
            </Fragment>,
          ];
        // drawn inside the run's boundary, so a run that cannot be counted (no party of a
        // transaction sent) is refused in its place, as a row is
        const folded = () => {
          // a kind said once, older rows unread: one rule a kind (lane A6's third fix round). With
          // members in whole blocks it counts those and says their window, read inside the run's
          // boundary, so a row with no time fails here; with every member in the cut block it
          // counts them "so far". Any other run counts its rows.
          const tally =
            more && once(lead)
              ? kindCount(run, (r) => (at.get(r.key) as number) < (wholeRows as number))
              : null;
          const counted = tally === null ? run : tally.counted;
          return (
            <FoldedActivityRow
              rows={run.map((r) => r.activity)}
              counted={counted.length}
              // a run of cellbases has no sender to count (none of them has an input)
              senders={lead.activity.isCellbase ? null : runSenders(counted.map(subjectOf))}
              tokens={runTokens(counted.map(subjectOf))}
              title={lead.title}
              showScriptDetails={showScriptDetails}
              age={age}
              className={lead.className}
              fresh={run.some((r) => r.fresh)}
              final={!goesOn(run)}
              span={
                tally?.words === 'window'
                  ? readWindow(rows.slice(0, wholeRows).map((r) => r.activity))
                  : undefined
              }
              {...(onward === undefined
                ? { open: isOpen, controls: listId, onToggle: () => toggle(run, isOpen) }
                : { onward })}
            />
          );
        };
        const headed = <Fragment key={`run:${head}`}>{readable(head, folded)}</Fragment>;
        return isOpen
          ? [
              headed,
              ...run.map((r) => (
                <Fragment key={r.key}>{readable(r.key, () => r.row, versionOf(r))}</Fragment>
              )),
            ]
          : [headed];
      })}
    </div>
  );
}
