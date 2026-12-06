'use client';
import { withNameBy } from '@/lib/lock-words';
import { HeadId } from '@/components/ui/head-id';
import { cellLockWords, lockWordsText } from '@/components/ui/lock-kind';
import { PartReadError, readPart } from '@/components/read-failure';
import { transactionAtCellHref } from '@/lib/tx-cell-link';
import { Fragment, type ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  api,
  type DotbitWitnessRead,
  type DotCellItem,
  type DotCellProtocol,
  type ItemProtocol,
  type ProtocolVersion,
} from '@/lib/api';
import { AppLink } from '@/components/ui/app-link';
import { Hash } from '@/components/ui/hash';
import { useDetailTier } from '@/components/ui/detail-layout';
import { AssetReadState } from '@/components/asset/detail-shell';
import type { IdentityStandard } from '@/components/identity/identity-header';
import { formatUtc8DateTime, cn } from '@/lib/utils';
import { retryTransientOnly } from '@/lib/query-client';
import { formatCount, countNoun } from '@/lib/format-count';
import { ShortId } from '@/components/ui/short-id';
import { Utc8DateTime } from '@/components/ui/utc8-date';
import { Facts, Separator, unitNode, ProseFact } from '@/components/ui/units';

type Of<K extends ItemProtocol['kind']> = Extract<ItemProtocol, { kind: K }>;

function byteLength(hex: string, what: string) {
  if (!hex.startsWith('0x') || hex.length % 2 !== 0) throw new Error(`${what}: invalid data hex`);
  return (hex.length - 2) / 2;
}

/**
 * A `.cell` version's first byte and data layout as its title says them (lane V): the byte as the
 * chain has it ("first byte 0x84"), then the layout its low seven bits are ("layout 4"). Its high
 * bit is shown in the byte and nowhere named (the owner's ruling: kept and shown as it is, given
 * no name). A byte that is no byte, or whose low seven bits are not the layout beside it, is the
 * API contradicting itself.
 */
function dotcellFirstByteWords(version: ProtocolVersion<unknown>, at: string): string {
  const { firstByte, layoutVersion } = version.decoded as Pick<
    DotCellProtocol,
    'firstByte' | 'layoutVersion'
  >;
  if (typeof firstByte !== 'string' || !/^0x[0-9a-f]{2}$/.test(firstByte))
    throw new Error(`${at}: .cell version's firstByte ${JSON.stringify(firstByte)} is no byte`);
  if ((parseInt(firstByte.slice(2), 16) & 0x7f) !== layoutVersion)
    throw new Error(
      `${at}: .cell version's first byte ${firstByte} is not data layout ${JSON.stringify(layoutVersion)}`
    );
  return `first byte ${firstByte} · layout ${layoutVersion}`;
}

/** The data map's title (ID-C9): what the cell is and its size, not the protocol slug. */
export function identityDataTitle(standard: IdentityStandard) {
  return (version: ProtocolVersion<unknown>): string => {
    const at = `${version.cell.txHash}:${version.cell.outputIndex}`;
    const bytes = byteLength(version.dataHex, at);
    switch (standard) {
      case 'dotbit':
        return `Account cell data · ${formatCount(bytes, 'byte')}`;
      case 'dotcell':
        return `Name cell data · ${dotcellFirstByteWords(version, at)} · ${formatCount(bytes, 'byte')}`;
      case 'bit_cell':
      case 'did_ckb':
        return `Cell data · ${formatCount(bytes, 'byte')}`;
    }
  };
}

/**
 * A tier-2 section: its heading quiet inside tier 2 (FINAL_REVIEW, ID-C12), named for the outline.
 * `empty` (consistency C16): the section has nothing to show, said in the heading's own line
 * ("Records as stored · witness · none in this version") instead of a heading over a "No …" line.
 */
function Tier2Section({
  title,
  empty,
  children,
}: { title: string } & (
  | { empty: string; children?: never }
  | { empty?: never; children: ReactNode }
)) {
  const tier = useDetailTier();
  return (
    <section aria-label={title} className="min-w-0 space-y-3">
      <h2
        className={cn(
          'font-medium',
          tier === 2 ? 'text-text text-body' : 'text-text-bright text-section'
        )}
      >
        <Facts>
          {title}
          {empty !== undefined && (
            // the section's empty state, a value of the heading's line: the reading ink, its
            // separator quiet (BRIEF-roles-rest part G)
            <>
              <Separator mark={<span className="text-small text-text-dim font-normal">·</span>} />
              <span className="text-small text-text font-normal">{empty}</span>
            </>
          )}
        </Facts>
      </h2>
      {children}
    </section>
  );
}

