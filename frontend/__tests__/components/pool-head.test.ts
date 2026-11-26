// Polish 2026-11-26, lane C (finding 3.1, A10): on the home pipeline's head line each pool total
// stands at its own name. The totals stood at their wells' right edges, 40 px from their names and
// 4 px (the arrowheads) from the next name: "mempool 3 ▸▸ proposed 2 ▸▸▸▸ …4697" read "3 proposed"
// and "2 → …4697". Asserted on the geometry, not on pixels: the names and totals are set at the
// meta step, 0.6 em a glyph.
import { describe, expect, it } from 'vitest';
import { poolHeadAt } from '@/components/pipeline/pool-zone';
import { G } from '@/lib/pipeline/layout';
import { fontPx, textPx } from '@/lib/type-metrics';

const width = (text: string) => textPx(text.length, fontPx('meta'));

describe('poolHeadAt', () => {
  // the widest total each well holds inside its edges, and the next name on the head line: the
  // proposed well's name, and NEXT's number ("…4697") from its plate's padding
  const wells = [
    {
      title: 'mempool',
      x: G.mempoolX,
      widest: '99,999',
      nextName: poolHeadAt(G.proposedX, 'proposed').nameX,
    },
    { title: 'proposed', x: G.proposedX, widest: '9,999', nextName: G.nextX + G.padX },
  ];

  it.each(wells)('sets the $title total nearer its own name than the next name', (w) => {
    const head = poolHeadAt(w.x, w.title);
    expect(head.nameX).toBe(w.x + G.poolHeadPad);
    const nameEnd = head.nameX + width(w.title);
    for (const total of ['0', '3', '1,234', w.widest]) {
      const toOwn = head.countX - nameEnd;
      const toNext = w.nextName - (head.countX + width(total));
      expect(toOwn, total).toBe(G.headGap);
      expect(toOwn, total).toBeLessThan(toNext);
    }
  });

  it.each(wells)('holds the $title name and its widest total inside the well', (w) => {
    const head = poolHeadAt(w.x, w.title);
    // the well's 1 px edge on its outer pixels: the words end on its inner side, or on that edge
    expect(head.countX + width(w.widest)).toBeLessThanOrEqual(w.x + G.cardW);
    // and short of the first arrowhead after the well (3 px past its edge)
    expect(head.countX + width(w.widest)).toBeLessThan(w.x + G.cardW + 3);
  });
});
