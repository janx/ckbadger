import { eventWord } from '@/lib/event-words';
import type { ItemProtocol, DotCellPartyRef } from '@/lib/api';
import { PartyLockWords } from '@/components/ui/lock-kind';
import Link from '@/components/ui/link';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { ownerRun, ownerRuns } from '@/lib/identity-term';
import { shortenAddress, shortenHash } from '@/lib/shorten';
import { cn } from '@/lib/utils';
import { countNoun } from '@/lib/format-count';
import { Utc8Date } from '@/components/ui/utc8-date';
import { Facts, Separator, unitNode } from '@/components/ui/units';

type DotcellProtocol = Extract<ItemProtocol, { kind: 'dotcell' }>;

/**
 * A named party in a line or an owner's step: its address (else its lock hash) at the row size
 * (U-09, PB-19: the role cards, the owners and the metrics of a name write it at one length), or
 * the 20-byte prefix whole when a layout 3 party's bytes begin no one known lock (a layout 4 party
 * always carries its whole lock hash, lane V).
 */
function partyShort(party: DotCellPartyRef): string {
  if (!party.lockHash) return party.hashPrefix;
  return party.address ? shortenAddress(party.address, 'row') : shortenHash(party.lockHash, 'row');
}

/**
 * "Owner and manager" (ID-DC4): the two roles a `.cell` name stores in its data (20-byte lock-hash
 * prefixes under data layout 3, whole lock hashes under layout 4, lane V), each from when it took
 * over, and every owner so far. A prefix the API could not resolve to exactly one lock stays a
 * prefix, never an address. Who is the same party is read on the 20 bytes, which a layout 3 → 4
 * rewrite keeps.
 */
/** Round 3 (R-5): the manager card's sub-line from `/protocol` `recordEdits` (ID-DC4). */
function recordEditsLine(protocol: DotcellProtocol, manager: DotCellPartyRef): string {
  const last = protocol.recordEdits.last;
  if (last === null) {
    if (protocol.recordEdits.count !== 0)
      throw new Error(`${protocol.itemId}: ${protocol.recordEdits.count} record edits but no last`);
    return 'no record edit yet';
  }
  if (!Number.isSafeInteger(last.editorRun) || last.editorRun < 1)
    throw new Error(`${protocol.itemId}: invalid record editor run ${last.editorRun}`);
  if (last.editor.hashPrefix === manager.hashPrefix)
    return last.editorRun === 1
      ? 'made the last record edit'
      : `made the last ${last.editorRun.toLocaleString('en-US')} record edits`;
  return `the last record edit was made by an earlier manager, ${partyShort(last.editor)}`;
}

/**
 * The one gutter of the section's cards (lane K, 4.9): the role cards and the owners so far stand
 * on it, so their gutters are one line (they were 712 | 728, then 716 | 724: 16 px and 8 px).
 */
const CARD_GUTTER = 'gap-4';

/**
 * The cards also carry the round-3 facts (contracts R-A · R-5): how many live names the owner
 * prefix holds (`ownerNameCount`, from the name's detail) and who made the last record edits.
 */
