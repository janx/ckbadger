import { CkbAmount } from '@/components/ui/ckb-amount';
import { formatAccumulatedRate, type DaoHeader } from '@/lib/dao-header';
import type { ReactNode } from 'react';
import { Facts, Separator, labelled, closable } from '@/components/ui/units';

/**
 * The four DAO header fields, decoded without economic reinterpretation beyond naming them.
 * S only counts compensation still owed and the burnt share; it holds nothing for anyone. Each line
 * and the note stand on the measure (readability R4, lane B7); the note explains, so it reads in
 * the reading ink at the body step (it was the quiet ink at the raw data's small step, 148
 * characters a line across the header's column).
 */
export function DaoHeaderFields({
  dao,
  arIsRate = true,
}: {
  dao: DaoHeader;
  /**
   * Whether the AR word is an accumulated rate, as the API says of an uncle's header (consensus
   * does not check an uncle's DAO field: an AR of 0 is held and is no rate). A canonical header's
   * always is.
   */
  arIsRate?: boolean;
}) {
  return (
    // the fields in the exact form (R5; polish lane L, 6.1): sentences of the evidence tier, not a
    // table column, so no padding ("5,191,101,386 CKB", it was "5,191,101,386.00000000 CKB")
    <div className="mt-2 space-y-2" aria-label="Decoded DAO header">
      {/* each field one run of facts (lane C6's fix round): its letter, then its name held to its
          value, the dot quiet as the words; the run breaks between them, never inside a fact
          that fits its line */}
      <Field name="C" label="total issued">
        <CkbAmount form="exact" shannons={dao.C} signed={false} tone="plain" />
      </Field>
      <p className="max-w-measure">
        {arIsRate ? (
          <Facts>
            {quiet('AR')}
            <Separator mark={QUIET_DOT} />
            {labelled('accumulated rate', formatAccumulatedRate(dao.AR), QUIET)}
          </Facts>
        ) : (
          <Facts>
            {quiet('AR')}
            <Separator mark={QUIET_DOT} />
            {dao.AR.toString()}
            <Separator mark={QUIET_DOT} />
            {quiet('no accumulated rate: consensus does not check an uncle’s DAO field')}
          </Facts>
        )}
      </p>
      <Field name="S" label="compensation still owed + the burnt share">
        <CkbAmount form="exact" shannons={dao.S} signed={false} tone="plain" />
      </Field>
      <Field name="U" label="protocol occupied">
        <CkbAmount form="exact" shannons={dao.U} signed={false} tone="plain" />
      </Field>
      <p className="text-text text-body max-w-measure">
        S counts the burnt share alongside compensation still owed to live deposits; it holds
        nothing for anyone. U includes genesis virtual occupied capacity. These are the four
        little-endian u64 header fields.
      </p>
    </div>
  );
}

/** Words in the quiet ink: a field's letter, its name, its dots. */
const QUIET = 'text-text-dim';
const quiet = (words: string) => <span className={QUIET}>{words}</span>;
const QUIET_DOT = quiet('·');

/** A field as one run: its letter, then its name held to its value. */
function Field({
  name,
  label,
  children,
  close,
}: {
  name: string;
  label: string;
  children: ReactNode;
  /** A run's closing mark, inside the field's last item (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  return (
    <p className="max-w-measure">
      <Facts close={close}>
        {quiet(name)}
        <Separator mark={QUIET_DOT} />
        {labelled(label, children, QUIET)}
      </Facts>
    </p>
  );
}

// a closing mark after it goes inside its last box (`close`; lane C6's second fix round, T2)
closable(Field);
