'use client';

import Link from '@/components/ui/link';
import { ReadoutRow } from '@/components/ui/readout-row';
import { Facts, Separator, unitNode, unitText, type Reading } from '@/components/ui/units';
import { usePinnedReadout, type PinnedReadout } from '@/hooks/usePinnedReadout';
import { usePointerPlace } from '@/hooks/usePointerPlace';
import { formatUtc8Date, formatUtc8DateTime } from '@/lib/utils';
import type { HardforkScriptDeployment, HardforkTypeIdBinding } from '@/lib/api';
import { formatBlockNumber } from '@/lib/format-block';
import { Utc8DateTime } from '@/components/ui/utc8-date';
import { ShortId } from '@/components/ui/short-id';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { shortenHash, type ShortSize } from '@/lib/shorten';

interface Props {
  deployments: HardforkScriptDeployment[];
  /**
   * The time axis the marks sit on, in ms: the lane timeline's genesis → tip. Omitted, the strip
   * spans the deployments themselves.
   */
  domain?: readonly [number, number];
  /** Pixel insets matching the lane timeline's label and live-reference columns. */
  inset?: { left: number; right: number };
  /** The label beside (or above) the strip; omitted, the strip counts its versions. */
  label?: string;
  /**
   * The hover/tap state over version hashes, shared with the lane dots; omitted, the strip keeps
   * its own (sticky, see `deploymentReadout`).
   */
  readout?: PinnedReadout<string>;
  /** The lane timeline draws one evidence panel for lanes and strip alike. */
  hideEvidence?: boolean;
  /**
   * Whether a mark's box (client `top` to `bottom`) is under what the readout row covers (lane HF7:
   * the lane timeline's row stands at the window's foot over its plot): such a mark is not read,
   * so the row never covers the mark it names. Omitted, no mark is.
   */
  covered?: (top: number, bottom: number) => boolean;
  /** A mark the keyboard focused (lane HF7: the lane timeline moves one under its row clear of it). */
  onMarkFocus?: (mark: Element) => void;
}

/** Columns a mark can take on the strip; marks in the same column stack downward. */
const COLUMNS = 200;
const ROW_PX = 8;
/** A mark's height (its 7 px ring): its foot under its row's top. */
const MARK_PX = 7;
/**
 * PB-02: a version dot is read from a hit area at least this tall over its row of dots (the dot
 * nearest the pointer answers), not from its own 6–7 px circle; on the lanes and on this strip.
 */
export const DOT_HIT_PX = 24;

function headerMs(timestampMs: number): number {
  if (
    !Number.isSafeInteger(timestampMs) ||
    timestampMs < 0 ||
    timestampMs > 8_640_000_000_000_000
  ) {
    throw new Error(`Invalid indexed script deployment timestamp: ${timestampMs}`);
  }
  return timestampMs;
}

/**
 * A version's name is not unique (two "PW Lock" versions): the version hash tells them apart, at
 * the size of where the name stands (U-09): a mark's accessible name and the reading, both words
 * with no width of their own to fit, at the row size, so a reader hears the hash the reading
 * shows (R9; the mark's name was tight).
 *
 * Board 17 (lane HF7): where the version's name and its family's print alike, the name is written
 * once ("xUDT · version …"; it read "xUDT · xUDT · version …", and on mainnet every version's words
 * are its family's, lane I6B). Alike is what is printed: the two names as given, both printed here
 * as they are, so names that differ by a space or a letter's case are both written.
 */
export function markName(mark: HardforkScriptDeployment, size: ShortSize): string {
  const name =
    mark.versionName === mark.familyName
      ? mark.versionName
      : `${mark.versionName} · ${mark.familyName}`;
  return `${name} · version ${shortenHash(mark.versionHash, size)}`;
}

/**
 * Whose Type ID a binding's is (fix round, READ-H3 H7): the registry's for the script, or one it does
 * not name for it (anyone may bind a copy of a known binary to a Type ID of their own), so a copy
 * cannot read as the script's own deployment. One wording, the dot's name, the readout and the
 * evidence.
 */
