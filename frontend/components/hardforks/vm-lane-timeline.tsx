'use client';

import {
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type RefObject,
} from 'react';
import { useElementWidth } from '@/hooks/useElementWidth';
import { usePointerPlace, type PointerPlace } from '@/hooks/usePointerPlace';
import { Pager } from '@/components/ui/pager';
import {
  DOT_HIT_PX,
  DeploymentEvidence,
  DeploymentReadout,
  ScriptDeploymentTimeline,
  deploymentReading,
  markName,
  typeIdWhose,
  useDeploymentReadout,
} from '@/components/hardforks/script-deployment-timeline';
import { DATA_COLOR, DATA_KEY } from '@/lib/design-tokens';
import { color, inkOnFill } from '@/lib/palette';
import { useTheme } from '@/hooks/useTheme';
import { formatExactDecimal } from '@/lib/exact-integer';
import { formatCount, countNoun } from '@/lib/format-count';
import { readingsByShape, unitNode, type Reading } from '@/components/ui/units';
import { STATUS_LINE_HEIGHT_PX } from '@/lib/status-line-fit';
import { formatUtc8Date } from '@/lib/utils';
import type {
  HardforkHashTypeLaneF2,
  HardforkScriptDeployment,
  HardforkTypeIdBinding,
} from '@/lib/api';
import { formatBlockNumber } from '@/lib/format-block';
import { SVG_TEXT, lineAscentPx, wrapWords } from '@/lib/chart-type';
import { advancePx, descentPx, tightLinePx } from '@/lib/type-metrics';

export interface EditionMark {
  shortName: string;
  activationEpoch: number;
  /** The UTC+8 day the edition's activation epoch started. */
  activationDate: string;
}

interface Props {
  /** The two editions in activation order: the one that added VM1, then the one that added VM2. */
  editions: readonly [EditionMark, EditionMark];
  lanes: readonly HardforkHashTypeLaneF2[];
  deployments: HardforkScriptDeployment[];
  genesisMs: number;
  tipMs: number;
  tipEpoch: number;
}

/** The lanes in VM order, as the API sends them (R11). */
export const LANE_ORDER = ['type', 'data1', 'data2', 'data'] as const;
type Lane = (typeof LANE_ORDER)[number];
/**
 * What a lane is, in plain words (readability plan P4: the lanes are named in plain words, their
 * hash type second): the protocol's rule for each hash type (RFC 0032 and 0051): `type` runs on
 * the newest VM the chain runs, each data hash type pins one VM.
 */
const LANE_TEXT: Record<Lane, string> = {
  type: 'follows the newest VM',
  data1: 'pinned to VM1',
  data2: 'pinned to VM2',
  data: 'pinned to VM0',
};
/**
 * What a lane's live references are, the title over its count (polish lane H3, fix round 2,
 * READ-H3-2 R2): references, not cells. A live cell's lock and its type each count where it names
 * what the lane counts, so a cell whose lock and type both do counts twice.
 */
export function laneLiveTitle(hashType: Lane, live: string): string {
  const what =
    hashType === 'type'
      ? 'name a Type ID these versions were bound to'
      : `pin a version the registry pins with ${hashType}`;
  return `${live} live references: the locks and types of today’s live cells that ${what} (a cell whose lock and type both do counts twice)`;
}
/**
 * What a lane's version count counts (polish lane H3, fix round 2, READ-H3-2 R7). On `type`, the
 * versions bound to a Type ID: each has a dot at each binding. On a data lane, the versions the
 * registry pins with that hash type, deployed or not: a dot stands only for one whose code was
 * first deployed after the hash type's edition (`edition`; `null` for `data`, valid from genesis),
 * so the count can be more than the lane's versions with a dot.
 */
export function laneVersionsTitle(hashType: Lane, count: number, edition: string | null): string {
  const versions = `${count.toLocaleString('en-US')} known ${countNoun(count, 'version')}`;
  if (hashType === 'type') return `${versions}: bound to a Type ID, a dot at each binding`;
  const after = edition === null ? '' : ` after ${edition} brought ${hashType}`;
  return `${versions}: the registry pins them with ${hashType}, deployed or not; a dot for each whose code was first deployed${after}`;
}
/**
 * What an empty lane says on its bar and its phone header line (READ-H3-2 R6): the base its count
 * stands on. A data lane counts what the registry pins, so a lane with none says that, never "no
 * known script", which a cell naming a known version with that hash type would contradict (the
 * edition's card counts what cells have referenced).
 */
const EMPTY_LANE: Record<Lane, string> = {
  type: 'none bound',
  data1: 'none registered',
  data2: 'none registered',
  data: 'none registered',
};
/**
 * The VMs are one hue, deeper for newer: the board's encoding, in even steps of 0.14. A VM's name
 * is written on its bar, so every step keeps the jade where one of the two fill inks reads at
 * 4.5 : 1 in both themes (readability page lane P4, the notes' F1 follow-up: VM2 at 0.55 sat in
 * the night's mid-tone band, where the bright ink read 3.81 : 1 and the well's 4.13 : 1). At 0.44
 * by night the bright ink reads 5.11 : 1 (Lc 71), by day 7.78 : 1; at 0.30, 7.51 and 9.73.
 */
const VM_OPACITY = { VM0: 0.16, VM1: 0.3, VM2: 0.44 } as const;
const UTC8_MS = 8 * 3_600_000;
/** On a phone, the clear space kept above the first lane's header line for the rules. */
const LANE_HEAD_CLEAR = 4;
/** A glyph of an edition block's sub-line (the note size), for keeping labels apart. */
export const CHAR_PX = advancePx(SVG_TEXT.note);
/**
 * The plot's name, inside it at the top-left (hierarchy v3, R13): the page's former section title.
 * What a dot and a dash are is the key's over the figure (readability plan P4: a key a tier-1
 * figure needs is a drawn legend, not a hint in its name); the name was "… · dots: when each
 * known script version was deployed". 33 characters, 237.6 px at 12 px: one line on a 360 phone.
 */
const PLOT_TITLE = 'which VM runs a script, over time';
/** A lane's dot (r 3, the well's fill in a bright ring) and its not-yet-valid dash (2 on, 4 off). */
const DOT = { r: 3, fill: 'var(--c-base-bg)', stroke: 'var(--c-text-bright)' } as const;
const NOT_YET = { stroke: 'var(--c-text-ghost)', dash: '2 4' } as const;
/** A dot's ring's edge from its centre, over and under it: its radius and half its 1 px ring. */
const DOT_FOOT = DOT.r + 0.5;

