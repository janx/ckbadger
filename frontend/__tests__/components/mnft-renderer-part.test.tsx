// Lane M, fourth fix round (READ-M4 M4-6): the renderer's sentence is a part that fails in its
// place. Where `Intl.Segmenter` is absent (Firefox before 125), the one cut of a label throws, as
// every measure of text that is not ours does site-wide (lib/type-metrics.ts); this sentence says
// so in its place, never the head's media column.
import { render, screen } from '@/__tests__/utils/test-utils';

vi.mock('@/lib/shorten', async (original) => ({
  ...(await original<typeof import('@/lib/shorten')>()),
  clipLabel: () => {
    throw new Error(
      'type-metrics: this browser has no Intl.Segmenter, so text that is not ours cannot be cut into the graphemes it is measured by'
    );
  },
}));

it('says the renderer cannot be drawn in its place when its type cannot be cut', async () => {
  const { MnftRenderer } = await import('@/components/asset/mnft-detail');
  render(<MnftRenderer renderer="data:image/png;base64,AAAA" subject="Class #1" />);
  expect(screen.getByRole('alert')).toHaveTextContent(
    /^Could not draw the class’s renderer \(its data: address\): .*no Intl\.Segmenter/
  );
});
