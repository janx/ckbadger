'use client';
import { Fragment } from 'react';
import Link from '@/components/ui/link';
import type { Cell, CellElfAnalysis } from '@/lib/api';
import { BlockLink } from '@/components/ui/block-link';
import { CELL_COLORS } from '@/lib/design-tokens';
import { OutpointIndex } from '@/components/ui/outpoint-index';
import { PromptHeading } from '@/components/ui/prompt-heading';
import {
  NOT_IN_REGISTRY,
  NOT_IN_REGISTRY_TITLE,
  OtherFamilyBinary,
  otherFamilyTitle,
} from '@/components/scripts/script-code-evidence';
import { SectionDisclosure } from '@/components/ui/section-disclosure';
import { Facts, ProseFact, Separator } from '@/components/ui/units';

const DATA_HASH_TYPES = new Set(['data', 'data1', 'data2']);
/** A cell or script link in the lock blue; the global `a:hover` jade still wins over it. */

function liveUsers(reference: { lockLiveCellsCount: number; typeLiveCellsCount: number }): number {
  return reference.lockLiveCellsCount + reference.typeLiveCellsCount;
}

/**
 * "This cell is code" (CellCode board): how scripts name this binary — by the Type ID's type
 * hash (follows upgrades) or by its data hash (pins it) — with the live cells that use each way,
 * and what built it, read from the binary's own .comment and .riscv.attributes sections. The
 * ELF's parts are not tabled here: the microscope below names every byte.
 */