/**
 * Lane HF7 (board 15, ask 5, the owner: "建议做"; the proposal pictures of lane E6's fix round): since
 * the lanes stack their dots the plot is 192 px taller (320 on a phone), and the row that names a
 * pointed dot fell under the first screen. While any part of the plot is in the window, the row
 * stands at the window's foot: sticky in the plot's span (from the svg's top to the row), its foot
 * over the 26 px status line, the phone's safe area and 8 px of room under its words
 * (`--readout-foot`), lifted by `--readout-lift` ({@link readoutLift}); once the plot has scrolled
 * out above or below, it rests in its place, 12 px under the plot, the same element in the same
 * place in the document (the reading order and the keyboard's are main's). At the foot it covers,
 * on the ground there (`sky-bottom`, the sky's foot behind it), the room of its tallest reading: its
 * words from that room's top and, under them, the same ground down past the status line (its
 * `::after`), so a reading never grows over the dot it names; what it covers is never read
 * (`covered`) and a focused dot under it is moved clear (`keepClear`). In its place the plot's span
 * clips that ground away (`overflow-y: clip`), so the flow is main's: the row as tall as what it
 * reads, nothing moved when it sticks or rests.
 *
 * Fix round (READ-HF7 H1b): all of that but the margin holds only where the browser clips
 * (`@supports (overflow: clip)`). One that does not (Safari before 16) left the span unclipped,
 * and the ground under the row in its place covered what stands under it: the evidence, today's
 * use, the caption, the cards. There the row is main's, in its place under the plot.
 */
const READOUT_FRAME = [
  'mt-3',
  'supports-[overflow:clip]:sticky supports-[overflow:clip]:z-30',
  'supports-[overflow:clip]:bg-[var(--c-sky-bottom)]',
  'supports-[overflow:clip]:bottom-[calc(var(--readout-foot)+var(--readout-lift,0px))]',
  'supports-[overflow:clip]:after:absolute supports-[overflow:clip]:after:inset-x-0',
  'supports-[overflow:clip]:after:top-full supports-[overflow:clip]:after:h-screen',
  "supports-[overflow:clip]:after:bg-[var(--c-sky-bottom)] supports-[overflow:clip]:after:content-['']",
].join(' ');
/** The room under the row's words at the window's foot, px (the proposal's). */
const FOOT_ROOM_PX = 8;
const READOUT_FOOT = `calc(${STATUS_LINE_HEIGHT_PX}px + env(safe-area-inset-bottom, 0px) + ${FOOT_ROOM_PX}px)`;
/** How far a focused dot under the row is moved over its top. */
const CLEAR_PX = 4;

/**
 * How much the row is lifted at the window's foot (lane HF7): the room of its tallest reading less
 * what it reads now, so its words stand at that room's top whatever it reads. A reading taller than
 * that room is one the row does not measure: refused, with both heights.
 */
export function readoutLift(wordsPx: number, roomPx: number): number {
  if (roomPx < wordsPx)
    throw new Error(
      `the script version readout reads ${wordsPx} px of words in a room measured at ${roomPx} px: it shows a reading it does not measure`
    );
  return roomPx - wordsPx;
}

/** Keep `--readout-lift` on the row's frame, before paint, whenever its words or its room resize. */
function useReadoutLift(frame: RefObject<HTMLDivElement | null>): void {
  useLayoutEffect(() => {
    // Fix round (READ-HF7 H2): the frame, its row's words and its measured room are drawn whatever
    // the data (this timeline's frame; ReadoutRow's words, and its layer for the `measure` this
    // timeline always gives), so only a change of the code could leave one out: a test holds that
    // structure (hardforks-readout-in-sight), and nothing here refuses at render time
    const el = frame.current;
    const words = el?.querySelector('[data-readout-words]');
    const room = el?.querySelector('[data-readout-measure]');
    if (!el || !words || !room) return undefined;
    const lift = () =>
      el.style.setProperty(
        '--readout-lift',
        `${readoutLift(words.getBoundingClientRect().height, room.getBoundingClientRect().height)}px`
      );
    // The first lift comes from the observer's first report (it reports every element it is given,
    // before the frame's first paint), never from this effect: a reading taller than the measured
    // room, which a future name could make (READ-HF7 H10), is then refused in the observer's
    // callback, an error the page outlives (the lift left as it was), not a throw in React's commit
    // that took the whole page to its error boundary.
    const observer = new ResizeObserver(lift);
    observer.observe(words);
    observer.observe(room);
    return () => observer.disconnect();
  }, [frame]);
}

/**
 * Every reading a dot of the figure shows (lane HF7), one of each shape (`readingsByShape`: two
 * readings of one shape break alike): a lane dot's, with its binding on `type`, and a strip dot's.
 * The row measures the tallest of them.
 */
function readoutReadings(
  deployments: readonly HardforkScriptDeployment[],
  editions: readonly [EditionMark, EditionMark],
  genesisMs: number
): Reading[] {
  const { marks } = laneMarks(deployments, {
    type: genesisMs,
    data1: dayStartMs(editions[0].activationDate),
    data2: dayStartMs(editions[1].activationDate),
    data: genesisMs,
  });
  return readingsByShape([
    ...LANE_ORDER.flatMap((lane) =>
      marks[lane].map((mark) => deploymentReading(mark.deployment, mark.binding))
    ),
    ...deployments.filter(onNoLane).map((deployment) => deploymentReading(deployment, null)),
  ]);
}

/*
 * The figure's words stand in tight lines of their roles (lib/chart-type.ts), so its bands and
 * baselines follow from the roles (readability plan 2026-11-18, lane F3).
 */
/** The plot's name at the label size. */
const NAME_PX = SVG_TEXT.label;
export const NAME_CHAR_PX = advancePx(NAME_PX);
/** The hint under the title, a tight label line below it (15 px). */
export const PLOT_NAME_LINE = tightLinePx(NAME_PX);
/** The name's first line stands 2 px under the svg's top. */
const PLOT_NAME_PAD = 2;
const PLOT_NAME_Y = PLOT_NAME_PAD + lineAscentPx(NAME_PX);
/** Clear space between the name band and the edition labels under it. */
const PLOT_NAME_GAP = 5;
/** Glyph width of the edition names, set at the title size. */
export const EDITION_CHAR_PX = advancePx(SVG_TEXT.title);
/**
 * An edition block: its name (the title size) over its epoch (the note size), 6 px under the
 * name band: their baselines 18.45 and 33.9 under it (were 18 and 33, where the two lines met);
 * the clear space kept between two blocks side by side.
 */
const BLOCK_PAD = 6;
const EDITION_LINES = tightLinePx(SVG_TEXT.title) + tightLinePx(SVG_TEXT.note);
const NAME_Y = BLOCK_PAD + lineAscentPx(SVG_TEXT.title);
const SUB_Y = BLOCK_PAD + tightLinePx(SVG_TEXT.title) + lineAscentPx(SVG_TEXT.note);
const BLOCK_GAP = 8;
/**
 * A block that would crowd the one before it drops a whole row — name over epoch, together —
 * so its epoch never reads as the other edition's (390 px: Meepo's epoch sat under Mirana's).
 * A row is the block's two lines and 3 px: 34.5 px (was 34).
 */
