import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { describe, expect, it } from 'vitest';
import {
  deploymentReading,
  markName,
  ScriptDeploymentTimeline,
} from '@/components/hardforks/script-deployment-timeline';
import { roomFor, roomOf } from '@/__tests__/utils/readout-room';
import { readingShape, unitText } from '@/components/ui/units';
import { formatUtc8Date } from '@/lib/utils';
import type { HardforkTypeIdBinding } from '@/lib/api';
import producer from '@/__tests__/fixtures/network-api-producer/hardforks-deployments.json';

describe('ScriptDeploymentTimeline', () => {
  it('orders actual code-cell marks and updates evidence on keyboard focus', () => {
    render(<ScriptDeploymentTimeline deployments={[...producer.scriptDeployments].reverse()} />);

    const timeline = screen.getByRole('list', { name: 'Known script-version deployment timeline' });
    const marks = within(timeline).getAllByRole('button');
    expect(marks[0]).toHaveAccessibleName(/Known Lock v2.*block #10/i);
    expect(marks[1]).toHaveAccessibleName(/Known Lock v3.*block #10/i);
    fireEvent.focus(marks[1]);
    const evidence = screen.getByRole('complementary', {
      name: 'Selected script deployment evidence',
    });
    expect(within(evidence).getByRole('link', { name: 'Block #10' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/10'
    );
    expect(
      within(evidence).getByRole('link', { name: 'Code cell 0x44444444…444444:0' })
    ).toHaveAttribute(
      'href',
      '/mainnet/cell/0x4444444444444444444444444444444444444444444444444444444444444444-0'
    );
    expect(
      within(evidence).getByText(/not proof that a script instance used a particular VM/i)
    ).toBeInTheDocument();
  });

  // lane C6's second fix round, L2 (the lead's error in the first fix brief, "no readout's box grows
  // after paint"): this readout's room at rest is main's, its idle line's alone, so a phone shows no
  // hole under one line of words (29 → 184.5 px); a tap may grow it, and the choice goes to the owner
  it('keeps its idle line’s room alone at rest, as main does (L2)', () => {
    const deployments = [...producer.scriptDeployments].reverse();
    render(<ScriptDeploymentTimeline deployments={deployments} />);
    const room = roomOf(screen.getByRole('status', { name: 'Script version readout' }));
    expect(room).toEqual(
      roomFor(['a dot reads its script version, its code cell and its block (keyboard: focus it)'])
    );
  });

  // lane C6's third fix round, L3 (the lead's measure at 390): the reading of a dot bound to a Type ID
  // the registry does not name for its script. The helper guessed a label and its value in it and
  // held "ID 0x5ddb4007…1d0eea, one the registry does not name for … Lock ·" whole, from the word
  // before the hash to the item's end: the line broke "bound to Type / ID 0x5ddb…", where main
  // breaks after the hash. A string's facts carry no hold the helper guesses (a hold is what a call
  // site gives, `labelled`): its words break as words do where the item is wider than its line.
  it('reads a Type ID binding with no hold the helper guessed (L3)', () => {
    const selected = producer.scriptDeployments[0];
    const binding: HardforkTypeIdBinding = {
      typeIdHash: `0x5ddb4007${'0'.repeat(50)}1d0eea`,
      blockNumber: 7_000_000,
      timestampMs: Date.UTC(2022, 5, 21, 4),
      epochNumber: 5_000,
      txHash: `0x${'5'.repeat(64)}`,
      txIndex: 1,
      outputIndex: 0,
      registeredForFamily: false,
    };
    const { container } = render(<p>{unitText(deploymentReading(selected, binding))}</p>);
    expect(container.textContent).toContain('bound to Type ID 0x5ddb4007…1d0eea, one the registry');
    expect(container.querySelector('[data-fact-hold]')).toBeNull();
  });

  // Board 17 (the owner: "建议开一条小线"): where the script family's name and the version's name
  // print alike, the reading wrote the name twice ("Godwoken ETH Account Lock · Godwoken ETH Account
  // Lock · version …"; on mainnet every version's words are its family's, lane I6B). The name is
  // compared as each is printed (`markName` prints both as given): alike, it is written once; two
  // names that differ are both written, as before, to the character.
  it('writes a name once where the family’s and the version’s print alike (board 17)', () => {
    const [v2] = producer.scriptDeployments;
    const name = 'Godwoken ETH Account Lock';
    const alike = { ...v2, versionName: name, familyName: name };
    expect(markName(alike, 'row')).toBe(`${name} · version 0x33333333…333333`);
    expect(deploymentReading(alike, null)).toBe(
      `${name} · version 0x33333333…333333 · deployed ${formatUtc8Date(v2.timestampMs)}`
    );
    // two names that print differently stay two, the reading unchanged
    expect(markName(v2, 'row')).toBe('Known Lock v2 · Known Lock · version 0x33333333…333333');
    expect(deploymentReading(v2, null)).toBe(
      `Known Lock v2 · Known Lock · version 0x33333333…333333 · deployed ${formatUtc8Date(v2.timestampMs)}`
    );
    // alike as printed, not alike after a trim or a case fold: names that differ by a space or a
    // letter's case print differently, so both are written
    const spaced = { ...v2, versionName: `${name} `, familyName: name };
    expect(markName(spaced, 'row')).toBe(`${name}  · ${name} · version 0x33333333…333333`);
  });

  it('shows an explicit empty state when no named deployments exist', () => {
    render(<ScriptDeploymentTimeline deployments={[]} />);
    expect(screen.getByText(/No named script-version code-cell deployments/)).toBeInTheDocument();
  });
});
