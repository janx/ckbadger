// Consistency lane E follow-up: the genes a DOB decoder step reads. A step the API maps (a reviewed
// decoder dialect, `crates/dob-decoder/src/pattern.rs`) gives its genes; a step it cannot map gives
// none, but its cluster's stored description still declares the pattern — DOB/0 `dob.pattern`,
// DOB/1 `dob.decoders[step].pattern` — as rows `[name, type, offset, length, rule, args?]`. That
// declaration is chain data and is read for that step only, named as a declaration where it is
// shown. R4 (lane J, J6): what the description's author wrote never throws — a declaration that
// cannot be read is stated on its step (`notRead`); only a description that contradicts the API's
// own reading of it (none, or not JSON, while the API read a DOB pattern from it) throws.
import type { CurrentPattern, GeneDefinition } from '@/lib/api';

type DobStep = Extract<CurrentPattern, { status: 'dob' }>['steps'][number];

/** Where a step's genes come from: the API's reviewed byte map, or the description's declaration. */
export type GeneSource = 'decoder' | 'description' | 'none';

/** Why a step's declared pattern is not read: what the description's author wrote. */
export interface DeclaredNotRead {
  notRead: string;
}

const isByteRangeRow = (
  row: unknown
): row is [string, string, number, number, string, ...unknown[]] =>
  Array.isArray(row) &&
  typeof row[0] === 'string' &&
  row[0] !== '' &&
  typeof row[1] === 'string' &&
  Number.isSafeInteger(row[2]) &&
  (row[2] as number) >= 0 &&
  Number.isSafeInteger(row[3]) &&
  (row[3] as number) >= 0 &&
  typeof row[4] === 'string';

const stepName = (step: DobStep) =>
  `decoder step ${step.step + 1} (${step.decoderReference.type} ${step.decoderReference.hash})`;

const isObject = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value);

/**
 * A declared decoder hash as the API's parser reads it (`dob_decode_worker` `decode_hex_field`: a
 * lowercase `0x` is stripped, the hex digits read in either case), printed as the API prints a
 * `decoderReference.hash`: `0x` + lowercase. Not hex: null.
 */
function declaredHash(hash: string): string | null {
  const digits = hash.startsWith('0x') ? hash.slice(2) : hash;
  return /^(?:[0-9a-fA-F]{2})*$/.test(digits) ? `0x${digits.toLowerCase()}` : null;
}

/**
 * The byte-range pattern the cluster's description declares for `step`, as gene definitions in
 * declaration order; null when that step's declared pattern is not byte ranges (a DOB/1 renderer's
 * composition rows); `{ notRead }` when what the description's author wrote cannot give it — the
 * description declares no pattern for the step, names another decoder than the step's, or mixes
 * byte-range rows with other rows. The step's entry is found as the API's parser finds it
 * (`parse_decoder_steps`): a non-empty `dob.decoders` list by step, each entry `{decoder, pattern}`
 * or the decoder itself beside its pattern; otherwise `dob.decoder` with `dob.pattern`. Throws only
 * when the description is absent or not JSON although the API read a DOB pattern from it.
 */
export function declaredStepGenes(
  description: string | null,
  step: DobStep,
  context: string
): GeneDefinition[] | null | DeclaredNotRead {
  if (description === null)
    throw new Error(
      `${context}: ${stepName(step)} has no byte mapping and the cluster has no description to declare its pattern`
    );
  let parsed: unknown;
  try {
    parsed = JSON.parse(description);
  } catch {
    throw new Error(
      `${context}: the cluster’s description is not JSON, but ${stepName(step)} needs its pattern`
    );
  }
  const n = step.step + 1;
  const dob = isObject(parsed) ? parsed.dob : undefined;
  const decoders = isObject(dob) && Array.isArray(dob.decoders) ? dob.decoders : [];
  const raw: unknown = !isObject(dob)
    ? undefined
    : decoders.length > 0
      ? decoders[step.step]
      : step.step === 0
        ? { decoder: dob.decoder, pattern: dob.pattern }
        : undefined;
  const entry = isObject(raw) ? raw : undefined;
  if (!entry || entry.pattern === undefined)
    return { notRead: `the cluster’s description declares no DOB pattern for decoder step ${n}` };
  const decoder = entry.decoder !== undefined ? entry.decoder : entry;
  const type = isObject(decoder) ? decoder.type : undefined;
  const hash = isObject(decoder) ? decoder.hash : undefined;
  if (
    type !== step.decoderReference.type ||
    typeof hash !== 'string' ||
    declaredHash(hash) !== step.decoderReference.hash.toLowerCase()
  )
    return {
      notRead: `the cluster’s description for decoder step ${n} names decoder ${String(type)} ${String(hash)}, not the step’s ${step.decoderReference.type} ${step.decoderReference.hash}`,
    };
  if (!Array.isArray(entry.pattern)) return null;
  const rows: unknown[] = entry.pattern;
  const ranged = rows.map(isByteRangeRow);
  if (!ranged.some(Boolean)) return null;
  const odd = ranged.indexOf(false);
  if (odd >= 0)
    return {
      notRead: `decoder step ${n}’s declared pattern mixes byte ranges with other rows (row ${odd + 1})`,
    };
  return (rows as [string, string, number, number, string, ...unknown[]][]).map((row, index) => ({
    index,
    traitIndex: index,
    valueIndex: 0,
    name: row[0],
    typeTag: row[1],
    byteOffset: String(row[2]),
    byteLength: String(row[3]),
    rule: row[4],
    ruleArguments: row[5] === undefined ? null : row[5],
  }));
}

/**
 * The genes one decoder step reads, and where they come from. `description` is the cluster's
 * stored description; `undefined` while it is still loading (an unmapped step then reads nothing
 * yet), `null` when the cluster has none. A step whose pattern the API could not read
 * (`unreadable`, R4 lane J J6) reads none, from the description either. `notRead`: why the step's
 * declared pattern is not read (absent when it is, or when nothing was to be read).
 */
export function stepGenes(
  step: DobStep,
  description: string | null | undefined,
  context: string
): { source: GeneSource; genes: GeneDefinition[]; notRead?: string } {
  if (step.description.status === 'supported')
    return {
      source: 'decoder',
      genes: [...step.description.genes].sort((a, b) => a.index - b.index),
    };
  if (step.description.status === 'unreadable' || description === undefined)
    return { source: 'none', genes: [] };
  const declared = declaredStepGenes(description, step, context);
  if (declared === null) return { source: 'none', genes: [] };
  if ('notRead' in declared) return { source: 'none', genes: [], notRead: declared.notRead };
  return { source: 'description', genes: declared };
}