const BLOCK_ROW = EDITION_LINES + 3;
/**
 * Under the edition rows, on the desktop, the count column's head ("live references", a note
 * line) 3 px under them and 8.5 px over the lanes; on a phone 24.5 px of air.
 */
const LIVE_HEAD = { gap: 3, over: 8.5 } as const;
const PHONE_AIR = 24.5;
/**
 * A desktop lane's head (the head size) over its note, 4 px under the lane's top: baselines 16.1
 * and 31.4 (were 17 and 31, where the two lines met).
 */
const LANE_PAD = 4;
const HEAD_Y = LANE_PAD + lineAscentPx(SVG_TEXT.head);
const NOTE_Y = LANE_PAD + tightLinePx(SVG_TEXT.head) + lineAscentPx(SVG_TEXT.note);
/**
 * A phone lane's two header lines, from the lane's top: its words alone on the first, its hash
 * type and its count on the second (a tight label line under it). The words stand alone so the
 * longest of them and the widest count never share a line (at a 360 phone's 326 px, "follows the
 * newest VM" is 151.2 px and "1,830,780 · 59 versions" 165.6, 9.2 px apart; on the second line
 * "hash_type data1" is 108 px beside it, 52.4 px apart).
 */
const HEADER_Y = lineAscentPx(SVG_TEXT.label);
const HEADER2_Y = tightLinePx(SVG_TEXT.label) + lineAscentPx(SVG_TEXT.label);
/** The years under the lanes, 5 px under them, and "now" a label line under the years. */
const YEAR_GAP = 5;

/** An edition's activation day as an instant on the axis: that UTC+8 day's start. */
export function dayStartMs(day: string): number {
  const ms = Date.parse(`${day}T00:00:00+08:00`);
  if (!Number.isFinite(ms)) throw new Error(`Invalid hardfork activation date ${day}`);
  return ms;
}

/**
 * A lane's dots stacked downward (lane E6, board 12 ask 4, ruled as recommended; the proposal
 * pictures of lane H3's fix round): the type lane held 292 dots in two rows, 227 of 291 neighbours
 * under 3 px apart at 1440, so a dot could be neither told apart nor pointed at. One rule for every
 * lane: in time order each dot takes the first row where it stands `DOT_GAP` clear of that row's
 * last dot (a dot is 6 px and its ring 1 px, so two such dots at most touch), and a new row only
 * where no row has room. A dot's x stays its event's time; the row it lands in is room, never a
 * kind (the key says so). A lane keeps `MIN_DOT_ROWS`, the two it had, so a lane whose dots
 * collide nowhere stands as it was.
 */
const DOT_GAP = 7;
/** One dot row under the next. */
const DOT_ROW = 8;
const MIN_DOT_ROWS = 2;
/**
 * The rule needs a lane's dots in time order (`laneMarks` sorts them); dots out of it are refused,
 * naming the lane and the version, block and time of the dot that broke the order and of the one
 * before it (lane E6 fix round, READ-E6 E4: it named two pixel x's, which point at nothing).
 */
export function laneDotRows(marks: readonly LaneMark[], x: (ms: number) => number): number[] {
  const last: number[] = [];
  return marks.map((mark, k) => {
    const before = marks[k - 1];
    if (before && mark.atMs < before.atMs)
      throw new Error(
        `the ${mark.lane} lane's dots are out of time order: ${markWhere(mark)} comes after ${markWhere(before)}`
      );
    const at = x(mark.atMs);
    const free = last.findIndex((end) => at - end >= DOT_GAP);
    const row = free === -1 ? last.length : free;
    last[row] = at;
    return row;
  });
}

/** A lane mark's version, its binding's block on `type`, and its time, for an error. */
function markWhere(mark: LaneMark): string {
  const block = mark.binding ? ` (block ${formatBlockNumber(mark.binding.blockNumber)})` : '';
  return `script version ${mark.deployment.versionHash}${block} at ${new Date(mark.atMs).toISOString()}`;
}

/**
 * One dot on a lane (polish lane H3, board 6 ask 1). On `type`: a binding of a known version to a
 * Type ID, at its block (the chain's record, `typeIdBindings`: the blocks where the Type ID starts
 * running the version). On a data lane: a known version the registry pins with that hash type, at
 * its code's first deployment. A dot stands at its own event's time, never moved (fix round,
 * READ-H3 H3: a dot moved to its edition's day stood where nothing happened on chain).
 */
export interface LaneMark {
  /**
   * The readout's key, one a dot: the lane, the version and, on `type`, the binding (its block,
   * Type ID, transaction and output: one block can hold two bindings of one version under one Type
   * ID, READ-H3-2 R4).
   */
  key: string;
  lane: Lane;
  deployment: HardforkScriptDeployment;
  /** The binding a `type` dot stands for; null on a data lane. */
  binding: HardforkTypeIdBinding | null;
  /** Where the dot stands on the time axis (ms): its binding's or its deployment's time. */
  atMs: number;
}

/** The data hash types, the lanes whose dots are the registry's declarations. */
export const DATA_LANES = ['data1', 'data2', 'data'] as const;
export type DataLane = (typeof DATA_LANES)[number];

/**
 * The lanes' dots, each lane's in time order: THE reading of the deployments onto the lanes; and,
 * per data lane, the versions the registry pins with its hash type whose code was deployed before
 * that hash type was valid (`validFrom`, the edition's day): no dot stands for them, since a dot at
 * the deployment would put the hash type before its edition (lane O's 2019 genesis binary on data1)
 * and a dot anywhere else would mark a time where nothing happened. The page says them in words.
 */
export function laneMarks(
  deployments: readonly HardforkScriptDeployment[],
  validFrom: Readonly<Record<Lane, number>>
): { marks: Record<Lane, LaneMark[]>; early: Record<DataLane, HardforkScriptDeployment[]> } {
  const marks: Record<Lane, LaneMark[]> = { type: [], data1: [], data2: [], data: [] };
  const early: Record<DataLane, HardforkScriptDeployment[]> = { data1: [], data2: [], data: [] };
  for (const deployment of deployments) {
    if (!deployment.hashTypes || !deployment.typeIdBindings)
      throw new Error(`script deployment ${deployment.versionHash} has no lanes stated`);
    for (const binding of deployment.typeIdBindings)
      marks.type.push({
        key: `type ${deployment.versionHash} ${binding.blockNumber} ${binding.typeIdHash} ${binding.txIndex}:${binding.outputIndex}`,
        lane: 'type',
        deployment,
        binding,
        atMs: binding.timestampMs,
      });
    for (const lane of DATA_LANES) {
      if (!deployment.hashTypes.includes(lane)) continue;
      if (deployment.timestampMs < validFrom[lane]) {
        early[lane].push(deployment);
        continue;
      }
      marks[lane].push({
        key: `${lane} ${deployment.versionHash}`,
        lane,
        deployment,
        binding: null,
        atMs: deployment.timestampMs,
      });
    }
  }
  for (const lane of LANE_ORDER)
    marks[lane].sort((a, b) => a.atMs - b.atMs || a.key.localeCompare(b.key));
  for (const lane of DATA_LANES)
    early[lane].sort(
      (a, b) => a.timestampMs - b.timestampMs || a.versionHash.localeCompare(b.versionHash)
    );
  return { marks, early };
}

