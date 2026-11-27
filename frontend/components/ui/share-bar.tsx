import { cn } from '@/lib/utils';
import { COUNT_TRACK_PX, trackPx } from '@/components/ui/aligned-bar';
import { resourceScale } from '@/components/blocks/block-visual';

/**
 * Ruling R7 (UI review 2026-11-14): a holder list draws its bars on one scale in both forms — the
 * desktop column's rounded maximum (`resourceScale` of the page's values, the smallest round value
 * at or above the largest), marked on its axis. A phone track has a fixed width, so every track of
 * a list ends at one x: 120 px in the two-line row, 64 px in the one-line row of the 640 band.
 */
export const PHONE_SHARE_TRACK = 120;
export const WIDE_SHARE_TRACK = 64;

/**
 * An API's exact percentage text ("1.25" = 1.25 %) as an integer of hundredths of a percent, the
 * unit a share bar is drawn in; anything but a plain decimal with at most two places is refused.
 */
export function percentHundredths(percent: string): number {
  const match = /^(\d+)(?:\.(\d{1,2}))?$/.exec(percent);
  if (!match) throw new Error(`Share bar: ${JSON.stringify(percent)} is not a percentage`);
  const hundredths = Number(match[1]) * 100 + Number((match[2] ?? '').padEnd(2, '0'));
  if (hundredths > 10000) throw new Error(`Share bar: ${percent} % is not a share`);
  return hundredths;
}

/** A share scale's axis mark: hundredths of a percent as a percentage ("60%", "0.5%"). */
export function formatShareTick(hundredths: number): string {
  if (!Number.isSafeInteger(hundredths) || hundredths < 0)
    throw new Error(`Share bar: invalid scale ${hundredths}`);
  return `${hundredths / 100}%`;
}

/**
 * The widest tick a share head writes (review fb-logic 7, the lead's ruling): `formatShareTick`
 * of every scale `resourceScale` gives a page's shares, in hundredths of a percent from 0 to 100 %,
 * each scale read once (the next value read is one past it). Five glyphs, "0.01%" … "0.75%" for a
 * page whose shares are all under 1 %: wider than the "100%" the track was measured from.
 */
function widestShareTick(): string {
  let widest = '';
  for (let value = 0; value <= 10_000; ) {
    const scale = resourceScale([value]);
    const tick = formatShareTick(scale);
    if (tick.length > widest.length) widest = tick;
    value = Math.max(scale, value) + 1;
  }
  return widest;
}

/**
 * A share column's bar track (the DAO depositors, a token's holders): its head's tick row, "0" and
 * the widest share tick, whole over it a glyph apart (`trackPx`): 50.4 px at 12 px.
 */
export const SHARE_TRACK_PX = trackPx(['0', widestShareTick()]);

/** The fill of `value` on `scale`, in % of the track, to 0.01. */
export function shareBarWidth(value: number, scale: number): string {
  if (!Number.isSafeInteger(scale) || scale <= 0)
    throw new Error(`Share bar: invalid scale ${scale}`);
  if (!Number.isSafeInteger(value) || value < 0 || value > scale)
    throw new Error(`Share bar: ${value} is not on the scale ${scale}`);
  return `${Math.round((value / scale) * 10000) / 100}%`;
}

/**
 * The thin bar of a holder phone row: `value` on the list's `scale`, in the class colour, on the
 * fixed track. A nonzero value is at least 2 px, so it is still a mark (as the table's bars).
 */
export function ShareBar({
  value,
  scale,
  color,
  track,
  className,
  label,
}: {
  value: number;
  scale: number;
  /** The class colour of the list. */
  color: string;
  /**
   * The track's fixed width in px; `grow`, the room its line leaves it, at least a count bar's
   * 48 px (COUNT_TRACK_PX): a list's one bar beside the figures that name it (the phone-rows board).
   */
  track: number | 'grow';
  className?: string;
  /**
   * Its accessible name ("61.00% occupied"; I2, READ-E E3): the track is then an image of its
   * number; without one it is hidden, its number written beside it.
   */
  label?: string;
}) {
  const width = shareBarWidth(value, scale);
  return (
    <span
      {...(label === undefined ? { 'aria-hidden': true } : { role: 'img', 'aria-label': label })}
      data-share-track
      className={cn('bg-bar-track flex h-1', track === 'grow' ? 'flex-1' : 'flex-none', className)}
      style={track === 'grow' ? { minWidth: `${COUNT_TRACK_PX}px` } : { width: `${track}px` }}
    >
      <span
        data-share-bar={width}
        className="scan-fill block h-full"
        style={{ width, minWidth: value > 0 ? 2 : 0, backgroundColor: color }}
      />
    </span>
  );
}

/** The list's axis mark, as wide as its track: 0 at the track's start, the scale at its end. */
export function ShareAxis({ max, track }: { max: string; track: number }) {
  return (
    <span aria-hidden="true" data-share-axis className="flex flex-none">
      <span data-share-axis-track className="flex justify-between" style={{ width: `${track}px` }}>
        <span>0</span>
        <span>{max}</span>
      </span>
    </span>
  );
}