function Rows({ rows }: { rows: [string, ReactNode][] }) {
  return (
    <dl className="text-small grid min-w-0 grid-cols-1 gap-x-3.5 gap-y-2 sm:grid-cols-[200px_minmax(0,1fr)]">
      {rows.map(([term, value]) => (
        <div key={term} className="contents">
          <dt className="text-text-dim">{unitNode(term)}</dt>
          <dd className="min-w-0 [overflow-wrap:anywhere]">{unitNode(value)}</dd>
        </div>
      ))}
    </dl>
  );
}

const Dim = ({ children }: { children: ReactNode }) => (
  <span className="text-text-dim">{children}</span>
);

/** One field of a witness row: its value, the witness's own field name as its hover. */
function Field({ name, label, children }: { name: string; label?: string; children: ReactNode }) {
  return (
    <span title={name} className="whitespace-nowrap">
      {label !== undefined && <Dim>{label} </Dim>}
      {children}
    </span>
  );
}

/** Items of one row, a dim " · " between them: a separated run, each item whole. */
function Items({ items }: { items: ReactNode[] }) {
  return (
    <Facts>
      {items.map((item, i) => (
        <Fragment key={i}>
          {i > 0 && <Separator mark={<Dim>·</Dim>} />}
          {item}
        </Fragment>
      ))}
    </Facts>
  );
}

/** A key the witness stores, with the algorithm that verifies it as a tag (owner, manager). */
function WitnessKey({ k, note }: { k: { algorithm: number; argsHex: string }; note?: ReactNode }) {
  // the key and its note: a separated run, the dot quiet (the note given as its words); the key's
  // hex is the run's own words, breaking anywhere, so the mark after it is held to its last
  // characters (lane C6's fourth fix round: a page's span of the hex left the mark to open a line
  // where the hex filled its last line to the end)
  return (
    <span className="[overflow-wrap:anywhere]">
      <Facts>
        <span
          data-role="algorithm"
          className="text-meta text-text-dim border-base-border whitespace-nowrap border px-[5px] leading-4"
        >
          algorithm {k.algorithm}
        </span>{' '}
        {k.argsHex}
        {note && (
          <>
            <Separator mark={<Dim>·</Dim>} />
            {note}
          </>
        )}
      </Facts>
    </span>
  );
}

/**
 * `.bit` account internals, decoded from the witness (ID-B1 / ID-B2; lane P): one designed block
 * of grouped 32 px rows — the term on one line, the witness's last changes, status and witness
 * version, the owner and manager keys with their algorithm tags, records and sub-account flags,
 * the account and the next one. Keys are `text-meta`, values `text-small`; the witness's own field
 * names (`registered_at`, `last_edit_manager_at`, …) are each value's hover, nothing dropped.
 */