/** A version on no lane: never bound to a Type ID, and registered under no data hash type. */
export function onNoLane(deployment: HardforkScriptDeployment): boolean {
  return (
    deployment.typeIdBindings!.length === 0 &&
    !deployment.hashTypes!.some((hashType) => hashType !== 'type')
  );
}

/**
 * Which VM runs a script, over time (CH-40): genesis to now with the two edition lines, one lane
 * per hash type with its VM segments, the known script versions as dots ({@link laneMarks}: on
 * `type` each binding to a Type ID, on a data lane each version the registry pins that way; dots
 * close in time stacked downward, {@link laneDotRows}), and
 * each lane's live references from R11 (CH-41). The versions on no lane are a count under the
 * lanes, their strip on demand. Lanes follow the protocol rule — `type` follows the newest VM,
 * each data hash type pins one — and nothing more. Below 640 px the labels move above each lane so
 * the time axis keeps the full width.
 */
export function VmLaneTimeline({
  editions,
  lanes,
  deployments,
  genesisMs,
  tipMs,
  tipEpoch,
}: Props) {
  const [ref, width] = useElementWidth<HTMLDivElement>(1);
  // One readout for lane dots and strip dots (R6): hover names a version, a tap pins it.
  const readout = useDeploymentReadout();
  // Lane HF7: the row's frame at the window's foot, the room it measures, its lift
  const frameRef = useRef<HTMLDivElement>(null);
  const spanRef = useRef<HTMLDivElement>(null);
  useReadoutLift(frameRef);
  const measure = useMemo(
    () => readoutReadings(deployments, editions, genesisMs),
    [deployments, editions, genesisMs]
  );
  /**
   * Whether a mark's box (client `top` to `bottom`) is under what the row covers (lane HF7): its
   * frame, and under it the ground the plot's span does not clip, from the frame's top to the
   * span's foot (at the window's foot the window's foot and past it; in its place the frame alone).
   */
  const covered = (top: number, bottom: number) => {
    const frame = frameRef.current;
    const span = spanRef.current;
    return (
      frame !== null &&
      span !== null &&
      bottom > frame.getBoundingClientRect().top &&
      top < span.getBoundingClientRect().bottom
    );
  };
  /** A mark the keyboard focused under the row: the window moves it clear of the row (lane HF7). */
  const keepClear = (mark: Element) => {
    const frame = frameRef.current;
    const box = mark.getBoundingClientRect();
    if (frame === null || !covered(box.top, box.bottom)) return;
    window.scrollBy({
      top: box.bottom - frame.getBoundingClientRect().top + CLEAR_PX,
      behavior: 'instant',
    });
  };
  const { resolved: theme } = useTheme();
  /** A word on a VM's bar: the one ink its fill calls for in this theme (DY-03, inkOnFill). */
  const onBar = (vm: keyof typeof VM_OPACITY) =>
    color(inkOnFill(theme, DATA_KEY, VM_OPACITY[vm]).ink);
  if (!(genesisMs < tipMs)) throw new Error('VM lane timeline needs a tip after genesis');
  if (lanes.map((lane) => lane.hashType).join() !== LANE_ORDER.join())
    throw new Error(`hash-type lanes out of VM order: ${lanes.map((l) => l.hashType).join()}`);
  const [vm1, vm2] = editions;
  const t1 = dayStartMs(vm1.activationDate);
  const t2 = dayStartMs(vm2.activationDate);
  if (!(genesisMs < t1 && t1 < t2 && t2 <= tipMs))
    throw new Error('hardfork activations must lie in order between genesis and the tip');
  const { marks, early } = laneMarks(deployments, {
    type: genesisMs,
    data1: t1,
    data2: t2,
    data: genesisMs,
  });
  for (const lane of LANE_ORDER)
    for (const mark of marks[lane])
      if (mark.atMs < genesisMs || mark.atMs > tipMs)
        throw new Error(
          `script version ${mark.deployment.versionHash} on the ${lane} lane at ${mark.atMs} lies outside the indexed chain time`
        );
  const narrow = width !== null && width < 640;
  const left = narrow ? 8 : 190;
  const right = narrow ? 8 : 150;
  const w = width ?? 0;
  const x = (t: number) => left + ((t - genesisMs) / (tipMs - genesisMs)) * (w - left - right);
  // Edition label blocks (name over epoch): a block that would run off the right edge turns left
  // of its rule, and a block that would touch one already placed takes the next row down.
  const genesisDate = formatUtc8Date(genesisMs);
  const genesisBlock = {
    row: 0,
    x0: left,
    x1: left + Math.max('genesis'.length * EDITION_CHAR_PX, genesisDate.length * CHAR_PX),
  };
  const editionLabels = editions.reduce<
    {
      edition: EditionMark;
      at: number;
      sub: string;
      turn: boolean;
      row: number;
      x0: number;
      x1: number;
    }[]
  >((placed, edition) => {
    const at = x(dayStartMs(edition.activationDate));
    const epoch = `epoch ${formatExactDecimal(String(edition.activationEpoch), 'edition epoch')}`;
    const sub = narrow ? epoch : `${epoch} · ${edition.activationDate}`;
    const span = Math.max(edition.shortName.length * EDITION_CHAR_PX, sub.length * CHAR_PX);
    const turn = at + 6 + span > w;
    const x0 = turn ? at - 6 - span : at + 6;
    const taken = [genesisBlock, ...placed];
    let row = 0;
    while (
      taken.some((b) => b.row === row && x0 < b.x1 + BLOCK_GAP && b.x0 < x0 + span + BLOCK_GAP)
    )
      row++;
    return [...placed, { edition, at, sub, turn, row, x0, x1: x0 + span }];
  }, []);
  const labelRows = 1 + Math.max(0, ...editionLabels.map((l) => l.row));
  // The name takes one line where it fits; else the title over the hint, each broken between words
  // where it does not fit the plot either (the hint at 12 px is 352.8 px: a 360 phone's 328 px
  // plot takes it on two lines).
  // The name takes one line where it fits (237.6 px), else breaks between words.
  const nameOneLine = PLOT_TITLE.length * NAME_CHAR_PX <= w;
  const nameLines = nameOneLine ? [PLOT_TITLE] : wrapWords(PLOT_TITLE, NAME_PX, w);
  const band = PLOT_NAME_PAD + nameLines.length * PLOT_NAME_LINE + PLOT_NAME_GAP;
  const top =
    band +
    BLOCK_PAD +
    EDITION_LINES +
    (labelRows - 1) * BLOCK_ROW +
    (narrow ? PHONE_AIR : LIVE_HEAD.gap + tightLinePx(SVG_TEXT.note) + LIVE_HEAD.over);
  /**
   * Where a lane's bar and its dot rows sit, from the lane's top: a bar holds its VM's note line
   * and half a pixel over and under it (16 px; a phone's was 14, under the 15 px line), on a
   * phone 3 px under its two header lines; the first dot row 8 px under the bar, the next ones
   * `DOT_ROW` apart, as many as the lane's dots need ({@link laneDotRows}, two at least), and the
   * next lane 11 px under the lowest row's dots (4.5 on the desktop): with two rows 79 px a lane on
   * a phone and 46 on the desktop, as before the stacking. Every number here follows from the
   * width and the data, so the figure's height is known in the render, before paint.
   */
  const barH = tightLinePx(SVG_TEXT.note) + 1;
  const phoneBarY = 2 * tightLinePx(SVG_TEXT.label) + 3;
  const bar = narrow
    ? { y: phoneBarY, h: barH, dot0: phoneBarY + barH + 8 }
    : { y: 6, h: barH, dot0: 30 };
  /** A dot row's centre, from its lane's top. */
  const dotY = (row: number) => bar.dot0 + row * DOT_ROW;
  // The svg draws only in a box wider than the plot's two columns: before that there is no axis
  // (no width, `x` runs backwards), so no dot is placed and no row read.
  const drawable = width !== null && width > left + right;
  const rowsOf = Object.fromEntries(
    LANE_ORDER.map((lane) => [lane, drawable ? laneDotRows(marks[lane], x) : []])
  ) as Record<Lane, number[]>;
  const rowCount = (lane: Lane) => Math.max(MIN_DOT_ROWS, ...rowsOf[lane].map((row) => row + 1));
  const laneTop: Record<Lane, number> = { type: 0, data1: 0, data2: 0, data: 0 };
  let bottom = top;
  for (const lane of LANE_ORDER) {
    laneTop[lane] = bottom;
    bottom += dotY(rowCount(lane) - 1) + (narrow ? 14 : 8);
  }
  /** A word in a bar stands on the line centred in it. */
  const barLabelY = (barH - tightLinePx(SVG_TEXT.note)) / 2 + lineAscentPx(SVG_TEXT.note);
  const yearY = bottom + YEAR_GAP + lineAscentPx(SVG_TEXT.label);
  const nowY = yearY + tightLinePx(SVG_TEXT.label);
  // the years' line and "now"'s, 5 px under the lanes and 9 px over the foot: 44 px as before
  const height = bottom + YEAR_GAP + 2 * tightLinePx(SVG_TEXT.label) + 9;
  /**
   * PB-02: the vertical spans a rule may run through. On a phone each lane's header line (its label
   * and count) is its own line, so the edition and year rules run behind the bars and dots only.
   */
  const laneSpans: [number, number][] = LANE_ORDER.map((lane, i) => [
    laneTop[lane] + bar.y - 2,
    (i + 1 < LANE_ORDER.length ? laneTop[LANE_ORDER[i + 1]] : bottom) - 6,
  ]);
  const ruleSpans = (from: number): [number, number][] =>
    narrow
      ? [
          ...(from < top - LANE_HEAD_CLEAR
            ? [[from, top - LANE_HEAD_CLEAR] as [number, number]]
            : []),
          ...laneSpans,
        ]
      : [[from, bottom]];
  const firstYear = new Date(genesisMs + UTC8_MS).getUTCFullYear() + 1;
  const lastYear = new Date(tipMs + UTC8_MS).getUTCFullYear();
  const allYears = Array.from(
    { length: Math.max(0, lastYear - firstYear + 1) },
    (_, i) => firstYear + i
  );
  const yearX = (year: number) => x(Date.UTC(year, 0, 1) - UTC8_MS);
  // Every year while labels fit, else every other one.
  const yearStep = allYears.length > 1 && yearX(allYears[1]) - yearX(allYears[0]) < 34 ? 2 : 1;
  const years = allYears.filter((_, i) => i % yearStep === 0);
  const segments: Record<Lane, [number, number, keyof typeof VM_OPACITY][]> = {
    type: [
      [genesisMs, t1, 'VM0'],
      [t1, t2, 'VM1'],
      [t2, tipMs, 'VM2'],
    ],
    data1: [[t1, tipMs, 'VM1']],
    data2: [[t2, tipMs, 'VM2']],
    data: [[genesisMs, tipMs, 'VM0']],
  };
  const byTime = [...deployments].sort(
    (a, b) => a.timestampMs - b.timestampMs || a.versionHash.localeCompare(b.versionHash)
  );
  // The versions on no lane are a count under the lanes; their strip opens on demand.
  const unplaced = byTime.filter(onNoLane);
  // A reading names a lane's dot (its key) or a strip's (its version hash): one the deployments no
  // longer hold lets go.
  const readable = new Map<string, Pick<LaneMark, 'deployment' | 'binding'>>();
  for (const lane of LANE_ORDER)
    for (const mark of marks[lane])
      readable.set(mark.key, { deployment: mark.deployment, binding: mark.binding });
  for (const deployment of unplaced)
    readable.set(deployment.versionHash, { deployment, binding: null });
  const selected = readout.active === null ? null : (readable.get(readout.active) ?? null);
  if (readout.active !== null && selected === null) readout.clear();
  return (
    <div ref={ref} className="min-w-0">
      <LanesKey />
      {/* Lane HF7: the plot's span, from the svg's top to the readout row it stands the row over */}
      <div ref={spanRef} data-plot-span="" className="min-w-0 overflow-y-clip">
        {drawable && (
          <svg
            role="img"
            aria-label="Which VM each hash type runs, from genesis to now: the two editions, each hash type's VM, and live references per hash type"
            width={width}
            height={height}
            viewBox={`0 0 ${width} ${height}`}
            className="block"
          >
            {years.map((year) => {
              const at = yearX(year);
              return (
                <g key={year}>
                  {ruleSpans(top - 8).map(([y1, y2]) => (
                    <line key={y1} x1={at} x2={at} y1={y1} y2={y2} stroke="var(--c-tile)" />
                  ))}
                  <text
                    data-year
                    x={at + 3}
                    y={yearY}
                    fontSize={SVG_TEXT.label}
                    fill="var(--c-text-dim)"
                  >
                    {year}
                  </text>
                </g>
              );
            })}
            <text
              data-role="chart-name"
              x="0"
              y={PLOT_NAME_Y}
              fontSize={SVG_TEXT.label}
              fill="var(--c-text-dim)"
            >
              {nameOneLine
                ? nameLines[0]
                : nameLines.map((line, i) => (
                    <tspan key={line} x={i ? '0' : undefined} dy={i ? PLOT_NAME_LINE : undefined}>
                      {line}
                    </tspan>
                  ))}
            </text>
            <text x={left} y={band + NAME_Y} fontSize={SVG_TEXT.title} fill="var(--c-text-bright)">
              genesis
            </text>
            <text x={left} y={band + SUB_Y} fontSize={SVG_TEXT.note} fill="var(--c-text-dim)">
              {genesisDate}
            </text>
            {editionLabels.map(({ edition, at, sub, turn, row }) => {
              return (
                <g key={edition.shortName}>
                  {ruleSpans(band + 10).map(([y1, y2]) => (
                    <line
                      key={y1}
                      data-edition={edition.shortName}
                      x1={at}
                      x2={at}
                      y1={y1}
                      y2={y2}
                      stroke="var(--c-text-bright)"
                      strokeWidth="1.2"
                    />
                  ))}
                  <text
                    x={turn ? at - 6 : at + 6}
                    y={band + NAME_Y + row * BLOCK_ROW}
                    textAnchor={turn ? 'end' : 'start'}
                    fontSize={SVG_TEXT.title}
                    fill="var(--c-text-bright)"
                  >
                    {edition.shortName}
                  </text>
                  <text
                    x={turn ? at - 6 : at + 6}
                    y={band + SUB_Y + row * BLOCK_ROW}
                    textAnchor={turn ? 'end' : 'start'}
                    fontSize={SVG_TEXT.note}
                    fill="var(--c-text-dim)"
                  >
                    {sub}
                  </text>
                </g>
              );
            })}
            {/* On a phone each lane's header carries its own count. */}
            {!narrow && (
              <text
                x={width}
                y={top - LIVE_HEAD.over - descentPx(SVG_TEXT.note)}
                textAnchor="end"
                fontSize={SVG_TEXT.note}
                fill="var(--c-text-dim)"
              >
                live references
              </text>
            )}
            {LANE_ORDER.map((hashType, i) => {
              const y = laneTop[hashType];
              const lane = lanes[i];
              const pinnedFrom = hashType === 'data1' ? t1 : hashType === 'data2' ? t2 : null;
              const pinnedBy = hashType === 'data1' ? vm1.shortName : vm2.shortName;
              const editionOf = pinnedFrom === null ? null : pinnedBy;
              // data2's note sits between the editions, clear of the Mirana line.
              const noteFrom = hashType === 'data2' ? t1 : genesisMs;
              const live = formatExactDecimal(lane.liveReferences, `${hashType} live references`);
              const versions = `${lane.knownVersions.toLocaleString('en-US')} known ${countNoun(lane.knownVersions, 'version')}`;
              const dots = marks[hashType];
              const rows = rowsOf[hashType];
              return (
                <g key={hashType} data-lane={hashType}>
                  {narrow ? (
                    <>
                      <text
                        x="0"
                        y={y + HEADER_Y}
                        fontSize={SVG_TEXT.label}
                        fill="var(--c-text-bright)"
                        stroke="var(--c-base-bg)"
                        strokeWidth="3"
                        paintOrder="stroke"
                      >
                        {LANE_TEXT[hashType]}
                      </text>
                      <text
                        x="0"
                        y={y + HEADER2_Y}
                        fontSize={SVG_TEXT.note}
                        fill="var(--c-text-dim)"
                        stroke="var(--c-base-bg)"
                        strokeWidth="3"
                        paintOrder="stroke"
                      >
                        {`hash_type ${hashType}`}
                      </text>
                      <g data-lane-count={hashType}>
                        <title>{`${laneLiveTitle(hashType, live)}. ${laneVersionsTitle(hashType, lane.knownVersions, editionOf)}`}</title>
                        <text
                          x={width}
                          y={y + HEADER2_Y}
                          textAnchor="end"
                          fontSize={SVG_TEXT.note}
                          fill="var(--c-text)"
                          stroke="var(--c-base-bg)"
                          strokeWidth="3"
                          paintOrder="stroke"
                        >
                          {`${live} · ${
                            lane.knownVersions === 0
                              ? EMPTY_LANE[hashType]
                              : formatCount(lane.knownVersions, 'version')
                          }`}
                        </text>
                      </g>
                    </>
                  ) : (
                    <>
                      <text
                        x="0"
                        y={y + HEAD_Y}
                        fontSize={SVG_TEXT.head}
                        fill="var(--c-text-bright)"
                      >
                        {LANE_TEXT[hashType]}
                      </text>
                      <text x="0" y={y + NOTE_Y} fontSize={SVG_TEXT.note} fill="var(--c-text-dim)">
                        {`hash_type ${hashType}`}
                      </text>
                      <g data-lane-count={hashType}>
                        <title>{`${laneLiveTitle(hashType, live)}. ${laneVersionsTitle(hashType, lane.knownVersions, editionOf)}`}</title>
                        <text
                          x={width}
                          y={y + HEAD_Y}
                          textAnchor="end"
                          fontSize={SVG_TEXT.head}
                          fill="var(--c-text-bright)"
                        >
                          {live}
                        </text>
                        <text
                          x={width}
                          y={y + NOTE_Y}
                          textAnchor="end"
                          fontSize={SVG_TEXT.note}
                          fill="var(--c-text-dim)"
                        >
                          {versions}
                        </text>
                      </g>
                    </>
                  )}
                  {pinnedFrom !== null && (
                    <>
                      <line
                        x1={x(genesisMs)}
                        x2={x(pinnedFrom)}
                        y1={y + bar.y + bar.h / 2}
                        y2={y + bar.y + bar.h / 2}
                        stroke={NOT_YET.stroke}
                        strokeDasharray={NOT_YET.dash}
                      />
                      {!narrow && (
                        <text
                          x={(x(noteFrom) + x(pinnedFrom)) / 2}
                          y={y + bar.y + bar.h / 2 + 4 + lineAscentPx(SVG_TEXT.tick)}
                          textAnchor="middle"
                          fontSize={SVG_TEXT.tick}
                          fill="var(--c-text-dim)"
                        >
                          not valid before {pinnedBy}
                        </text>
                      )}
                    </>
                  )}
                  {segments[hashType].map(([from, to, vm]) => (
                    <g key={vm}>
                      <rect
                        x={x(from) + 1}
                        y={y + bar.y}
                        width={Math.max(0, x(to) - x(from) - 2)}
                        height={bar.h}
                        fill={DATA_COLOR}
                        fillOpacity={VM_OPACITY[vm]}
                      />
                      <text
                        x={x(from) + 6}
                        y={y + bar.y + barLabelY}
                        fontSize={SVG_TEXT.note}
                        fill={onBar(vm)}
                      >
                        {vm}
                      </text>
                    </g>
                  ))}
                  {/* On a phone the empty lane says so on its header line (PB-02). It stands on
                    the lane's first bar, in the ink that bar's fill calls for. */}
                  {lane.knownVersions === 0 && !narrow && (
                    <text
                      x={x(segments[hashType][0][0]) + 40}
                      y={y + bar.y + barLabelY}
                      fontSize={SVG_TEXT.note}
                      fill={onBar(segments[hashType][0][2])}
                    >
                      {EMPTY_LANE[hashType]}
                    </text>
                  )}
                  {dots.map((mark, k) => {
                    // a version's dots light together, on every lane (as before)
                    const active = mark.deployment.versionHash === selected?.deployment.versionHash;
                    return (
                      <g
                        key={mark.key}
                        {...readout.bind(mark.key)}
                        onFocus={(event) => {
                          // the binder's focus, then the row's: a dot under it is moved clear
                          readout.bind(mark.key).onFocus();
                          keepClear(event.currentTarget);
                        }}
                        data-lane-dot={hashType}
                        aria-label={laneMarkLabel(mark)}
                        className="cursor-pointer"
                      >
                        <title>{laneMarkTitle(mark)}</title>
                        <circle
                          cx={x(mark.atMs)}
                          cy={y + dotY(rows[k])}
                          r={DOT.r}
                          fill={active ? DATA_COLOR : DOT.fill}
                          stroke={active ? DATA_COLOR : DOT.stroke}
                          strokeWidth="1"
                        />
                      </g>
                    );
                  })}
                  {/* Lane E6: no dot stands within DOT_GAP of another, so none covers a lit dot;
                    the copy of the read version's dots drawn over their neighbours (polish lane
                    H3, for two crowded rows) is gone. */}
                  {dots.length > 0 && (
                    <DotHitArea
                      lane={hashType}
                      x={left}
                      y={y + dotY(0) - (DOT_HIT_PX - DOT_ROW) / 2}
                      width={w - left - right}
                      height={dotY(rowCount(hashType) - 1) - dotY(0) + DOT_HIT_PX - DOT_ROW}
                      dots={dots.map((mark, k) => ({
                        key: mark.key,
                        cx: x(mark.atMs),
                        cy: y + dotY(rows[k]),
                      }))}
                      readout={readout}
                      covered={covered}
                    />
                  )}
                </g>
              );
            })}
            <text
              x={width}
              y={nowY}
              textAnchor="end"
              fontSize={SVG_TEXT.label}
              fill="var(--c-text-bright)"
            >
              now · epoch {formatExactDecimal(String(tipEpoch), 'tip epoch')}
            </text>
          </svg>
        )}
        {unplaced.length > 0 && (
          <Unplaced
            deployments={unplaced}
            domain={[genesisMs, tipMs]}
            inset={{ left, right }}
            readout={readout}
            covered={covered}
            onMarkFocus={keepClear}
          />
        )}
        {DATA_LANES.map(
          (lane) =>
            early[lane].length > 0 && (
              <BeforeItsHashType
                key={lane}
                lane={lane}
                edition={lane === 'data1' ? vm1.shortName : vm2.shortName}
                deployments={early[lane]}
              />
            )
        )}
        <div
          ref={frameRef}
          data-readout-at-foot=""
          className={READOUT_FRAME}
          style={{ '--readout-foot': READOUT_FOOT } as CSSProperties}
        >
          <DeploymentReadout
            selected={selected?.deployment ?? null}
            binding={selected?.binding ?? null}
            pinned={
              selected !== null && readout.active !== null && readout.isPinned(readout.active)
            }
            measure={measure}
          />
        </div>
      </div>
      <DeploymentEvidence
        selected={selected?.deployment ?? null}
        binding={selected?.binding ?? null}
      />
    </div>
  );
}

