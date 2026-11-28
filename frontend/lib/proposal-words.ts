/**
 * The one writer of the words that say which other block's proposal a transaction was committed
 * on (closing P1-2; lane Q): the proposal row of a block page, the pipeline's proposal tooltip and
 * the block's Markdown view write them from these parts, each in its own way of writing a height.
 *
 * The block is named as a block, "on block #M’s own proposal": an uncle is the sibling of the
 * main-chain block of its own number, which usually proposed the same transactions, so on a row
 * headed "uncle #N" the number that follows is N again, and "on #N’s own proposal" read as the
 * uncle's, the opposite of what it says (the lead's finding, lane Q's second fix round).
 *
 * A `{ block }` part is a main-chain block (a page may link it); an `{ uncle }` part is an uncle's
 * own number, which no block page is the page of.
 */
export type CommittedOnPart = string | { block: number } | { uncle: number };

export function committedOnParts(on: { block: number; uncle: number | null }): CommittedOnPart[] {
  return on.uncle === null
    ? ['on block ', { block: on.block }, '’s own proposal']
    : ['on block ', { block: on.block }, '’s proposal, carried by its uncle ', { uncle: on.uncle }];
}

/** The parts as text, each height written by `height` (a page's `#21,120,340`, Markdown's raw). */
export function committedOnText(
  on: { block: number; uncle: number | null },
  height: (n: number) => string
): string {
  return committedOnParts(on)
    .map((p) => (typeof p === 'string' ? p : height('block' in p ? p.block : p.uncle)))
    .join('');
}