export function DotcellRoles({
  protocol,
  ownerNameCount,
}: {
  protocol: DotcellProtocol;
  ownerNameCount: number;
}) {
  if (!Number.isSafeInteger(ownerNameCount) || ownerNameCount < 0)
    throw new Error(`${protocol.itemId}: invalid owner name count ${ownerNameCount}`);
  const versions = protocol.versions;
  const current = versions.at(-1);
  if (!current) throw new Error(`${protocol.itemId}: .cell name has no versions`);
  const owner = ownerRun(versions, (v) => v.decoded.owner.hashPrefix);
  const manager = ownerRun(versions, (v) => v.decoded.manager.hashPrefix);
  const runs = ownerRuns(versions, (v) => v.decoded.owner.hashPrefix);
  // What each role does and since when; who holds it is the page's Owner (and Manager) fact, and
  // is not written again here (polish lane H, 2.3). The owner's count is of live `.cell` names
  // (`ownerNameCount`, the owner's holders-list item count): it said "this address holds 53
  // cells".
  const cards = [
    {
      label: 'Owner · holds the name',
      since: owner.since.cell.timestamp,
      note: `holds ${ownerNameCount.toLocaleString('en-US')} .cell ${countNoun(ownerNameCount, 'name', 'names')} in all`,
      accent: true,
    },
    {
      label: 'Manager · edits its records',
      since: manager.since.cell.timestamp,
      note: recordEditsLine(protocol, current.decoded.manager),
      accent: false,
    },
  ];
  return (
    <section aria-label="Owner and manager" className="min-w-0 space-y-3">
      {/* How the name's cell stores a role (the first 20 bytes of a lock's hash) is the evidence
          tier's: the name cell data's owner and manager fields say it (polish lane P3, the
          closing review's P2-3: "stored as 20-byte lock-hash prefixes" stood here, in tier 1) */}
      <PromptHeading command="Roles" args="owner · manager" />
      <div className={cn('grid min-w-0 sm:grid-cols-2', CARD_GUTTER)}>
        {cards.map((c) => (
          <div
            key={c.label}
            role="group"
            aria-label={c.label}
            className={cn(
              'flex min-w-0 flex-col gap-1 border px-4 py-3.5 [overflow-wrap:anywhere]',
              c.accent ? 'border-identity/50' : 'border-base-border'
            )}
          >
            <span className="text-text-dim text-small">{unitNode(c.label)}</span>
            {/* "since" a label, the day and the note's statement values, the reading ink
                (BRIEF-roles-rest part E: the line was quiet whole) */}
            <span className="text-text-dim text-small">
              <Facts>
                since{' '}
                <span className="text-text">
                  <Utc8Date timestamp={c.since} />
                </span>
                <Separator /> <span className="text-text">{c.note}</span>
              </Facts>
            </span>
          </div>
        ))}
      </div>
      <h3 className="text-text-dim text-small pt-1 font-normal">Owners so far</h3>
      <ol className={cn('flex min-w-0 flex-col sm:flex-row sm:items-stretch', CARD_GUTTER)}>
        {runs.map((run, i) => {
          const step =
            i === runs.length - 1 ? 'now' : i === 0 ? eventWord('dotcell', 'create') : '';
          const party = run.since.decoded.owner;
          return (
            <li
              key={`${run.owner}:${run.since.cell.txHash}`}
              data-owner-step={step}
              className={cn(
                'flex min-w-0 flex-1 flex-col gap-0.5 border px-3 py-2.5',
                step === 'now' ? 'border-identity/60' : 'border-base-border border-dashed'
              )}
            >
              <span className="text-text text-small">
                <Facts>
                  <Utc8Date timestamp={run.since.cell.timestamp} />
                  {step && (
                    <>
                      <Separator mark={<span className="text-text-dim text-meta">·</span>} />
                      <span className="text-text-dim text-meta">{step}</span>
                    </>
                  )}
                </Facts>
              </span>
              <span
                className={cn(
                  'text-body truncate',
                  step === 'now' ? 'text-text-bright' : 'text-text'
                )}
              >
                {party.address ? (
                  <Link look="inline" href={`/address/${party.address}`} title={party.address}>
                    {partyShort(party)}
                  </Link>
                ) : (
                  partyShort(party)
                )}
              </span>
              <span className="text-text-dim text-meta">
                {/* the party's lock by the one decision (lane P2's third round, item 12), its
                    refusal in its place (item 3 of the fifth round); a prefix no lock answers
                    uniquely, in the words of its fact (NOTE 7) */}
                {party.lockHash ? (
                  <PartyLockWords party={party} where={`party ${party.hashPrefix}`} />
                ) : (
                  'lock not uniquely resolved'
                )}
              </span>
            </li>
          );
        })}
      </ol>
    </section>
  );
}
