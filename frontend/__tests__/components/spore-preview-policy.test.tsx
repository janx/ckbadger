import { render } from '@/__tests__/utils/test-utils';
import { SporePreview } from '@/components/object/spore-preview';

// Fix round (READ-M M5): the page itself fetches nothing off-chain, also not through an on-chain
// SVG. The SVG is drawn in a sandboxed frame, which stops script, not requests: its document opens
// with the policy the API's own render route sends, so an <image> address with no scheme, one
// written with a character reference, and a CSS @import ask nothing of any host.
const POLICY = "default-src 'none'; style-src 'unsafe-inline'; img-src data:";

describe('an on-chain SVG’s frame', () => {
  it('opens its document with the render route’s policy, before anything else it holds', () => {
    const markup =
      '<svg xmlns="http://www.w3.org/2000/svg"><style>@import url(//h.example/s.css);</style><image href="//h.example/p.png"/><image href="&#104;ttps://h.example/q.png"/></svg>';
    const { container } = render(
      <SporePreview preview={{ type: 'svg', markup }} physicality="default" />
    );
    const frame = container.querySelector('iframe')!;
    expect(frame).toHaveAttribute('sandbox', '');
    const doc = new DOMParser().parseFromString(frame.getAttribute('srcdoc')!, 'text/html');
    const first = doc.head.firstElementChild!;
    expect(first.tagName).toBe('META');
    expect(first.getAttribute('http-equiv')).toBe('Content-Security-Policy');
    expect(first.getAttribute('content')).toBe(POLICY);
    // the SVG still stands in the body as written
    expect(doc.body.querySelector('svg')).not.toBeNull();
  });
});
