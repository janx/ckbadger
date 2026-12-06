import { fullText } from '@/__tests__/utils/full-text';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { CodeCellBoard } from '@/components/cell/code-cell-board';
import { elfParts } from '@/lib/cell-parts';
import type { Cell } from '@/lib/api';
import { expectPrompt } from '@/__tests__/utils/prompt-heading';
import { inkOf, READING } from '@/__tests__/utils/ink-role';
import { typeStepOf } from '@/__tests__/utils/type-step-of';

const txA = `0x${'11'.repeat(32)}`;
const txB = `0x${'22'.repeat(32)}`;
const reference = `0x${'33'.repeat(32)}`;
const binaryA = `0x${'44'.repeat(32)}`;
const binaryB = `0x${'55'.repeat(32)}`;
const cell = {
  txHash: txB,
  outputIndex: 1,
  elf: {
    status: 'parsed',
    header: {
      class: 'ELF64',
      endian: 'little',
      machine: 243,
      entry: '9007199254740993',
      programHeaderOffset: '64',
      sectionHeaderOffset: '0',
      flags: 5,
      headerSize: 64,
      programHeaderEntrySize: 56,
      programHeaderCount: 1,
      sectionHeaderEntrySize: 0,
      sectionHeaderCount: 0,
      sectionNameIndex: 0,
    },
    programHeaders: [
      {
        index: 0,
        kind: 1,
        flags: 5,
        fileOffset: '128',
        fileSize: '16',
        virtualAddress: '9007199254740993',
        memorySize: '32',
        alignment: '8',
      },
    ],
    sections: [
      {
        index: 0,
        name: '.bss',
        kind: 8,
        flags: '3',
        address: '8192',
        fileOffset: null,
        fileSize: null,
        memorySize: '16',
        alignment: '8',
      },
    ],
    unassignedFileRanges: [{ start: 120, end: 128 }],
    comment: 'rustc 1.99',
    riscvAttributes: { status: 'parsed', arch: 'rv64imac' },
  },
  codeCell: {
    versionHash: binaryB,
    currentReferences: [
      { referenceHash: reference, hashType: 'type', lockLiveCellsCount: 9, typeLiveCellsCount: 2 },
    ],
    typeIdVersions: [
      {
        typeScriptHash: reference,
        ordinal: 1,
        versionHash: binaryA,
        codeCellTxHash: txA,
        codeCellOutputIndex: 0,
        observedAtBlock: 100,
        reactivation: false,
        thisBinary: false,
      },
      {
        typeScriptHash: reference,
        ordinal: 2,
        versionHash: binaryB,
        codeCellTxHash: txB,
        codeCellOutputIndex: 1,
        observedAtBlock: 200,
        reactivation: false,
        thisBinary: true,
      },
      {
        typeScriptHash: reference,
        ordinal: 1,
        versionHash: binaryA,
        codeCellTxHash: txA,
        codeCellOutputIndex: 2,
        observedAtBlock: 300,
        reactivation: true,
        thisBinary: false,
      },
    ],
    upgradeCohort: [
      {
        previousTxHash: txA,
        previousOutputIndex: 0,
        currentTxHash: txB,
        currentOutputIndex: 1,
        typeScriptHash: reference,
        previousVersionHash: binaryA,
        currentVersionHash: binaryB,
        binaryChanged: true,
      },
    ],
  },
} as Cell;