/** A lane dot's accessible name, at the row size (R9): what it is, on which lane, and when. */
function laneMarkLabel(mark: LaneMark): string {
  const { deployment, binding } = mark;
  if (binding !== null)
    return `${markName(deployment, 'row')}, type, bound to ${typeIdWhose(binding, deployment.familyName)}, at block ${formatBlockNumber(binding.blockNumber)}, ${formatUtc8Date(binding.timestampMs)}`;
  return `${markName(deployment, 'row')}, ${mark.lane}, deployed ${formatUtc8Date(deployment.timestampMs)}`;
}

/** A lane dot's title: the name and its event, as the readout writes them. */
function laneMarkTitle(mark: LaneMark): string {
  const { deployment, binding } = mark;
  if (binding !== null)
    return `${deployment.versionName} · bound to ${typeIdWhose(binding, deployment.familyName)} · ${formatUtc8Date(binding.timestampMs)}`;
  return `${deployment.versionName} · deployed ${formatUtc8Date(deployment.timestampMs)}`;
}

/**
 * What a dot is, by its lane (polish lane H3, board 6 ask 1): on `type` a chain fact, a binding to
 * a Type ID; on a data lane the registry's declaration. Said in the key so neither reads as the
 * other.
 */
export const KEY_WORDS = {
  type: 'on type: a known script version, at each block it was bound to a Type ID',
  data: 'on a data lane: a known script version the registry pins with that hash type, at its code’s first deployment',
  /**
   * Lane E6 (board 12, ask 4): a lane's dots close in time stack downward ({@link laneDotRows});
   * the row a dot lands in is room, not a kind, which the key says so no row reads as a category
   * (the lanes are the categories).
   */
  stacked: 'dots close in time stack downward; a dot’s row means nothing',
} as const;