export function typeIdWhose(binding: HardforkTypeIdBinding, familyName: string): string {
  return `Type ID ${shortenHash(binding.typeIdHash, 'row')}, ${
    binding.registeredForFamily
      ? `the registry’s for ${familyName}`
      : `one the registry does not name for ${familyName}`
  }`;
}

/**
 * The deployment dots' readout (R6): a hovered or focused dot names its version and keeps it until
 * another is hovered, so the pointer can reach the evidence links; a tap pins it until a second
 * tap on it or Escape.
 */
export function useDeploymentReadout(): PinnedReadout<string> {
  return usePinnedReadout<string>(String, { sticky: true });
}

/**
 * Each known script version's earliest indexed code cell as a dot on the time axis (CH-40): no
 * scrolling list, every mark in place; hover, tap or focus a dot for its evidence (CH-44).
 */
export function ScriptDeploymentTimeline({
  deployments,
  domain,
  inset,
  label,
  readout: shared,
  hideEvidence = false,
  covered,
  onMarkFocus,
}: Props) {
  const own = useDeploymentReadout();
  const readout = shared ?? own;
  // where a move and a click read the mark under the pointer: a click the move's place (lane E6b)
  const place = usePointerPlace();
  const selectedHash = readout.active;
  const marks = [...deployments].sort(
    (left, right) =>
      left.blockNumber - right.blockNumber ||
      left.txIndex - right.txIndex ||
      left.codeCellOutputIndex - right.codeCellOutputIndex ||
      left.versionHash.localeCompare(right.versionHash)
  );
  const selected = marks.find((mark) => mark.versionHash === selectedHash) ?? null;

  if (marks.length === 0) {
    return (
      <p className="text-text text-small">
        No named script-version code-cell deployments are indexed yet.
      </p>
    );
  }

  const times = marks.map((mark) => headerMs(mark.timestampMs));
  const [start, end] = domain ?? [Math.min(...times) - 86_400_000, Math.max(...times) + 86_400_000];
  if (!(start < end)) throw new Error(`Invalid deployment time axis ${start}..${end}`);
  const filled = new Map<number, number>();
  const placed = marks.map((mark, i) => {
    const fraction = (times[i] - start) / (end - start);
    if (fraction < 0 || fraction > 1)
      throw new Error(
        `Script deployment ${mark.versionHash} at ${formatUtc8DateTime(times[i])} lies outside the indexed chain time`
      );
    const column = Math.min(COLUMNS - 1, Math.floor(fraction * COLUMNS));
    const row = filled.get(column) ?? 0;
    filled.set(column, row + 1);
    return { mark, left: (column + 0.5) / COLUMNS, row };
  });
  const rows = Math.max(...placed.map((entry) => entry.row)) + 1;
  const stripHeight = Math.max(DOT_HIT_PX, rows * ROW_PX + 6);
  /**
   * The mark nearest a pointer over the strip's hit area (`el`): its column's x, its row's y; of the
   * marks the readout row does not cover (lane HF7), none where it covers them all.
   */
  const nearest = (clientX: number, clientY: number, el: Element): string | null => {
    const box = el.getBoundingClientRect();
    const px = clientX - box.left;
    const py = clientY - box.top;
    const clear = placed.filter(
      ({ row }) => !covered?.(box.top + row * ROW_PX, box.top + row * ROW_PX + MARK_PX)
    );
    if (clear.length === 0) return null;
    const at = ({ left: x, row }: (typeof placed)[number]) =>
      Math.hypot(x * box.width - px, row * ROW_PX + 3.5 - py);
    return clear.reduce((best, entry) => (at(entry) < at(best) ? entry : best)).mark.versionHash;
  };
  const left = inset?.left ?? 0;
  const right = inset?.right ?? 0;
  const caption = label ?? `known script versions · ${marks.length.toLocaleString('en-US')}`;
  // Too little room beside the strip (a phone): the label goes above it.
  const labelAbove = left < 80;

  return (
    <div className="min-w-0">
      {labelAbove && (
        <span className="text-text-dim text-meta mb-1 block" style={{ paddingLeft: left }}>
          {unitNode(caption)}
        </span>
      )}
      <div className="relative" style={{ height: stripHeight }}>
        {!labelAbove && (
          <span
            className="text-text-dim text-meta absolute left-0 top-0 leading-tight"
            style={{ width: left - 8 }}
          >
            {unitNode(caption)}
          </span>
        )}
        <div
          role="list"
          aria-label="Known script-version deployment timeline"
          className="absolute inset-y-0"
          style={{ left, right }}
        >
          {/* PB-02: the pointer reads the nearest dot from this band; the buttons keep the
              keyboard (focus, Enter, Space) and the assistive names. */}
          <div
            aria-hidden="true"
            data-dot-hit="strip"
            className="absolute inset-x-0 top-0 z-10 cursor-pointer"
            style={{ height: stripHeight }}
            onPointerMove={(event) => {
              const at = place.move(event);
              const mark = nearest(at.clientX, at.clientY, event.currentTarget);
              if (mark !== null) readout.hover(mark);
            }}
            onPointerLeave={() => {
              if (readout.pinned !== null) readout.hover(null);
            }}
            onClick={(event) => {
              const at = place.click(event);
              const mark = nearest(at.clientX, at.clientY, event.currentTarget);
              if (mark !== null) readout.toggle(mark);
            }}
          />
          {placed.map(({ mark, left: x, row }) => {
            const active = mark.versionHash === selected?.versionHash;
            return (
              <span
                role="listitem"
                key={mark.versionHash}
                className="absolute"
                style={{ left: `${x * 100}%`, top: row * ROW_PX }}
              >
                <button
                  type="button"
                  title={`${mark.versionName} · deployed ${formatUtc8Date(mark.timestampMs)}`}
                  aria-label={`${markName(mark, 'row')}, first code cell at block ${formatBlockNumber(mark.blockNumber)}, ${formatUtc8Date(mark.timestampMs)}`}
                  {...readout.bind(mark.versionHash)}
                  onFocus={(event) => {
                    // the binder's focus, then the lane timeline's (a mark under its row moved clear)
                    readout.bind(mark.versionHash).onFocus();
                    onMarkFocus?.(event.currentTarget);
                  }}
                  className={`focus-visible:outline-jade block h-[7px] w-[7px] -translate-x-1/2 rounded-full border focus-visible:outline ${active ? 'bg-jade border-jade' : 'border-text-bright bg-base-bg hover:bg-jade'}`}
                />
              </span>
            );
          })}
        </div>
      </div>
      {!hideEvidence && (
        <>
          <div className="mt-3">
            <DeploymentReadout
              selected={selected}
              pinned={selected !== null && readout.isPinned(selected.versionHash)}
            />
          </div>
          <DeploymentEvidence selected={selected} />
        </>
      )}
    </div>
  );
}

