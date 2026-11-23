import type { ItemKind, ItemProtocol } from '@/lib/api';
import { readDidDocument, splitHandle } from '@/lib/did-document';
import { identityNameParts } from '@/components/identity/identity-header';

/** The four identity item kinds, as the item read paths name them. */
export type IdentityItemKind = Extract<ItemKind, 'dotbit' | 'bit-cell' | 'did' | 'dotcell'>;

type IdentityItemProtocol = Exclude<ItemProtocol, { kind: 'spore' } | { kind: 'm-nft' }>;

/**
 * An identity's name as its page titles it (ID-C10, ID-D1): `.bit` / `.bit Cell` by the latest
 * version's decoded account, did:ckb by the first handle of its DID document (else the DID), `.cell`
 * by its name; `name` and the standard's `suffix` apart, `full` the two together. `title` is the
 * name the caller already has, used until the protocol read arrives (and always for `.cell`). The
 * one naming path for the identity page and the cell page's inventory line (lane U, U6).
 */
export function identityTitleParts(
  kind: IdentityItemKind,
  title: string,
  protocol: IdentityItemProtocol | undefined
): { name: string; suffix: string; full: string } {
  if (kind === 'did') {
    const last = protocol?.kind === 'did_ckb' ? protocol.versions.at(-1)!.decoded : undefined;
    // R1 (lane J): a document that cannot be read has no handle to title by; the DID stands.
    const handle =
      last?.documentUnreadable === null ? readDidDocument(last.document).handles[0] : undefined;
    if (handle) return { ...splitHandle(handle), full: handle };
    return { name: last?.did ?? title, suffix: '', full: last?.did ?? title };
  }
  let account = title;
  if (protocol?.kind === 'bit_cell') account = protocol.versions.at(-1)!.decoded.account;
  else if (protocol?.kind === 'dotbit') {
    // R3 (lane J): a version whose witness cannot be read states no account name; the title the
    // caller has (the account's own) stands.
    const last = protocol.versions.at(-1)!.decoded;
    if (last.witnessUnreadable === null) account = last.account;
  }
  const parts = identityNameParts(account, kind === 'dotcell' ? '.cell' : '.bit');
  return { ...parts, full: account };
}