/**
 * The key to the lanes (readability plan P4: a key a tier-1 figure needs is a drawn legend in tier
 * 1, not prose in tier 2 or a hint in its name): the figure's own marks, each with its words, over
 * the figure. The dot is a lane's version mark, one row a lane kind ({@link KEY_WORDS}); the dash is
 * a hash type before the edition that brought it, which a phone draws with no words of its own. The
 * words at the small step in the reading ink (a key's words, as the network map's); a row wraps
 * under its glyph on a phone.
 */
function LanesKey() {
  return (
    <ul
      aria-label="Key to the lanes"
      className="text-small text-text mb-3 flex flex-wrap gap-x-6 gap-y-1"
    >
      {[KEY_WORDS.type, KEY_WORDS.data].map((words) => (
        <li key={words} className="flex items-start gap-2">
          <svg width="10" height="10" aria-hidden="true" className="mt-1 shrink-0">
            <circle cx="5" cy="5" r={DOT.r} fill={DOT.fill} stroke={DOT.stroke} strokeWidth="1" />
          </svg>
          {words}
        </li>
      ))}
      {/* lane E6: the figure's own dot twice, one row under the other, as a lane stacks them */}
      <li className="flex items-start gap-2">
        <svg width="10" height={DOT_ROW + 7} aria-hidden="true" className="mt-0.5 shrink-0">
          {[3.5, 3.5 + DOT_ROW].map((cy) => (
            <circle
              key={cy}
              cx="5"
              cy={cy}
              r={DOT.r}
              fill={DOT.fill}
              stroke={DOT.stroke}
              strokeWidth="1"
            />
          ))}
        </svg>
        {KEY_WORDS.stacked}
      </li>
      <li className="flex items-start gap-2">
        <svg width="18" height="10" aria-hidden="true" className="mt-1 shrink-0">
          <line
            x1="0"
            x2="18"
            y1="5"
            y2="5"
            stroke={NOT_YET.stroke}
            strokeDasharray={NOT_YET.dash}
          />
        </svg>
        not valid yet: before the edition that brought the hash type
      </li>
    </ul>
  );
}