/** The event a dot stands for: its binding's code cell, or the version's first one. */
function deploymentEvent(
  selected: HardforkScriptDeployment,
  binding: HardforkTypeIdBinding | null
) {
  return binding
    ? {
        verb: `bound to ${typeIdWhose(binding, selected.familyName)} ·`,
        timestampMs: binding.timestampMs,
        epochNumber: binding.epochNumber,
        txHash: binding.txHash,
        outputIndex: binding.outputIndex,
        blockNumber: binding.blockNumber,
      }
    : {
        verb: 'deployed',
        timestampMs: selected.timestampMs,
        epochNumber: selected.epochNumber,
        txHash: selected.codeCellTxHash,
        outputIndex: selected.codeCellOutputIndex,
        blockNumber: selected.blockNumber,
      };
}

/** A dot's reading: its version's name, then its event and the event's day (facts by " · "). */
export function deploymentReading(
  selected: HardforkScriptDeployment,
  binding: HardforkTypeIdBinding | null
): string {
  const event = deploymentEvent(selected, binding);
  return `${markName(selected, 'row')} · ${event.verb} ${formatUtc8Date(event.timestampMs)}`;
}

/**
 * The deployment dots' readout line (R6): a dot's name and day, "tapped" when pinned, else the idle
 * line that says what a dot reads; the row's own "tap or hover" is the section's one hint (R14).
 * Lane HF7 (board 15, ask 5): it stands apart from the evidence under it, so the lane timeline can
 * stand it at the window's foot over its plot; given `measure` (every reading a dot of the figure
 * shows) the row measures the tallest of them, the room the timeline keeps covered there. Its own
 * room in the flow is its idle line's (lane C6's second fix round, L2: main's way).
 */
