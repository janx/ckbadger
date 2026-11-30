import { Fragment, type ReactNode } from 'react';
import { Facts, Separator, closable } from '@/components/ui/units';
import type { ItemFeedHeadline } from '@/lib/feed-headlines';

/** A feed headline as the boards set it: words, then any unworded protocol action raw in mono. */
export function FeedHeadlineText({
  headline,
  close,
}: {
  headline: ItemFeedHeadline;
  /** A run's closing mark, inside the headline's last item (lane C6's second fix round, T2). */
  close?: ReactNode;
}) {
  // a separated run: the words, then each raw action, each a whole item (lane C6's fix round)
  return (
    <Facts close={close}>
      {headline.text}
      {headline.raw?.map((raw) => (
        <Fragment key={raw}>
          <Separator />
          <code data-raw-action className="text-small font-mono font-normal">
            {raw}
          </code>
        </Fragment>
      ))}
    </Facts>
  );
}

// a closing mark after it goes inside its last box (`close`; lane C6's second fix round, T2)
closable(FeedHeadlineText);