/**
 * The known script versions on no lane ({@link onNoLane}; the review: "no registered reference ·
 * 174", a heap of hollow dots stacked by the strip's columns, the heaviest mass on the screen and
 * the least explained; its height said only how many fell in a column): one count in a sentence
 * under the lanes, counted from the deployments; their strip, every one at its deployment, opens on
 * demand in the short list's own form (the Pager's `more`: "all 174 versions ↓"). Polish lane H3:
 * a version the registry declares under `type` alone now stands here unless it was bound to a Type
 * ID, so the sentence says both halves of "no lane" (it said "registered under no hash type").
 */
function Unplaced({
  deployments,
  domain,
  inset,
  readout,
  covered,
  onMarkFocus,
}: {
  deployments: HardforkScriptDeployment[];
  domain: readonly [number, number];
  inset: { left: number; right: number };
  readout: ReturnType<typeof useDeploymentReadout>;
  covered: (top: number, bottom: number) => boolean;
  onMarkFocus: (mark: Element) => void;
}) {
  const [open, setOpen] = useState(false);
  const n = deployments.length;
  return (
    <div className="mt-2 min-w-0">
      <p className="text-text text-body max-w-measure">
        {unitNode(formatCount(n, 'known script version'))} {countNoun(n, 'was', 'were')} neither
        bound to a Type ID nor registered under a data hash type, so no lane holds{' '}
        {countNoun(n, 'it', 'them')}.
      </p>
      {open ? (
        <div className="mt-2">
          <ScriptDeploymentTimeline
            deployments={deployments}
            domain={domain}
            inset={inset}
            label={`no lane · ${n.toLocaleString('en-US')}`}
            readout={readout}
            hideEvidence
            covered={covered}
            onMarkFocus={onMarkFocus}
          />
        </div>
      ) : (
        <div className="mt-1">
          <Pager mode="more" all={{ count: n, singular: 'version', onShow: () => setOpen(true) }} />
        </div>
      )}
    </div>
  );
}