export function DeploymentReadout({
  selected,
  binding = null,
  pinned,
  measure,
}: {
  selected: HardforkScriptDeployment | null;
  binding?: HardforkTypeIdBinding | null;
  pinned: boolean;
  measure?: readonly Reading[];
}) {
  return (
    <ReadoutRow
      label="Script version readout"
      pinned={pinned}
      idle="a dot reads its script version, its code cell and its block (keyboard: focus it)"
      measure={measure}
    >
      {/* a reading of facts, each whole with the dot that closes it (lane C6's fix round) */}
      {selected ? unitText(deploymentReading(selected, binding)) : null}
    </ReadoutRow>
  );
}

/**
 * One deployment's evidence under the timeline's readout line: what the mark means, header time,
 * epoch, version and links. A `type` dot reads its binding to a Type ID (polish lane H3): the code
 * cell that transaction created under the Type ID, its block, its time and the Type ID; any other
 * dot the version's first code cell. The readout line itself stands apart ({@link
 * DeploymentReadout}, lane HF7), before this in the document, as it was its first child.
 */
export function DeploymentEvidence({
  selected,
  binding = null,
}: {
  selected: HardforkScriptDeployment | null;
  binding?: HardforkTypeIdBinding | null;
}) {
  const event = selected ? deploymentEvent(selected, binding) : null;
  return (
    <aside aria-label="Selected script deployment evidence" className="text-small min-w-0">
      {selected && event && (
        <>
          <p className="text-text max-w-measure mt-2 leading-relaxed">
            {binding
              ? 'A binding to a Type ID: this transaction created a code cell holding this named version under the Type ID. A script naming the Type ID’s hash runs the code its live cell holds.'
              : 'Earliest indexed code-cell creation for this named version. This is a code-cell event, not proof that a script instance used a particular VM or that the code remains live.'}
          </p>
          <dl className="mt-3 grid grid-cols-[5rem_minmax(0,1fr)] gap-y-2">
            <dt className="text-text-dim">Header time</dt>
            <dd className="break-words">
              <Utc8DateTime timestamp={event.timestampMs} />
            </dd>
            <dt className="text-text-dim">Epoch</dt>
            <dd>{event.epochNumber.toLocaleString('en-US')}</dd>
            <dt className="text-text-dim">Version</dt>
            <dd className="break-all font-mono">{selected.versionHash}</dd>
            {binding && (
              <>
                <dt className="text-text-dim">Type ID</dt>
                <dd className="break-words">
                  <Facts>
                    <span className="break-all font-mono">{binding.typeIdHash}</span>
                    <Separator />{' '}
                    {binding.registeredForFamily
                      ? `the registry names it for ${selected.familyName}`
                      : `the registry does not name it for ${selected.familyName}`}
                  </Facts>
                </dd>
              </>
            )}
            <dt className="text-text-dim">Evidence</dt>
            {/* Plain ink: no coloured words in the hardforks page's tier 1 (R11): links inside
                the line, in its reading ink and underlined (the inline look). */}
            <dd className="text-text flex min-w-0 flex-wrap gap-x-3 gap-y-1">
              <Link href={`/scripts/${encodeURIComponent(selected.familyName)}`} look="inline">
                {selected.familyName} family
              </Link>
              <Link href={`/cell/${event.txHash}-${event.outputIndex}`} look="inline">
                Code cell <ShortId value={event.txHash} kind="hash" size="row" />
                <OutpointIndex index={event.outputIndex} />
              </Link>
              <Link href={`/blocks/${event.blockNumber}`} look="inline">
                Block {formatBlockNumber(event.blockNumber)}
              </Link>
            </dd>
          </dl>
        </>
      )}
    </aside>
  );
}