export function DotbitAccountData({ protocol }: { protocol: Of<'dotbit'> }) {
  const v = protocol.versions.at(-1);
  if (!v) throw new Error(`${protocol.itemId}: .bit has no versions`);
  const d = v.decoded;
  const expires = (
    <Field name="expired_at" label="expires">
      {unitNode(
        d.expiredAt === null ? (
          <Dim>not recorded</Dim>
        ) : (
          formatUtc8DateTime(Number(d.expiredAt) * 1000)
        )
      )}
    </Field>
  );
  // R3 (lane J): what the cell's lock args or its transaction's witnesses cannot give is said,
  // with the API's reason, in the row it would fill.
  const notRead = (reason: string | null) => (
    <span className="[overflow-wrap:anywhere]">
      <Facts>
        <Dim>not read</Dim>
        <Separator /> {reason}
      </Facts>
    </span>
  );
  const keyRows: { key: string; label: string; value: ReactNode }[] =
    d.owner && d.manager
      ? [
          { key: 'owner', label: 'owner key', value: <WitnessKey k={d.owner} /> },
          {
            key: 'manager',
            label: 'manager key',
            value: (
              <WitnessKey
                k={d.manager}
                note={
                  d.owner.algorithm === d.manager.algorithm &&
                  d.owner.argsHex === d.manager.argsHex && (
                    <span className="text-text">the same as the owner</span>
                  )
                }
              />
            ),
          },
        ]
      : [{ key: 'keys', label: 'owner · manager keys', value: notRead(d.lockUnreadable) }];
  const accountRow = {
    key: 'account',
    label: 'account → next',
    value: (
      <>
        {/* Lane P2's follow-up (items 8, 9): the account id is set as a head's id (HeadId), not
            held on one line: 42 characters at 13 px are 327.6 px, past the 288 px of the
            value column at 320 (the page ran 24 px wide); one line from 360 (328), two halves
            of 22 characters (171.6) at 320 */}
        <span title="account id" className="block">
          <HeadId value={d.accountId} kind="hash" />
        </span>
        <Dim> → </Dim>
        <Field name="next" label="next">
          {d.nextAccountId === null ? (
            <Dim>none</Dim>
          ) : (
            <AppLink look="inline" href={`/identities/dotbit/${d.nextAccountId}`}>
              {/* an account no witness has named has no name (re-sync round D): it is shown by
                  its id, as an id, never in the name's place as though it were one */}
              {d.nextAccountName ?? <ShortId value={d.nextAccountId} kind="hash" size="row" />}
            </AppLink>
          )}
        </Field>
      </>
    ),
  };
  let rows: { key: string; label: string; value: ReactNode }[];
  if (d.witnessUnreadable !== null) {
    rows = [
      { key: 'witness', label: 'witness', value: notRead(d.witnessUnreadable) },
      { key: 'term', label: 'expires', value: expires },
      ...keyRows,
      accountRow,
    ];
  } else {
    const changes = witnessChanges(d);
    const flags = subAccountFlags(d);
    rows = [
      {
        key: 'term',
        label: 'registered → expires',
        value: (
          <>
            <Field name="registered_at" label="registered">
              <Utc8DateTime timestamp={Number(d.registeredAt) * 1000} />
            </Field>
            <Dim> → </Dim>
            {expires}
          </>
        ),
      },
      ...(changes.length
        ? [{ key: 'changes', label: 'last changes', value: <Items items={changes} /> }]
        : []),
      {
        key: 'status',
        label: 'status · witness',
        value: (
          <Items
            items={[
              <Field key="s" name="status">
                0x{d.status.toString(16).padStart(2, '0')} <Dim>raw byte, as stored</Dim>
              </Field>,
              <Field key="w" name="witness version">
                <Dim>witness version</Dim> {d.witnessVersion}
              </Field>,
            ]}
          />
        ),
      },
      ...keyRows,
      {
        key: 'records',
        label: 'records · sub-accounts',
        value: (
          <Items
            items={[
              <Field key="r" name="records">
                {d.records.length} {countNoun(d.records.length, 'entry', 'entries')}
              </Field>,
              ...flags,
            ]}
          />
        ),
      },
      accountRow,
    ];
  }
  return (
    <Tier2Section title="Account data · cell and witness">
      <div className="min-w-0">
        {rows.map((row) => (
          <div
            key={row.key}
            data-row={row.key}
            className="border-row-rule grid min-h-8 min-w-0 grid-cols-1 items-center gap-x-4 border-t py-1.5 sm:grid-cols-[168px_minmax(0,1fr)]"
          >
            <span data-role="row-key" className="text-meta text-text-dim">
              {unitNode(row.label)}
            </span>
            <span data-role="row-value" className="text-small text-text min-w-0">
              {row.value}
            </span>
          </div>
        ))}
      </div>
      {/* a sentence, the reading ink at 13 px, its link in its look (ink and size roles: a credit in
          the quiet ink at 12 px) */}
      <p className="text-text text-small max-w-measure">
        {d.witnessUnreadable === null
          ? 'Decoded from the account data in the witness of tx'
          : 'Read from the cell itself; its transaction is tx'}{' '}
        <AppLink
          look="inline"
          // the witness's transaction opened at the account cell it made (its fold never hides it)
          href={transactionAtCellHref(v.cell.txHash, {
            txHash: v.cell.txHash,
            index: v.cell.outputIndex,
          })}
        >
          <Hash hash={v.cell.txHash} size="row" className="text-small" />
        </AppLink>
      </p>
    </Tier2Section>
  );
}

function witnessTime(value: string | null): ReactNode {
  if (value === null) return <Dim>not in this witness version</Dim>;
  if (value === '0') return 'never';
  return formatUtc8DateTime(Number(value) * 1000);
}

/** R2b-b-17: items only for the fields the API serves; "0" is a time never set. */
function witnessChanges(d: DotbitWitnessRead): ReactNode[] {
  const items: ReactNode[] = [];
  for (const [name, label, value] of [
    ['last_transfer_account_at', 'transfer', d.lastTransferAccountAt],
    ['last_edit_manager_at', 'manager edit', d.lastEditManagerAt],
    ['last_edit_records_at', 'records edit', d.lastEditRecordsAt],
  ] as const)
    if (value !== undefined)
      items.push(
        <Field key={name} name={name} label={label}>
          {witnessTime(value)}
        </Field>
      );
  if (typeof d.updatedAt === 'string')
    items.push(
      <Field key="updated_at" name="updated_at" label="updated">
        {witnessTime(d.updatedAt)}
      </Field>
    );
  return items;
}