export function CodeCellBoard({ cell }: { cell: Cell }) {
  if (!cell.elf || !cell.codeCell) return null;
  const { codeCell, elf } = cell;
  const names = (cell.codeCellOf ?? []).map((script) => script.name);
  const typeHash = cell.cellOutputMolecule?.typeScriptHash ?? null;
  const byType = typeHash
    ? codeCell.currentReferences.filter(
        (reference) => reference.hashType === 'type' && reference.referenceHash === typeHash
      )
    : [];
  const byData = codeCell.currentReferences.filter(
    (reference) =>
      DATA_HASH_TYPES.has(reference.hashType) && reference.referenceHash === codeCell.versionHash
  );
  const otherReferences = codeCell.currentReferences.filter(
    (reference) => !byType.includes(reference) && !byData.includes(reference)
  );
  const typeUsers = byType.reduce((n, reference) => n + liveUsers(reference), 0);
  const dataUsers = byData.reduce((n, reference) => n + liveUsers(reference), 0);
  // the scripts that name it, a run of names, each slash held to the name before it (lane C6's
  // second fix round: the probe's genesis code cell drew them joined by a raw " / ")
  const who =
    names.length === 0 ? null : (
      <>
        <Facts>
          {names.map((name, i) => (
            <Fragment key={i}>
              {i > 0 && (
                <>
                  <Separator mark="/" />{' '}
                </>
              )}
              {name}
            </Fragment>
          ))}
        </Facts>{' '}
      </>
    );
  return (
    <section aria-labelledby="code-cell-heading" className="min-w-0 space-y-3">
      {/* Rubbing × Song print, phase 5 (A8): the code, run on the script name(s) it is; a binary
          no registered script names runs on nothing. */}
      <PromptHeading
        id="code-cell-heading"
        command="Code"
        args={names.length ? names.join(' · ') : undefined}
      />
      <p className="text-body max-w-measure leading-relaxed">
        Its data is a RISC-V program. A script names it in one of two ways, and each way decides
        what happens when the code changes.
      </p>
      <div className="text-small grid gap-7 leading-relaxed md:grid-cols-3">
        <div
          data-testid="code-by-type-hash"
          className="flex min-w-0 flex-col gap-1 border-t-2 pt-2.5"
          style={{ borderTopColor: CELL_COLORS.type }}
        >
          <span className="text-text-dim">
            <Facts>
              by type hash
              <Separator /> hash_type type
            </Facts>
          </span>
          {typeHash ? (
            <>
              <span className="text-text-bright [overflow-wrap:anywhere]">{typeHash}</span>
              <span>
                <span className="text-text-bright">{typeUsers.toLocaleString('en-US')}</span> live{' '}
                {who}cells name it this way. They follow upgrades: whatever cell carries this type
                id next is what they run.
              </span>
            </>
          ) : (
            <span className="text-text">
              No type script: no one can name this binary by type hash.
            </span>
          )}
        </div>
        <div
          data-testid="code-by-data-hash"
          className="flex min-w-0 flex-col gap-1 border-t-2 pt-2.5"
          style={{ borderTopColor: CELL_COLORS.data }}
        >
          <span className="text-text-dim">
            <Facts>
              by data hash
              <Separator /> hash_type data1 / data2
            </Facts>
          </span>
          <span className="text-text-bright [overflow-wrap:anywhere]">{codeCell.versionHash}</span>
          <span>
            <span className="text-text-bright">{dataUsers.toLocaleString('en-US')}</span> live cells
            pin this exact binary. A pin survives any upgrade, and keeps working if anyone redeploys
            the same bytes.
          </span>
        </div>
        <div
          data-testid="code-built-with"
          className="border-text-ghost flex min-w-0 flex-col gap-1 border-t-2 pt-2.5"
        >
          <span className="text-text-dim">built with</span>
          {elf.status === 'parsed' ? (
            <BuiltWith elf={elf} />
          ) : (
            <span data-testid="code-elf-unparsed" className="[overflow-wrap:anywhere]">
              Its data starts like an ELF file but does not parse, so what built it is unknown:{' '}
              <span className="text-text-bright">{elf.reason}</span>
            </span>
          )}
        </div>
      </div>
      {otherReferences.length > 0 && (
        // the other names of this code and their live cells: values, the reading ink (R3), at
        // 13 px (lane P1, the ink and size roles: a link and its count were 12)
        <ul className="text-text text-small space-y-1">
          {otherReferences.map((reference) => (
            <li
              key={`${reference.referenceHash}-${reference.hashType}`}
              className="[overflow-wrap:anywhere]"
            >
              <Facts>
                Also named as{' '}
                <Link
                  href={`/script/${reference.referenceHash}?hashType=${reference.hashType}`}
                  look="inline"
                >
                  <Facts>
                    {reference.hashType}
                    <Separator /> {reference.referenceHash}
                  </Facts>
                </Link>
                <Separator /> {liveUsers(reference).toLocaleString('en-US')} live cells
              </Facts>
            </li>
          ))}
        </ul>
      )}
      {/* the library's inner disclosure (lane cd-fixes-controls, the disclosure sweep); its versions
          keep the 13 px they took from the disclosure */}
      <SectionDisclosure form="inner" summary="Type ID lineage of these bytes">
        <div className="text-small space-y-1.5">
          {codeCell.typeIdVersions.length ? (
            codeCell.typeIdVersions.map((item) => (
              <p
                key={`${item.typeScriptHash}:${item.codeCellTxHash}:${item.codeCellOutputIndex}`}
                className="max-w-measure [overflow-wrap:anywhere]"
              >
                <Facts>
                  <span className={item.thisBinary ? 'text-text-bright' : 'text-text-dim'}>
                    <Facts>
                      Version {item.ordinal}
                      {item.thisBinary && (
                        <>
                          <Separator /> these bytes
                        </>
                      )}
                      {item.reactivation && (
                        <>
                          <Separator /> reactivated
                        </>
                      )}
                      {/* another family's binary, by the family rule (the registry's family, or
                          the first registered Type ID's to deploy it; lane X: also `registered:
                          false`), says whose it is, in lane X's words (lane U's third follow-up);
                          any other the registry does not list for the Type ID's family, that it is
                          not in the registry (protocol drift round, lane W) */}
                      {item.otherFamily ? (
                        <>
                          <Separator />{' '}
                          <span
                            data-testid="type-id-version-other-family"
                            title={otherFamilyTitle(item.otherFamily, 'Type ID')}
                          >
                            <OtherFamilyBinary
                              other={{
                                familyName: item.otherFamily.familyName,
                                versionHash: item.versionHash,
                              }}
                            />
                          </span>
                        </>
                      ) : (
                        item.registered === false && (
                          <>
                            <Separator />{' '}
                            <span
                              data-testid="type-id-version-unlisted"
                              title={NOT_IN_REGISTRY_TITLE}
                            >
                              {NOT_IN_REGISTRY}
                            </span>
                          </>
                        )
                      )}
                    </Facts>
                  </span>{' '}
                  <Link
                    href={`/cell/${item.codeCellTxHash}-${item.codeCellOutputIndex}`}
                    look="inline"
                  >
                    {item.codeCellTxHash}
                    <OutpointIndex index={item.codeCellOutputIndex} />
                  </Link>
                  <Separator /> observed block{' '}
                  <BlockLink look="inline" number={item.observedAtBlock} />
                </Facts>
              </p>
            ))
          ) : (
            <p className="text-text">No registered Type ID version history for this binary.</p>
          )}
          {codeCell.upgradeCohort.map((item) => (
            <p
              key={`${item.currentTxHash}:${item.currentOutputIndex}`}
              className="max-w-measure [overflow-wrap:anywhere]"
            >
              <Facts>
                <Link
                  href={`/cell/${item.previousTxHash}-${item.previousOutputIndex}`}
                  look="inline"
                >
                  Input {item.previousTxHash}
                  <OutpointIndex index={item.previousOutputIndex} />
                </Link>{' '}
                →{' '}
                <Link href={`/cell/${item.currentTxHash}-${item.currentOutputIndex}`} look="inline">
                  output #{item.currentOutputIndex}
                </Link>
                <Separator />{' '}
                {item.binaryChanged === null
                  ? 'previous binary hash unavailable'
                  : item.binaryChanged
                    ? 'binary changed'
                    : 'same binary'}
              </Facts>
            </p>
          ))}
        </div>
      </SectionDisclosure>
    </section>
  );
}

