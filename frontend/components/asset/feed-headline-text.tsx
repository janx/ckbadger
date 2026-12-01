import { Fragment } from 'react';
import { Facts, Separator } from '@/components/ui/units';
import type { ItemFeedHeadline } from '@/lib/feed-headlines';

/** A feed headline as the boards set it: words, then any unworded protocol action raw in mono. */
export function FeedHeadlineText({ headline }: { headline: ItemFeedHeadline }) {
  // a separated run: the words, then each raw action, each a whole item (lane C6's fix round)
  return (
    <Facts>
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