function subAccountFlags(d: DotbitWitnessRead): ReactNode[] {
  const items: ReactNode[] = [];
  if (d.enableSubAccount !== undefined)
    items.push(
      <Field key="e" name="enable_sub_account" label="sub-accounts">
        {d.enableSubAccount === null ? (
          <Dim>not in this witness version</Dim>
        ) : (
          String(d.enableSubAccount)
        )}
      </Field>
    );
  if (d.renewSubAccountPrice !== undefined)
    items.push(
      <Field key="p" name="renew_sub_account_price" label="renew price">
        {d.renewSubAccountPrice === null ? (
          <Dim>not in this witness version</Dim>
        ) : (
          <>
            {BigInt(d.renewSubAccountPrice).toLocaleString('en-US')} <Dim>raw</Dim>
          </>
        )}
      </Field>
    );
  return items;
}

/** The `.bit` account a `.bit Cell` names, as it is now (ID-BC2: its state at minting is not served). */
export function BitCellAccountNow({ protocol }: { protocol: Of<'bit_cell'> }) {
  const d = protocol.versions.at(-1)?.decoded;
  if (!d) throw new Error(`${protocol.itemId}: .bit Cell has no versions`);
  const a = d.linkedAccount;
  return (
    <Tier2Section title="The .bit account it names, now">
      <Rows
        rows={[
          ['account', d.account],
          ['account id', d.accountId],
          ...(a
            ? ([
                [
                  'account now',
                  <Facts key="account">
                    <AppLink look="inline" href={`/identities/dotbit/${a.id}`}>
                      {a.name ?? <ShortId value={a.id} kind="hash" size="row" />}
                    </AppLink>
                    <Separator mark={<Dim>·</Dim>} />
                    <Dim>{a.isLive ? 'live' : 'not live'}</Dim>
                  </Facts>,
                ],
                [
                  'registered',
                  a.registeredAt === null ? (
                    <Dim>not recorded</Dim>
                  ) : (
                    formatUtc8DateTime(Number(a.registeredAt) * 1000)
                  ),
                ],
                [
                  'expires',
                  a.expiredAt === null ? (
                    <Dim>not recorded</Dim>
                  ) : (
                    formatUtc8DateTime(Number(a.expiredAt) * 1000)
                  ),
                ],
              ] as [string, ReactNode][])
            : ([['account now', <Dim key="none">not indexed</Dim>]] as [string, ReactNode][])),
        ]}
      />
    </Tier2Section>
  );
}

/** The did:ckb document as stored (ID-D4): the DID, its local ID, the data layout and the CBOR. */
export function DidStored({ protocol }: { protocol: Of<'did_ckb'> }) {
  const d = protocol.versions.at(-1)?.decoded;
  if (!d) throw new Error(`${protocol.itemId}: did:ckb has no versions`);
  // R1 (lane J): a document the API cannot read is said, with the reason; its bytes are the cell
  // data map above.
  if (d.documentUnreadable !== null)
    return (
      <Tier2Section title="Document as stored · not readable">
        <Rows
          rows={[
            ['DID', d.did],
            ['why', d.documentUnreadable],
          ]}
        />
      </Tier2Section>
    );
  const bytes = byteLength(d.documentCborHex, `${protocol.itemId} document`);
  const trailing = d.documentTrailingBytes;
  return (
    <Tier2Section title={`Document as stored · CBOR, ${formatCount(bytes, 'byte')}`}>
      <Rows
        rows={[
          ['DID', d.did],
          ['local ID', d.localId ?? <Dim>not set</Dim>],
          ['data layout', `V${d.documentVersion} (union variant 0)`],
          ...(trailing > 0
            ? ([
                [
                  'after the document',
                  `${formatCount(trailing, 'more byte')} in the field, not part of the document`,
                ],
              ] as [string, ReactNode][])
            : []),
        ]}
      />
      <pre className="bg-base-elevated text-text text-small whitespace-pre-wrap px-3.5 py-3 [overflow-wrap:anywhere]">
        {JSON.stringify(d.document, null, 2)}
      </pre>
    </Tier2Section>
  );
}

const ZERO_ID = /^0x0{40}$/;

/**
 * A row of the records as stored (protocol drift round, lane U, BRIEF-5 item 4): from sm the key
 * (at most 160 px), the ttl (70 px) and the value; below sm the key and the ttl on one line and the
 * value on its own line across the row, so the value's short id (17 characters at the small step,
 * 132.6 px) is never pushed past a 328 px phone line by the two columns before it (at 375 the third
 * column was 89 px). `__tests__/pages/dotcell-item-detail.test.tsx` holds the budgets.
 */
