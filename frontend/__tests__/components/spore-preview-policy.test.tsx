import { render } from '@/__tests__/utils/test-utils';
import { SporePreview } from '@/components/object/spore-preview';

// Re-pinned on purpose by the second fix round (READ-M2 M2-2): an on-chain SVG is drawn as an
// image, not as a document. The first fix round (READ-M M5) gave its sandboxed frame the API's
// policy, which stops what the SVG loads but not a click on an <a href> in it navigating the frame
// to another site inside the explorer's page, nor a hint opening a connection. An <img> of a data:
// address has no links, runs nothing and loads nothing: the frame and its policy are gone.
describe('an on-chain SVG', () => {
  const markup =
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><a href="https://host.example/x"><rect width="10" height="10"/></a><style>@import url(//h.example/s.css);</style><image href="//h.example/p.png"/></svg>';
  it.each(['default', 'onchain'] as const)(
    'is an image of a data: address holding its bytes, in no frame (%s)',
    (physicality) => {
      const { container } = render(
        <SporePreview preview={{ type: 'svg', markup, within: false }} physicality={physicality} />
      );
      expect(container.querySelector('iframe')).toBeNull();
      const img = container.querySelector('img')!;
      const src = img.getAttribute('src')!;
      expect(src).toMatch(/^data:image\/svg\+xml;base64,/);
      const drawn = new TextDecoder().decode(
        Uint8Array.from(atob(src.slice(src.indexOf(',') + 1)), (c) => c.charCodeAt(0))
      );
      expect(drawn).toBe(markup);
      expect(img).toHaveAttribute('alt', 'Spore SVG preview');
    }
  );
});