describe('CodeCellBoard', () => {
  // Rubbing × Song print, phase 5 (A8): the code, run on the script name(s) it is; the section is
  // named by the heading, args and all.
  it('runs the code command on the scripts it is, and on nothing when no script names it', () => {
    const script = (name: string) => ({ name, codeHash: reference, hashType: 'type' });
    const { unmount } = render(
      <CodeCellBoard cell={{ ...cell, codeCellOf: [script('JoyID'), script('Omnilock')] }} />
    );
    const heading = screen.getByRole('heading', { name: 'Code JoyID · Omnilock' });
    expectPrompt(heading, 'Code', 'JoyID · Omnilock');
    expect(screen.getByRole('region', { name: 'Code JoyID · Omnilock' })).toContainElement(heading);
    unmount();
    render(<CodeCellBoard cell={{ ...cell, codeCellOf: [] }} />);
    expectPrompt(screen.getByRole('heading', { name: 'Code' }), 'Code');
  });
  // lane C6's second fix round: the probe's new pages (the genesis code cell) found the scripts a
  // binary is named by joined by a raw " / ", a line free to open with it: a run of names, each
  // mark held to the name before it
  it('draws the scripts that name it as a run, each slash held to the name before it', () => {
    const script = (name: string) => ({ name, codeHash: reference, hashType: 'type' });
    render(
      <CodeCellBoard
        cell={{
          ...cell,
          codeCellOf: [script('Default Lock'), script('Omnilock'), script('JoyID')],
          cellOutputMolecule: {
            bytes: '0x',
            fields: [],
            lockScriptHash: `0x${'66'.repeat(32)}`,
            typeScriptHash: reference,
          },
        }}
      />
    );
    const byType = screen.getByTestId('code-by-type-hash');
    expect(byType.textContent!.replace(/\u00a0/g, ' ')).toMatch(
      / live Default Lock \/ Omnilock \/ JoyID cells name it this way/
    );
    const held = [...byType.querySelectorAll('[data-separator]')]
      .map((el) => el.textContent!.trim())
      .filter((t) => t.endsWith('/'));
    expect(held).toHaveLength(2);
  });
  it('identifies this binary by canonical Type ID version ordinal and keeps reactivation at its original ordinal', () => {
    render(<CodeCellBoard cell={cell} />);
    expect(screen.getByText(fullText(/Version 2 · these bytes/))).toBeInTheDocument();
    expect(screen.getByText(fullText(/Version 1 · reactivated/))).toBeInTheDocument();
    expect(screen.getByRole('link', { name: `${txB}:1` })).toHaveAttribute(
      'href',
      `/mainnet/cell/${txB}-1`
    );
    expect(screen.getByText(/binary changed/)).toBeInTheDocument();
    // the lineage folds in the library's inner disclosure (lane cd-fixes-controls, the disclosure
    // sweep): shut, its words 13 px in tier 1's reading ink (they were quiet), where the cell page
    // draws the board, its versions 13 px under them as before
    const lineage = screen.getByText('Type ID lineage of these bytes');
    expect(lineage).toHaveClass('text-small', 'text-text');
    expect(lineage.closest('details')).not.toHaveAttribute('open');
    expect(screen.getByText(fullText(/Version 2 · these bytes/)).closest('div')).toHaveClass(
      'text-small'
    );
  });
  // Protocol drift round, lane W: a version the chain delivered under the Type ID that the
  // registry does not list says so on its own line of the lineage, and only there (the API's
  // `registered: false`); a registered version says nothing of it.
  it('says of a lineage version the registry does not list that it is not in the registry', () => {
    const [first, second, third] = cell.codeCell!.typeIdVersions;
    render(
      <CodeCellBoard
        cell={{
          ...cell,
          codeCell: {
            ...cell.codeCell!,
            typeIdVersions: [
              { ...first, registered: true },
              { ...second, registered: false },
              { ...third, registered: true },
            ],
          },
        }}
      />
    );
    const unlisted = screen.getAllByTestId('type-id-version-unlisted');
    expect(unlisted).toHaveLength(1);
    expect(unlisted[0]).toHaveTextContent(/^not in the registry$/);
    expect(unlisted[0]).toHaveAttribute(
      'title',
      'Observed on chain; the registry this explorer reads does not list this binary.'
    );
    expect(
      screen.getByText(fullText(/^Version 2 · these bytes · not in the registry$/))
    ).toBeInTheDocument();
    expect(screen.queryByText(fullText(/Version 1 · not in the registry/))).toBeNull();
  });
  // Lane U's third follow-up (BRIEF-8): since lane X `registered: false` is also said of a binary
  // the registry lists under ANOTHER family that the Type ID ran (testnet's USDI Asset Type ID ran
  // the xUDT binary first, at block 15,069,956: its code cell page drew "not in the registry" of
  // it, measured by the lead). With `otherFamily` the row says whose binary it is, in lane X's
  // words, and never "not in the registry"; with none, the tag as before. The lineage entry is in
  // the API's shape (`otherFamily: { familyId, familyName | null } | null`, the Rust catch-up's
  // sixth dispatch); `otherFamily` is the binary's family by the family rule, so a binary the
  // registry lists nowhere can carry it too (lane U's BRIEF-9).
  it('says of a lineage version that is another family’s binary whose it is, never "not in the registry"', () => {
    const [first, second, third] = cell.codeCell!.typeIdVersions;
    render(
      <CodeCellBoard
        cell={{
          ...cell,
          codeCell: {
            ...cell.codeCell!,
            typeIdVersions: [
              {
                ...first,
                registered: false,
                otherFamily: { familyId: 'xudt', familyName: 'xUDT' },
              },
              { ...second, registered: false, otherFamily: null },
              {
                ...third,
                registered: false,
                otherFamily: { familyId: 'no-name', familyName: null },
              },
            ],
          },
        }}
      />
    );
    const others = screen.getAllByTestId('type-id-version-other-family');
    expect(others).toHaveLength(2);
    expect(others[0]).toHaveTextContent(/^xUDT's binary$/);
    expect(others[0].querySelector('a')).toHaveAttribute('href', '/mainnet/scripts/xUDT');
    // re-pinned (lane U's BRIEF-9): the title says whose binary it is, another family's than the
    // Type ID's, and nothing of the registry: `otherFamily` is the binary's family by the family
    // rule (the registry's, or the first registered Type ID's to deploy it), so a binary the
    // registry lists nowhere answers it too ("The registry lists this binary under another family,
    // xUDT." stood here, false of that case)
    expect(others[0]).toHaveAttribute(
      'title',
      "This is xUDT's binary, another family's than the Type ID's."
    );
    for (const other of others) expect(other.getAttribute('title')).not.toMatch(/registry|list/i);
    // a family with no name: its binary by its hash, lane X's fallback; the title names its id
    expect(others[1]).toHaveTextContent(third.versionHash);
    expect(others[1]).toHaveAttribute(
      'title',
      "This is no-name's binary, another family's than the Type ID's."
    );
    // the one binary the registry lists nowhere keeps the tag
    expect(screen.getAllByTestId('type-id-version-unlisted')).toHaveLength(1);
    expect(screen.queryByText(fullText(/Version 1 · not in the registry/))).toBeNull();
    expect(
      screen.getByText(fullText(/^Version 2 · these bytes · not in the registry$/))
    ).toBeInTheDocument();
  });
  // Lane V's third dispatch, item 9 (the lead's look at 97c3c803, there before this round): USDI
  // Asset's code cell (testnet 0xaec423c2…204fee:0) names its target as the toolchain writes it,
  // one 60-character token with no break in it, and the "built with" column scrolled the page
  // sideways at 390 and at 1280 px. The column holds it: the token breaks inside itself, as a long
  // hash does on the page (docs/RESPONSIVE_LAYOUT.md, principle 1; jsdom lays nothing out, so the
  // rule is read off the boxes, as the long-value tests read it).
  it('lets a long ELF target break inside itself, so the built-with column holds it', () => {
    const target = 'rv64i2p1_m2p0_a2p1_c2p0_zmmul1p0_zba1p0_zbb1p0_zbc1p0_zbs1p0';
    if (cell.elf?.status !== 'parsed') throw new Error('fixture');
    render(
      <CodeCellBoard
        cell={{
          ...cell,
          elf: { ...cell.elf, riscvAttributes: { status: 'parsed', arch: target } },
        }}
      />
    );
    const column = screen.getByTestId('code-built-with');
    expect(column).toHaveClass('min-w-0');
    expect(column).toHaveTextContent(`target ${target} · entry 0x20000000000001`);
    // the innermost box that holds the whole target (its words may be drawn in several pieces)
    const holder = [...column.querySelectorAll<HTMLElement>('*')]
      .filter((el) => el.textContent?.includes(target))
      .find((el) => ![...el.children].some((child) => child.textContent?.includes(target)));
    if (!holder) throw new Error('no box holds the target');
    const boxes: HTMLElement[] = [];
    for (let el: HTMLElement | null = holder; el && el !== column; el = el.parentElement)
      boxes.push(el);
    // a box around it lets it break anywhere, and none holds it to one line
    expect(boxes.some((el) => el.classList.contains('[overflow-wrap:anywhere]'))).toBe(true);
    expect(boxes.filter((el) => /nowrap/.test(el.className))).toEqual([]);
  });
  it('reads wide ELF addresses exactly and names kinds instead of raw decimals', () => {
    // 64 header + 56 program header + 8 unassigned + 16 loaded: the bytes the layout covers.
    const parts = elfParts({ ...cell, data: `0x${'00'.repeat(144)}` } as Cell);
    const load = parts.find((part) => part.id === 'elf:ph0')!;
    expect(load.label).toBe('program header 0 · LOAD');
    expect(load.value).toBe('RX · file [128..144) → 0x20000000000001 · memsz 32');
    expect(parts.find((part) => part.label === 'e_machine')!.value).toBe('RISC-V');
    expect(parts.find((part) => part.label === 'e_entry')!.value).toBe('0x20000000000001');
    // NOBITS sections have no file bytes, so they own none
    expect(parts.some((part) => part.label === '.bss')).toBe(false);
    expect(parts.find((part) => part.start === 120)).toMatchObject({
      label: 'alignment padding',
      end: 128,
    });
    expect(parts.find((part) => part.start === 128)).toMatchObject({
      label: 'padding in program segment 0',
      end: 144,
    });
    render(<CodeCellBoard cell={cell} />);
    expect(screen.getByTestId('code-built-with')).toHaveTextContent('rustc 1.99');
    expect(screen.getByTestId('code-built-with')).toHaveTextContent(
      'target rv64imac · entry 0x20000000000001 · no symbol table'
    );
    // lane C6's third fix round, L4: "no symbol table. Read from the binary's own .comment and
    // .riscv.attributes sections." is prose, the run's last item (`ProseFact`): it flows as the
    // sentence it is, no box that moves it whole to a line of its own
    const facts = [...screen.getByTestId('code-built-with').querySelectorAll('[data-fact]')];
    const last = facts[facts.length - 1];
    expect(last).toHaveAttribute('data-prose');
    expect(last.textContent).toBe(
      "no symbol table. Read from the binary's own .comment and .riscv.attributes sections."
    );
    expect(screen.queryByRole('table')).toBeNull();
  });

  // lane C6's third fix round, U11: the file's directive stands first, as a directive (an import
  // above it made the formatter write it as an expression, `('use client');`)
  it('opens with its directive', () => {
    const source = readFileSync(
      resolve(__dirname, '../../../components/cell/code-cell-board.tsx'),
      'utf8'
    );
    expect(source.split('\n')[0]).toBe("'use client';");
  });
  it('counts the live cells that name these bytes by each way, as current evidence', () => {
    render(
      <CodeCellBoard
        cell={{
          ...cell,
          cellOutputMolecule: {
            bytes: '0x',
            fields: [],
            lockScriptHash: `0x${'66'.repeat(32)}`,
            typeScriptHash: reference,
          },
        }}
      />
    );
    expect(screen.getByTestId('code-by-type-hash')).toHaveTextContent(
      '11 live cells name it this way'
    );
    expect(screen.getByTestId('code-by-data-hash')).toHaveTextContent(
      '0 live cells pin this exact binary'
    );
  });
  it('lists a reference that names neither the type hash nor these bytes on its own', () => {
    render(<CodeCellBoard cell={cell} />);
    expect(screen.getByRole('link', { name: `type · ${reference}` })).toHaveAttribute(
      'href',
      `/mainnet/script/${reference}?hashType=type`
    );
    expect(screen.getByText(fullText(/· 11 live cells/))).toBeInTheDocument();
    // lane P1, the ink and size roles: the reference's link and its count at 13 px (they were 12)
    expect(typeStepOf(screen.getByRole('link', { name: `type · ${reference}` }))).toBe('small');
  });
  // lane P1, the ink and size roles: an empty line is a sentence, the reading ink (it was quiet)
  it('says a binary with no Type ID version history in the reading ink', () => {
    render(
      <CodeCellBoard cell={{ ...cell, codeCell: { ...cell.codeCell!, typeIdVersions: [] } }} />
    );
    expect(inkOf(screen.getByText('No registered Type ID version history for this binary.'))).toBe(
      READING
    );
  });
  it('does not label non-ELF payloads as code cells', () => {
    const { container } = render(<CodeCellBoard cell={{ ...cell, elf: undefined } as Cell} />);
    expect(container).toBeEmptyDOMElement();
  });
  // Lane B (B1): the API serves a binary that does not parse as chain data, with the reason.
  it('says why an ELF does not parse and still shows how scripts name these bytes', () => {
    const reason = 'ELF machine 0 is not RISC-V';
    render(<CodeCellBoard cell={{ ...cell, elf: { status: 'unparsed', reason } } as Cell} />);
    expect(screen.getByTestId('code-elf-unparsed')).toHaveTextContent(
      `does not parse, so what built it is unknown: ${reason}`
    );
    expect(screen.getByTestId('code-by-data-hash')).toHaveTextContent(binaryB);
  });
  it('names an unreadable .riscv.attributes section instead of a target, the reason in its title', () => {
    // The .bit Time Info binary (0x3ba4c4b6…c905a5:0): LLD 11 concatenated 47 attribute sections.
    const reason =
      'RISC-V attribute vendor subsection truncated: at section byte 43 it declares 10817 bytes (length field 41 2a 00 00), 1974 remain';
    const elf = { ...cell.elf!, riscvAttributes: { status: 'unparsed', reason } };
    render(<CodeCellBoard cell={{ ...cell, elf } as Cell} />);
    expect(screen.getByTestId('code-built-with')).toHaveTextContent(
      'target unknown: .riscv.attributes does not parse · entry 0x20000000000001'
    );
    expect(screen.getByTestId('code-target-unread')).toHaveAttribute('title', reason);
  });
});

// Visual finish V11: the links' lock blue is a named ink (BOARD_INKS.cellLink), carried by a CSS
// variable that a class reads, so the global `a:hover` jade still wins over it (an inline colour
// would not); no bracket-hex class is left.
describe('CodeCellBoard inks (V11)', () => {
  // Re-pinned on purpose, and renamed (lane P1, the link-look gate's p-chain entries: a link states
  // its look and writes no ink by hand; it was 'draws its cell and script links in the lock blue
  // through --ink, never an inline colour'): each is a link inside its line, the line's ink and the
  // inline look's underline, no colour of its own.
  it('draws its cell and script links as links inside their lines, no ink of their own', () => {
    render(<CodeCellBoard cell={cell} />);
    const links = [
      screen.getByRole('link', { name: `type · ${reference}` }),
      screen.getByRole('link', { name: `${txB}:1` }),
    ];
    for (const link of links) {
      expect(link).toHaveClass('underline', 'decoration-[color:var(--c-ink-muted)]');
      expect(link.className).not.toMatch(/text-\[color|text-(text|jade|aqua)/);
      expect(link.style.getPropertyValue('--ink')).toBe('');
      expect(link.style.color).toBe('');
    }
    expect(screen.getByTestId('code-built-with')).toHaveClass('border-text-ghost');
  });
});