export const RECORD_ROW = {
  row: 'border-row-rule grid min-w-0 grid-cols-[minmax(0,1fr)_auto] gap-x-3 gap-y-0.5 border-t py-1.5 sm:grid-cols-[minmax(0,160px)_70px_minmax(0,1fr)] sm:gap-3',
  value: 'text-text col-span-2 min-w-0 [overflow-wrap:anywhere] sm:col-span-1',
} as const;

/**
 * `.cell` evidence (ID-DC6 / ID-DC7): the records exactly as the witness stores them, and the
 * name cell's namespace, shared lock and ring successor — all out of tier 1.
 */
export function DotcellStored({ protocol, item }: { protocol: Of<'dotcell'>; item: DotCellItem }) {
  const v = protocol.versions.at(-1);
  if (!v) throw new Error(`${protocol.itemId}: .cell has no versions`);
  const d = v.decoded;
  const next = useQuery({
    queryKey: ['dotcell-item-detail', d.nextId],
    queryFn: () => api.getDotCellItemDetail(d.nextId),
    enabled: !ZERO_ID.test(d.nextId),
    retry: retryTransientOnly,
  });
  // the name cell's lock in the one decision's words (lane P2's follow-up, item 6): a lock the
  // registry does not name by its code hash; a refusal says so in the row, the section drawn
  const lock = readPart(() => lockWordsText(cellLockWords(v.cell), 'row'));
  return (
    <>
      {d.records.length === 0 ? (
        <Tier2Section title="Records as stored · witness" empty="none in this version" />
      ) : (
        <Tier2Section title="Records as stored · witness">
          <div className="text-small">
            {d.records.map((r, i) => (
              <div
                key={`${r.key}:${i}`}
                data-record-row=""
                // below sm the value's line is the row's whole width under the key and its ttl
                // (`RECORD_ROW`): its short id, one unbreakable token, never runs past a phone's
                // line (it ran from 270 to 403 px at 375); from sm, the three columns as before
                className={RECORD_ROW.row}
              >
                <span className="[overflow-wrap:anywhere]">{r.key || '(empty key)'}</span>
                <span className="text-text-dim">ttl {r.ttl}</span>
                <span className={RECORD_ROW.value}>
                  {/* a record's value is a hex id here, the row size (U-09; it was 18…8) */}
                  <ShortId value={r.valueHex} kind="hash" size="row" />
                </span>
              </div>
            ))}
          </div>
        </Tier2Section>
      )}
      <Tier2Section title="Name cell">
        <Rows
          rows={[
            [
              `Type · ${v.cell.typeName ? withNameBy(v.cell.typeName, v.cell.typeNameBy) : 'not named'}`,
              <Facts key="namespace">
                {item.namespaceArgs}
                <Separator mark={<Dim>·</Dim>} />
                <Dim>the namespace, the same for every name</Dim>
              </Facts>,
            ],
            [
              lock.error === undefined ? `Lock · ${lock.value}` : 'Lock',
              <Facts key="lock">
                {lock.error !== undefined && (
                  <PartReadError
                    what="the lock's words"
                    where={`cell ${v.cell.txHash}:${v.cell.outputIndex}`}
                    error={lock.error}
                  />
                )}
                <AppLink look="inline" href={`/address/${v.cell.ownerAddress}`}>
                  <Hash
                    hash={v.cell.ownerAddress}
                    kind="address"
                    size="row"
                    className="text-small"
                  />
                </AppLink>
                <Separator mark={<Dim>·</Dim>} />
                {/* prose (lane C6's second fix round, T3) */}
                <ProseFact>
                  <Dim>
                    names are held under this lock; ownership is the owner field in the data
                  </Dim>
                </ProseFact>
              </Facts>,
            ],
            ['Name id', item.identityId],
            ['Records hash', d.recordsHash],
            [
              'Next in the ring',
              ZERO_ID.test(d.nextId) ? (
                <Dim>the ring&apos;s end</Dim>
              ) : next.data ? (
                <AppLink look="inline" href={`/identities/dotcell/${next.data.identityId}`}>
                  {next.data.name}
                </AppLink>
              ) : (
                <>
                  <AppLink look="inline" href={`/identities/dotcell/${d.nextId}`}>
                    <Hash hash={d.nextId} size="row" className="text-small" />
                  </AppLink>
                  <AssetReadState label="its name" error={next.error} read={next} />
                </>
              ),
            ],
          ]}
        />
      </Tier2Section>
    </>
  );
}