/**
 * The known versions the registry pins with a data hash type whose code was deployed before that
 * hash type was valid (fix round, READ-H3 H3): no dot stands for them on that lane (a dot at the
 * deployment would put the hash type before its edition, one anywhere else would mark a time where
 * nothing happened), so the page says them, one sentence a lane, with their names. No mainnet
 * version is one today.
 */
function BeforeItsHashType({
  lane,
  edition,
  deployments,
}: {
  lane: DataLane;
  edition: string;
  deployments: readonly HardforkScriptDeployment[];
}) {
  const n = deployments.length;
  return (
    <p className="text-text text-body max-w-measure mt-2">
      {unitNode(formatCount(n, 'known script version'))} the registry pins with {lane}{' '}
      {countNoun(n, 'was', 'were')} deployed before {edition} brought {lane} (
      {deployments.map((deployment) => deployment.versionName).join(', ')}): no dot stands for{' '}
      {countNoun(n, 'it', 'them')} on the {lane} lane.
    </p>
  );
}

/**
 * PB-02: a lane's version dots are read from one transparent band over their rows, DOT_HIT_PX
 * tall over two rows and a row taller for each row more (lane E6: as many rows as the lane
 * stacks): the dot nearest the pointer answers a hover or a tap. The dots keep their own focus,
 * Enter and Space for the keyboard. Lane HF7: a dot the readout row covers (it stands at the
 * window's foot over the plot) is not read, so the row never covers the dot it names; where it
 * covers them all, a pointer reads none.
 */
function DotHitArea({
  lane,
  x,
  y,
  width,
  height,
  dots,
  readout,
  covered,
}: {
  lane: string;
  x: number;
  y: number;
  width: number;
  height: number;
  dots: readonly { key: string; cx: number; cy: number }[];
  readout: ReturnType<typeof useDeploymentReadout>;
  covered: (top: number, bottom: number) => boolean;
}) {
  // where a move and a click read the dot under the pointer: a click the move's place (lane E6b)
  const place = usePointerPlace();
  /** The dot nearest a pointer place over the band (`el`), of those the row does not cover. */
  const nearest = ({ clientX, clientY }: PointerPlace, el: Element): string | null => {
    const svg = el.closest('svg')!.getBoundingClientRect();
    const px = clientX - svg.left;
    const py = clientY - svg.top;
    const clear = dots.filter(
      (dot) => !covered(svg.top + dot.cy - DOT_FOOT, svg.top + dot.cy + DOT_FOOT)
    );
    if (clear.length === 0) return null;
    return clear.reduce((best, dot) =>
      Math.hypot(dot.cx - px, dot.cy - py) < Math.hypot(best.cx - px, best.cy - py) ? dot : best
    ).key;
  };
  return (
    <rect
      data-dot-hit={lane}
      x={x}
      y={y}
      width={Math.max(0, width)}
      height={height}
      fill="transparent"
      className="cursor-pointer"
      onPointerMove={(event) => {
        const dot = nearest(place.move(event), event.currentTarget);
        if (dot !== null) readout.hover(dot);
      }}
      onPointerLeave={() => {
        // the readout is sticky: a hover outlasts the pointer unless a pin is waiting
        if (readout.pinned !== null) readout.hover(null);
      }}
      onClick={(event) => {
        const dot = nearest(place.click(event), event.currentTarget);
        if (dot !== null) readout.toggle(dot);
      }}
    />
  );
}