/** What built the binary, from its own .comment and .riscv.attributes sections. */
function BuiltWith({ elf }: { elf: CellElfAnalysis }) {
  const comment = elf.comment?.split(' · ').filter(Boolean) ?? [];
  const stripped = !elf.sections.some((section) => section.name === '.symtab');
  const attributes = elf.riscvAttributes;
  return (
    <>
      {comment.length ? (
        comment.map((piece) => (
          <span key={piece} className="text-text-bright [overflow-wrap:anywhere]">
            {piece}
          </span>
        ))
      ) : (
        <span className="text-text">No .comment section</span>
      )}
      {/* the target is one token as long as the toolchain writes it ("rv64i2p1_m2p0_a2p1_c2p0_
          zmmul1p0_zba1p0_zbb1p0_zbc1p0_zbs1p0", 60 characters, 468 px at 13 px): it breaks inside
          itself, as a long hash does on the page, so the column holds it (the lead's look at
          97c3c803: USDI's code cell scrolled the page sideways at 390 and at 1280 px) */}
      <span className="[overflow-wrap:anywhere]">
        <Facts>
          {attributes?.status === 'parsed' && attributes.arch ? `target ${attributes.arch} · ` : ''}
          {attributes?.status === 'unparsed' && (
            <>
              <span data-testid="code-target-unread" title={attributes.reason}>
                target unknown: .riscv.attributes does not parse
              </span>
              <Separator />{' '}
            </>
          )}
          {/* the sentence that ends the line is prose, the run's last item (lane C6's third fix
              round, L4): it flows as a sentence, no box moving it whole to a line of its own */}
          {stripped ? (
            <>
              entry 0x{BigInt(elf.header.entry).toString(16)}
              <Separator />{' '}
              <ProseFact>
                no symbol table. Read from the binary&apos;s own .comment and .riscv.attributes
                sections.
              </ProseFact>
            </>
          ) : (
            <ProseFact>
              entry 0x{BigInt(elf.header.entry).toString(16)}. Read from the binary&apos;s own
              .comment and .riscv.attributes sections.
            </ProseFact>
          )}
        </Facts>
      </span>
    </>
  );
}
