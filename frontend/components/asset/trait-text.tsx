import { Fragment, type ReactNode } from 'react';
import { NoBreak } from '@/components/ui/no-break';
import { Facts, Separator, closable, closedBy } from '@/components/ui/units';
import { traitTextParts } from '@/lib/dob-genes';

/**
 * The one rendering point for trait text: a trait value, or a sentence built from trait values,
 * printed where a page prints it, every shortened id inside it one unit (NoBreak) and the text
 * around it as it is, free to wrap between its words, and third-party text to break anywhere where
 * its element says so (B3 round 2: "inscription 020172…cb69i0" broke after its ellipsis on a phone).
 * Nothing is added to the text: a copied value is the plain text. `__tests__/lib/trait-values.test.tsx`
 * refuses trait text printed anywhere else.
 */
export function TraitText({ text, close }: { text: string; close?: ReactNode }) {
  const draw = (words: string) =>
    traitTextParts(words).map((part, i) =>
      part.unit ? <NoBreak key={i}>{part.text}</NoBreak> : part.text
    );
  // a text of facts joined by " · " ("SVG image · 3,164 characters", traits listed) is a run of
  // its items, each whole where it fits, the dot closing it (lane C6's fix round: drawn raw, a
  // line could break before the dot); each item's words drawn as above, every character kept
  const parts = text.split(' · ');
  // a run's closing mark: inside the last item, held to its last characters (lane C6's second fix
  // round, T2)
  if (parts.length === 1)
    return <>{close === undefined ? draw(text) : closedBy(draw(text), close, true)}</>;
  // an empty part between two dots keeps its dot with the part before it (lane C6's second fix
  // round, T10, as a string's empty fact, T4): no box opens with the mark
  const items: { words: string; mark: string }[] = [];
  parts.forEach((words, i) => {
    if (i > 0 && i < parts.length - 1 && words.trim() === '' && items.length > 0)
      items[items.length - 1].mark += ` ${words} ·`;
    else items.push({ words, mark: '·' });
  });
  return (
    <Facts close={close}>
      {items.map(({ words }, i) => (
        <Fragment key={i}>
          {i > 0 && <Separator mark={items[i - 1].mark} />}
          <span>{draw(words)}</span>
        </Fragment>
      ))}
    </Facts>
  );
}

// a closing mark after it goes inside its last box (`close`; lane C6's second fix round, T2)
closable(TraitText);
