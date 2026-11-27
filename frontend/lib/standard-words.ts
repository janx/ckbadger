/**
 * An asset standard's name in words, from its wire value (`xudt`, `dotbit`, `bit_cell` …): the one
 * table every page and the agent renderer write a standard by. Moved here from
 * components/activity-event-row.tsx (READ-O O5) so lib/ai/markdown-renderer.ts, which may import no
 * page module, writes an identity as the pages do.
 */
export function formatStandard(standard: string): string {
  if (standard === 'xudt') return 'xUDT';
  if (standard === 'xudt_compatible') return 'xUDT-compatible';
  if (standard === 'sudt') return 'sUDT';
  if (standard === 'spore') return 'Spore';
  if (standard === 'm-nft') return 'm-NFT'; // F2 objects (IV-11): the protocol's own spelling
  if (standard === 'dotbit') return '.bit';
  if (standard === 'bit_cell') return '.bit Cell';
  if (standard === 'dotcell') return '.cell';
  if (standard === 'did_ckb') return 'did:ckb';
  return standard.charAt(0).toUpperCase() + standard.slice(1);
}
