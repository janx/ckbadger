import { fullText } from '@/__tests__/utils/full-text';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { MnftRenderer, MnftTokenIdentity } from '@/components/asset/mnft-detail';

const id = '0x' + 'ab'.repeat(20) + '00000014' + '00000063';

describe('m-NFT identity evidence', () => {
  it('maps issuer, class and token index bytes and names the extension bytes no field describes', () => {
    const { container } = render(<MnftTokenIdentity id={id + 'ff'} />);
    expect(
      screen.getByText(fullText('29 bytes · 3 described fields · 1 byte no field describes'))
    ).toBeInTheDocument();
    expect(
      [...container.querySelectorAll('[data-segment]')].map((s) => s.getAttribute('data-target'))
    ).toEqual(['field-0', 'field-1', 'field-2', 'gap:28-29']);
    // F2 objects (OB-M11): each index field carries its decoded value.
    fireEvent.focus(
      screen.getByRole('button', { name: /^Token index · big-endian = 99 · \[24\.\.28\)/ })
    );
    const detail = screen.getByRole('complementary', { name: 'm-NFT token ID field detail' });
    expect(detail).toHaveAttribute('data-detail', 'field-2');
    expect(within(detail).getByText(fullText('[24..28) · 4 B'))).toBeInTheDocument();
    expect(
      within(detail).getByText('Which token of the class, a big-endian number. 4 bytes.')
    ).toBeInTheDocument();
    expect(within(detail).getByText('00000063')).toBeInTheDocument();
  });
  it('rejects malformed and undersized identity bytes', () => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      expect(() => render(<MnftTokenIdentity id="0x123" />)).toThrow('byte-aligned');
      expect(() => render(<MnftTokenIdentity id="0x1234" />)).toThrow('at least 28 bytes');
    } finally {
      log.mockRestore();
    }
  });
});

describe('m-NFT class renderer', () => {
  // Re-pinned on purpose (polish 2026-11-26, 4.6, ruling 5): the class's file is on the plate that
  // says where it is and loads it on the reader's click; the address itself is the link (it was a
  // separate "Open the file ↗" under the address, both centred in a box in the body).
  it('says where a web file is, the address its link, and embeds nothing before the click', () => {
    const renderer = 'https://example.com/class.png';
    const { container } = render(<MnftRenderer renderer={renderer} subject="Class #1" />);
    expect(screen.getByRole('link', { name: `${renderer} ↗` })).toHaveAttribute('href', renderer);
    expect(container.querySelector('figcaption')).toHaveTextContent(
      'Its image is not on CKB: it is a file on a web server, https://example.com/class.png ↗. One file for the whole class: if that server goes away, the picture goes with it; the token stays on CKB.'
    );
    expect(container.querySelector('img, iframe, object, embed')).toBeNull();
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(container.querySelector('img')).toHaveAttribute('src', renderer);
  });
  it.each(['btcfs://inscription/abc', 'javascript:alert(1)'])(
    'says %s where it is, as text: no link, no control',
    (renderer) => {
      const { container } = render(<MnftRenderer renderer={renderer} subject="Class #1" />);
      expect(screen.getByText(renderer)).toBeInTheDocument();
      expect(screen.queryByRole('link')).not.toBeInTheDocument();
      expect(screen.queryByRole('button')).not.toBeInTheDocument();
      expect(container.querySelector('img, iframe, object, embed')).toBeNull();
    }
  );
  it('states when a class has no renderer', () => {
    render(<MnftRenderer renderer={null} subject="Class #1" />);
    expect(screen.getByText('No class renderer recorded.')).toBeInTheDocument();
  });
});
