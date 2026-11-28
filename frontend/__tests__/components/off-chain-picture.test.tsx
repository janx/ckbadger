import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { act, fireEvent, render, screen, waitFor } from '@/__tests__/utils/test-utils';
import { OffChainPicture } from '@/components/asset/off-chain-picture';
import { PICTURE_COMPOSED_CHARS, REQUEST_LIMIT_MS } from '@/lib/object-picture';
import { MnftRenderer } from '@/components/asset/mnft-detail';
import { bytes, envelope, transaction } from '@/__tests__/utils/bitcoin-tx';
import type { ObjectPicture } from '@/lib/object-picture';

const MnftRendererPlate = ({ renderer }: { renderer: string }) => (
  <MnftRenderer renderer={renderer} subject="Class #1" />
);

// Ruling 5 (2026-11-26), the owner's words: the page itself still fetches nothing off-chain; the
// reader clicks once, the image loads in the page; the choice is not remembered.
const JPEG = bytes([0xff, 0xd8, 0xff, 0xe0], new Array(64).fill(3));
const PNG = bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], new Array(64).fill(4));
const one = transaction([envelope('application/octet-stream', JPEG)]);
const two = transaction([envelope('image/png', PNG), envelope('image/jpeg', JPEG)]);
const inscription: ObjectPicture = {
  kind: 'inscription',
  inscription: { txid: one.txid, index: 0 },
};

let made: Blob[] = [];
beforeEach(() => {
  made = [];
  // jsdom draws no blob: URLs; the plate's own reads are what is under test
  Object.defineProperty(URL, 'createObjectURL', {
    configurable: true,
    value: (blob: Blob) => {
      made.push(blob);
      return `blob:test/${made.length}`;
    },
  });
  Object.defineProperty(URL, 'revokeObjectURL', { configurable: true, value: vi.fn() });
});
afterEach(() => vi.restoreAllMocks());

const answer = (raw: Record<string, string>) =>
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) => {
    const txid = String(url).match(/tx\/([0-9a-f]{64})\/hex$/)?.[1];
    return txid && raw[txid]
      ? new Response(raw[txid], { status: 200 })
      : new Response('', { status: 404 });
  });

/**
 * What the plate says of its host now: the one sentence of its state cell seen and heard (eighth
 * round, READ-M7 M7-2: every sentence a state can say stands in the cell, the others out of sight,
 * so a test reads the said one, not the caption's text).
 */
const saidOf = (c: HTMLElement) =>
  [...c.querySelector('[data-state-sentence]')!.children]
    .filter((s) => !s.hasAttribute('aria-hidden'))
    .map((s) => s.textContent)
    .join('');

describe('the plate of a picture that is not on CKB', () => {
  it('says where it is and fetches nothing, no image, before the click', () => {
    const fetchSpy = answer({ [one.txid]: one.raw });
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(container.querySelector('img')).toBeNull();
    // nothing that loads by itself: no image element, no background image, no preload link
    expect(container.innerHTML).not.toMatch(/background-image|rel="preload"|rel="prefetch"/);
    const caption = container.querySelector('figcaption')!;
    expect(caption).toHaveTextContent(/^Its image is not on CKB: it is a Bitcoin inscription,/);
    const link = screen.getByRole('link', { name: /^Bitcoin tx .* · inscription i0 ↗$/ });
    expect(link).toHaveAttribute('href', `https://mempool.space/tx/${one.txid}`);
    // the words stand at the plate's left edge (4.6: the only centred text on the page)
    expect(caption.closest('[class*="text-center"]')).toBeNull();
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeInTheDocument();
    expect(caption).toHaveTextContent(/mempool\.space/);
    // fix round (READ-M M1): the page says what it knows: the host's copy, which it cannot check
    // re-pinned on purpose (eighth round, READ-M7 M7-2): the said sentence, not the caption's text
    expect(saidOf(container)).toBe(
      'A click reads it from mempool.space, as that host sends it: CKB names the Bitcoin transaction, and this page cannot check the picture against Bitcoin.'
    );
    expect(caption.textContent).not.toMatch(/checked|verified|from Bitcoin/i);
  });

  it('loads it in place on the click: one read of the transaction, no referrer, no credentials', async () => {
    const fetchSpy = answer({ [one.txid]: one.raw });
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    const frame = container.querySelector('[data-picture-frame]')!;
    // re-pinned on purpose (sixth round, closing C1): square from md up before a picture, short on
    // a phone (the well's size test below)
    expect(frame).toHaveClass('md:aspect-square');
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const img = await screen.findByRole('img', {
      name: 'Object #1: its image, as mempool.space sent it',
    });
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(fetchSpy.mock.calls[0][1]).toMatchObject({
      referrerPolicy: 'no-referrer',
      credentials: 'omit',
      cache: 'no-store',
    });
    expect(img).toHaveAttribute('src', 'blob:test/1');
    expect(img).toHaveAttribute('referrerpolicy', 'no-referrer');
    expect(made[0].type).toBe('image/jpeg');
    // in the same box: the plate holds its size before and after
    expect(frame).toContainElement(img);
    expect(frame).toHaveClass('aspect-square');
    expect(screen.queryByRole('button', { name: 'Load the image' })).toBeNull();
  });

  it('says so in the plate when it does not load, and offers the click again', async () => {
    answer({});
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('The image did not load: mempool.space answered 404.');
    expect(alert.closest('[data-picture-frame]')).not.toBeNull();
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeInTheDocument();
    expect(screen.queryByRole('img')).toBeNull();
  });

  it('remembers nothing: no storage, no cookie, and a new page is unloaded again', async () => {
    const fetchSpy = answer({ [one.txid]: one.raw });
    const setItem = vi.spyOn(Storage.prototype, 'setItem');
    const cookie = document.cookie;
    const first = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('img');
    first.unmount();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:test/1');
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    expect(screen.queryByRole('img')).toBeNull();
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeInTheDocument();
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(setItem).not.toHaveBeenCalled();
    expect(document.cookie).toBe(cookie);
  });

  // re-pinned on purpose (second fix round, READ-M2 M2-5): the two layers of one transaction are one
  // read of it (it was two GETs of the same transaction); and the title says "read", not "checked"
  // (M2-6)
  it('draws a DOB/1 picture over its layers, each read once, written into the SVG', async () => {
    const fetchSpy = answer({ [two.txid]: two.raw });
    const markup = `<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><image href='btcfs://${two.txid}i0'/><image href='btcfs://${two.txid}i1'/></svg>`;
    render(
      <OffChainPicture
        picture={{
          kind: 'layered',
          undrawnParts: 0,
          markup,
          layers: [
            { txid: two.txid, index: 0 },
            { txid: two.txid, index: 1 },
          ],
        }}
        subject="Object #2"
      />
    );
    expect(screen.getByRole('figure')).toHaveTextContent(
      'its decoder draws it from 2 Bitcoin inscriptions'
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const img = await screen.findByRole('img');
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    // re-pinned on purpose (fix round, READ-M M6): the SVG is drawn from a data: address, never a
    // blob: URL of this site
    expect(made).toHaveLength(0);
    const src = img.getAttribute('src')!;
    expect(src).toMatch(/^data:image\/svg\+xml;base64,/);
    const svg = new TextDecoder().decode(
      Uint8Array.from(atob(src.slice(src.indexOf(',') + 1)), (c) => c.charCodeAt(0))
    );
    expect(svg).not.toContain('btcfs://');
    // the layers written into the parsed document, serialized (third fix round, READ-M3 M3-4)
    expect(svg).toContain(`href="data:image/png;base64,`);
    expect(svg).toContain(`href="data:image/jpeg;base64,`);
  });

  it('loads a file on a web server as an <img> made on the click, with no referrer', () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch');
    const { container } = render(
      <OffChainPicture
        picture={{
          kind: 'web',
          url: 'https://r.nervina.cn/meta_santa.png',
          host: 'r.nervina.cn',
        }}
        subject="Santa #1"
        note="One file for the whole class."
      />
    );
    expect(container.querySelector('img')).toBeNull();
    const caption = container.querySelector('figcaption')!;
    expect(caption).toHaveTextContent(/^Its image is not on CKB: it is a file on a web server,/);
    // the address itself is the link (4.6)
    expect(
      screen.getByRole('link', { name: 'https://r.nervina.cn/meta_santa.png ↗' })
    ).toHaveAttribute('href', 'https://r.nervina.cn/meta_santa.png');
    expect(caption).toHaveTextContent('One file for the whole class.');
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const img = container.querySelector('img')!;
    expect(img).toHaveAttribute('src', 'https://r.nervina.cn/meta_santa.png');
    expect(img).toHaveAttribute('referrerpolicy', 'no-referrer');
    act(() => {
      fireEvent.error(img);
    });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The image did not load: no image came from r.nervina.cn.'
    );
    expect(container.querySelector('img')).toBeNull();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it('says where a picture it names no way to load is, with no control and no empty frame', () => {
    const { container } = render(
      <OffChainPicture picture={{ kind: 'elsewhere', uri: 'ipfs://QmafNETq4k' }} subject="X" />
    );
    expect(container.querySelector('figcaption')).toHaveTextContent(
      'Its image is not on CKB: it is a file on IPFS, ipfs://QmafNETq4k.'
    );
    expect(screen.queryByRole('button')).toBeNull();
    expect(container.querySelector('[data-picture-frame]')).toBeNull();
  });

  it('loads no testnet inscription: its Bitcoin network is not established', () => {
    const { container } = render(
      <MemoryRouter initialEntries={['/testnet/objects/x']}>
        <Routes>
          <Route
            path="/:network/*"
            element={<OffChainPicture picture={inscription} subject="X" />}
          />
        </Routes>
      </MemoryRouter>
    );
    expect(screen.queryByRole('button')).toBeNull();
    expect(container.querySelector('[data-picture-frame]')).toBeNull();
    expect(screen.queryByRole('link', { name: /Bitcoin tx/ })).toBeNull();
    expect(screen.getByRole('figure')).toHaveTextContent(
      'The Bitcoin network of testnet inscriptions is not established, so it is not loaded here.'
    );
  });
});

// Fix round (READ-M M3): a plate draws whatever address chain text names; none crashes it.
describe('the plate with addresses anyone can mint', () => {
  it('draws an upper-case scheme as its parsed address, and an unparsable one as text', () => {
    render(<MnftRendererPlate renderer="HTTPS://Example.com/x.png" />);
    expect(screen.getByRole('link', { name: 'https://example.com/x.png ↗' })).toHaveAttribute(
      'href',
      'https://example.com/x.png'
    );
  });
  it.each(['http://', 'https://example.com:99999/x.png'])('says %s as text', (renderer) => {
    render(<MnftRendererPlate renderer={renderer} />);
    expect(screen.getByText(renderer)).toBeInTheDocument();
    expect(screen.queryByRole('link')).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
  });
});

// Fix round (READ-M M6): an SVG another host sent is drawn by the <img> as a data: address, never
// as a blob: URL of this site (a blob: URL opened in a tab by the browser's own menu is a document
// of this origin, and its script runs); a raster file may stay a blob, revoked with the plate.
describe('the plate’s address for what it draws', () => {
  it('draws an SVG as a data: address and makes no blob of it', async () => {
    const svg = transaction([
      envelope(
        'image/svg+xml',
        bytes('<svg xmlns="http://www.w3.org/2000/svg"><script>x</script></svg>')
      ),
    ]);
    answer({ [svg.txid]: svg.raw });
    render(
      <OffChainPicture
        picture={{ kind: 'inscription', inscription: { txid: svg.txid, index: 0 } }}
        subject="Object #3"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const img = await screen.findByRole('img');
    expect(img.getAttribute('src')).toMatch(/^data:image\/svg\+xml;base64,/);
    expect(made).toHaveLength(0);
  });
});

// Fix round (READ-M M7): a click always ends: a read with no answer, or an image that never comes,
// fails at the time limit, saying so, and the click is offered again.
describe('a click that gets no answer', () => {
  afterEach(() => vi.useRealTimers());
  it('stops the read at the time limit, says so, and offers the click again', async () => {
    vi.useFakeTimers();
    let signal: AbortSignal | undefined;
    vi.spyOn(globalThis, 'fetch').mockImplementation(
      (_url, init) =>
        new Promise((_done, fail) => {
          signal = init?.signal ?? undefined;
          signal?.addEventListener('abort', () => fail(new DOMException('aborted', 'AbortError')));
        })
    );
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(REQUEST_LIMIT_MS);
    });
    expect(signal?.aborted).toBe(true);
    expect(screen.getByRole('alert')).toHaveTextContent(
      // re-pinned on purpose (READ-M2 M2-5): the limit is the request's, 20 s
      'The image did not load: mempool.space did not answer within 20 seconds.'
    );
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeEnabled();
  });

  it('gives up an image a web server never sends at the time limit', async () => {
    vi.useFakeTimers();
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'web', url: 'https://r.nervina.cn/a.png', host: 'r.nervina.cn' }}
        subject="Santa #1"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(container.querySelector('img')).not.toBeNull();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(REQUEST_LIMIT_MS);
    });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The image did not load: no image came from r.nervina.cn within 20 seconds.'
    );
    expect(container.querySelector('img')).toBeNull();
  });
});

// Fix round (READ-M M13): one control through the read: the button stays (disabled, saying the
// load), the status is announced in a region that is there before it changes, and the picture
// takes the focus the button had once it is drawn.
describe('the plate’s one control', () => {
  it('keeps one button through the read, announces it, and focuses the picture after', async () => {
    answer({ [one.txid]: one.raw });
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    const status = screen.getByRole('status');
    expect(status).toHaveTextContent('');
    const button = screen.getByRole('button', { name: 'Load the image' });
    button.focus();
    fireEvent.click(button);
    expect(screen.getByRole('button')).toBe(button);
    expect(button).toBeDisabled();
    expect(button).toHaveTextContent('Loading from mempool.space…');
    expect(screen.getByRole('status')).toBe(status);
    expect(status).toHaveTextContent('Loading the image from mempool.space…');
    await screen.findByRole('img');
    expect(status).toHaveTextContent('The image loaded.');
    // the focus moves in an effect after the image is drawn: waited for, not assumed (the whole
    // suite under load drew the image before the effect ran)
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('figure')));
  });
});

// Fix round (READ-M M14): the plate's state is its picture's: another picture is a new plate (a
// loaded image never stands under a caption naming another); an object URL is revoked before it
// is replaced; several layers of one transaction are of "the Bitcoin transaction", of several
// transactions "the Bitcoin transactions".
describe('the plate and its picture', () => {
  it('starts anew when its picture changes, revoking what it drew', async () => {
    answer({ [one.txid]: one.raw, [two.txid]: two.raw });
    const { rerender } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('img');
    rerender(
      <OffChainPicture
        picture={{ kind: 'inscription', inscription: { txid: two.txid, index: 1 } }}
        subject="Object #1"
      />
    );
    expect(screen.queryByRole('img')).toBeNull();
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeInTheDocument();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:test/1');
  });

  // re-pinned on purpose (third fix round, READ-M3 M3-6 d): a file this browser could not draw is
  // offered no second click (the files are kept, so it drew the same and failed the same); the
  // object URL it made is revoked, and no other is made
  it('revokes the object URL it made, and makes no other for a file it could not draw', async () => {
    answer({ [one.txid]: one.raw });
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const first = await screen.findByRole('img');
    act(() => {
      fireEvent.error(first);
    });
    expect(screen.getByRole('alert')).toHaveTextContent('this browser could not draw the file');
    expect(screen.queryByRole('button')).toBeNull();
    expect(made).toHaveLength(1);
    expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:test/1');
  });

  it('names one transaction of layers in one, and several of several', () => {
    const layers = (txids: string[]): ObjectPicture => ({
      kind: 'layered',
      undrawnParts: 0,
      markup: '<svg/>',
      layers: txids.map((txid, index) => ({ txid, index })),
    });
    const { container, rerender } = render(
      <OffChainPicture picture={layers([two.txid, two.txid])} subject="X" />
    );
    expect(container.querySelector('figcaption')).toHaveTextContent(
      'CKB names the Bitcoin transaction,'
    );
    // (the test transactions differ in their witnesses only, so they share one id: another id here)
    rerender(<OffChainPicture picture={layers([two.txid, 'ab'.repeat(32)])} subject="X" />);
    expect(container.querySelector('figcaption')).toHaveTextContent(
      'CKB names the Bitcoin transactions,'
    );
  });
});

// Second fix round (READ-M2 M2-3): the focus is not taken from the reader. It moves to the picture
// after a load only if the button (or the body) still has it, and without scrolling the page.
describe('the focus after a load', () => {
  it('moves to the picture without scrolling when the reader stayed', async () => {
    answer({ [one.txid]: one.raw });
    const focus = vi.spyOn(HTMLElement.prototype, 'focus');
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    const button = screen.getByRole('button', { name: 'Load the image' });
    button.focus();
    fireEvent.click(button);
    await screen.findByRole('img');
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('figure')));
    const figure: unknown = screen.getByRole('figure');
    const onFigure = focus.mock.calls.filter((_, i) => focus.mock.contexts[i] === figure);
    expect(onFigure).toEqual([[{ preventScroll: true }]]);
  });

  it('leaves the focus where the reader moved it during the read', async () => {
    answer({ [one.txid]: one.raw });
    render(
      <>
        <OffChainPicture picture={inscription} subject="Object #1" />
        <button type="button">Elsewhere</button>
      </>
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const elsewhere = screen.getByRole('button', { name: 'Elsewhere' });
    elsewhere.focus();
    await screen.findByRole('img');
    await new Promise((done) => setTimeout(done, 20));
    expect(document.activeElement).toBe(elsewhere);
  });
});

// Second fix round (READ-M2 M2-5): the loading line counts the layers read, the failure says what
// happened, and the next click reads only what is missing.
describe('a picture of several layers, read in turn', () => {
  afterEach(() => vi.useRealTimers());
  it('counts the layers while it reads, says how far it got, and goes on from there', async () => {
    vi.useFakeTimers();
    const second = transaction([envelope('image/jpeg', JPEG)], { prevout: 0x44 });
    const third = transaction([envelope('image/png', PNG)], { prevout: 0x45 });
    let thirdAnswers = false;
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(
      (url, init) =>
        new Promise((done, fail) => {
          const u = String(url);
          if (u.includes(third.txid) && !thirdAnswers)
            init?.signal?.addEventListener('abort', () => fail(new DOMException('', 'AbortError')));
          else
            done(
              new Response(
                u.includes(second.txid) ? second.raw : u.includes(third.txid) ? third.raw : two.raw,
                { status: 200 }
              )
            );
        })
    );
    const layers = [
      { txid: two.txid, index: 0 },
      { txid: second.txid, index: 0 },
      { txid: third.txid, index: 0 },
    ];
    const markup = `<svg xmlns="http://www.w3.org/2000/svg">${layers.map((l) => `<image href="btcfs://${l.txid}i${l.index}"/>`).join('')}</svg>`;
    render(
      <OffChainPicture
        picture={{ kind: 'layered', undrawnParts: 0, markup, layers }}
        subject="Object #4"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.getByRole('button')).toHaveTextContent('Loading from mempool.space… 2 of 3');
    expect(screen.getByRole('status')).toHaveTextContent(
      'Loading the image from mempool.space… 2 of 3 layers read'
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(REQUEST_LIMIT_MS);
    });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The image did not load: 2 of 3 layers read; mempool.space did not answer within 20 seconds.'
    );
    // the next click asks only for the third
    fetchSpy.mockClear();
    thirdAnswers = true;
    vi.useRealTimers();
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('img');
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(String(fetchSpy.mock.calls[0][0])).toContain(third.txid);
  });
});

// Second fix round (READ-M2 M2-9): an object URL the browser could not draw is revoked at once.
it('revokes the object URL of a file the browser could not draw', async () => {
  answer({ [one.txid]: one.raw });
  render(<OffChainPicture picture={inscription} subject="Object #1" />);
  fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
  const img = await screen.findByRole('img');
  act(() => {
    fireEvent.error(img);
  });
  expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:test/1');
});

// Second fix round (READ-M2 M2-10): an m-NFT renderer that is a data: address is said by its type
// and size, not printed (a renderer may be 64 KB); one that names no file is said as written.
describe('an m-NFT renderer that names no file', () => {
  // re-pinned on purpose (third fix round, READ-M3 M3-2): said by its length in characters and its
  // type, never by a size computed from its payload
  it('says a data: renderer by its type and its length', () => {
    const data = `data:image/png;base64,${'A'.repeat(4000)}`;
    render(<MnftRendererPlate renderer={data} />);
    expect(screen.getByText(/^Its class’s renderer is/)).toHaveTextContent(
      /^Its class’s renderer is a data: address of image\/png, 4,022\scharacters\.$/
    );
    expect(document.body).not.toHaveTextContent('AAAA');
  });
  it('says http:// alone as written, no file', () => {
    render(<MnftRendererPlate renderer="http://" />);
    expect(screen.getByText(/Its class’s renderer, as written:/)).toHaveTextContent('http://');
    expect(document.body).not.toHaveTextContent('file');
  });
});

// Third fix round (READ-M3 M3-1): a refusal is a failure sentence, never a hang. The address is
// made inside the read's chain, so a refusal there reaches the failure; and the type rule is one
// rule for each kind: a raster file by its bytes' signature whatever the envelope declares, an SVG
// only by the exact declared type, anything else refused by name. An inscription declared
// `image/jpg` (a common mislabel) left the button on "Loading from mempool.space…" for ever.
describe('a file whose declared type is not the list’s', () => {
  it('draws a JPEG declared image/jpg by its bytes', async () => {
    const jpg = transaction([envelope('image/jpg', JPEG)]);
    answer({ [jpg.txid]: jpg.raw });
    render(
      <OffChainPicture
        picture={{ kind: 'inscription', inscription: { txid: jpg.txid, index: 0 } }}
        subject="Object #5"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('img');
    expect(made[0].type).toBe('image/jpeg');
  });

  it('refuses an icon declared image/x-icon by name, in the failure sentence', async () => {
    const ico = transaction([envelope('image/x-icon', bytes([0, 0, 1, 0], new Array(16).fill(5)))]);
    answer({ [ico.txid]: ico.raw });
    render(
      <OffChainPicture
        picture={{ kind: 'inscription', inscription: { txid: ico.txid, index: 0 } }}
        subject="Object #6"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The image did not load: inscription i0: its bytes are not a png, jpeg, gif, webp, avif or bmp file, and it is not declared image/svg+xml.'
    );
    expect(screen.queryByText(/^Loading from/)).toBeNull();
    expect(screen.queryByRole('img')).toBeNull();
  });
});

// Third fix round (READ-M3 M3-6): a failure is said as what happened, and the click is offered
// again only where another click can change it. (a) The bound on what a plate reads is the plate's
// for its life: what it holds counts, and a click after a timeout does not begin it anew; (b) a host
// that answered and was still sending did not finish answering; (c) a network error names the host
// in this page's words, never the browser's; (d) no button after a refusal another click cannot
// change (the bound, the layers' count, a file refused, a file the browser could not draw).
describe('a failure said as what happened', () => {
  afterEach(() => vi.useRealTimers());
  const svgOf = (layers: { txid: string; index: number }[]) =>
    `<svg xmlns="http://www.w3.org/2000/svg">${layers.map((l) => `<image href="btcfs://${l.txid}i${l.index}"/>`).join('')}</svg>`;

  it('keeps the bound for the plate’s life, and offers no click once it is met', async () => {
    vi.useFakeTimers();
    // three transactions of about 5.8 million hex characters: two fit the plate's 16,000,000
    const body = bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], new Uint8Array(2_900_000));
    const big = [0x41, 0x42, 0x43].map((prevout) =>
      transaction([envelope('image/png', body)], { prevout })
    );
    let thirdAnswers = false;
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(
      (url, init) =>
        new Promise((done, fail) => {
          const t = big.find((b) => String(url).includes(b.txid))!;
          if (t === big[2] && !thirdAnswers)
            init?.signal?.addEventListener('abort', () => fail(new DOMException('', 'AbortError')));
          else done(new Response(t.raw, { status: 200 }));
        })
    );
    const layers = big.map((t) => ({ txid: t.txid, index: 0 }));
    render(
      <OffChainPicture
        picture={{ kind: 'layered', undrawnParts: 0, markup: svgOf(layers), layers }}
        subject="O"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(REQUEST_LIMIT_MS);
    });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The image did not load: 2 of 3 layers read; mempool.space did not answer within 20 seconds.'
    );
    // the second click asks for the third; what the plate holds counts against its bound
    thirdAnswers = true;
    vi.useRealTimers();
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await waitFor(() => expect(screen.queryByRole('button')).toBeNull(), { timeout: 30_000 });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The image did not load: 2 of 3 layers read; the picture’s answers are longer than this page reads for one picture (16,000,000 hex characters).'
    );
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByRole('img')).toBeNull();
    expect(fetchSpy).toHaveBeenCalledTimes(4);
  }, 60_000);

  it('says a host that answered and was still sending did not finish answering', async () => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) => {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new TextEncoder().encode('0200'));
          init?.signal?.addEventListener('abort', () =>
            controller.error(new DOMException('', 'AbortError'))
          );
        },
      });
      return new Response(body, { status: 200 });
    });
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(REQUEST_LIMIT_MS);
    });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The image did not load: mempool.space did not finish answering within 20 seconds.'
    );
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeEnabled();
  });

  it('names the host it could not reach, in this page’s words', async () => {
    vi.spyOn(globalThis, 'fetch').mockRejectedValue(new TypeError('Failed to fetch'));
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('The image did not load: mempool.space could not be reached.');
    expect(alert.textContent).not.toMatch(/Failed to fetch/);
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeEnabled();
  });

  it('offers no click after a refusal another click cannot change', async () => {
    const many = Array.from({ length: 17 }, (_, i) => ({ txid: one.txid, index: i }));
    const fetchSpy = answer({ [one.txid]: one.raw });
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'layered', undrawnParts: 0, markup: svgOf(many), layers: many }}
        subject="O"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The image did not load: 0 of 17 layers read; the picture names 17 layers; this page reads at most 16.'
    );
    expect(screen.queryByRole('button')).toBeNull();
    expect(fetchSpy).not.toHaveBeenCalled();
    // the focus the button had goes to the plate, which says why
    expect(document.activeElement).toBe(container.querySelector('figure'));
  });

  it('offers no click after a file this browser could not draw', async () => {
    answer({ [one.txid]: one.raw });
    render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const img = await screen.findByRole('img');
    act(() => {
      fireEvent.error(img);
    });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The image did not load: this browser could not draw the file.'
    );
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('offers no click after a file it refuses', async () => {
    const icon = transaction(
      [envelope('image/x-icon', bytes([0, 0, 1, 0], new Array(16).fill(1)))],
      {
        prevout: 0x52,
      }
    );
    answer({ [icon.txid]: icon.raw });
    render(
      <OffChainPicture
        picture={{ kind: 'inscription', inscription: { txid: icon.txid, index: 0 } }}
        subject="Object #1"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      /is not declared image\/svg\+xml\.$/
    );
    expect(screen.queryByRole('button')).toBeNull();
  });
});

// Third fix round (the lead's item i): after a load the click has happened; the plate says what
// was done, in the past ("A click reads it from mempool.space, as that host sends it" stood under
// the drawn picture), plural for the transactions of a layered picture; a web file's sentence the
// same ("Until then this page fetches nothing from it" stood under the picture it had asked for).
describe('the plate’s words after a load', () => {
  it('says the inscription was read, as that host sent it', async () => {
    answer({ [one.txid]: one.raw });
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('img');
    // re-pinned on purpose (eighth round, READ-M7 M7-2): the said sentence, not the caption's text
    expect(saidOf(container)).toBe(
      'Read from mempool.space, as that host sent it: CKB names the Bitcoin transaction, and this page cannot check the picture against Bitcoin.'
    );
  });

  it('says the transactions of a layered picture were read', async () => {
    const second = transaction([envelope('image/jpeg', JPEG)], { prevout: 0x46 });
    answer({ [two.txid]: two.raw, [second.txid]: second.raw });
    const layers = [
      { txid: two.txid, index: 0 },
      { txid: second.txid, index: 0 },
    ];
    const markup = `<svg xmlns="http://www.w3.org/2000/svg">${layers.map((l) => `<image href="btcfs://${l.txid}i${l.index}"/>`).join('')}</svg>`;
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'layered', undrawnParts: 0, markup, layers }}
        subject="Object #4"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('img');
    // re-pinned on purpose (eighth round, READ-M7 M7-2): the said sentence, not the caption's text
    expect(saidOf(container)).toBe(
      'Read from mempool.space, as that host sent it: CKB names the Bitcoin transactions, and this page cannot check the picture against Bitcoin.'
    );
  });

  it('says a web file was asked for on the click', () => {
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'web', url: 'https://r.nervina.cn/meta_santa.png', host: 'r.nervina.cn' }}
        subject="Santa #1"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    act(() => {
      fireEvent.load(container.querySelector('img')!);
    });
    // re-pinned on purpose (eighth round, READ-M7 M7-2): the said sentence, not the caption's text
    expect(saidOf(container)).toBe(
      'Asked of r.nervina.cn on the click, with no referrer; this page keeps nothing.'
    );
  });
});

// Fourth fix round (READ-M4 M4-2): what a click MAKES is bounded, not only what it reads. A trait
// can name one inscription in thousands of layer elements: one request, one layer, and an SVG of
// tens of megabytes (77 MB for a 20 KB file in 2,900 elements). The composed size is counted
// before it is made (the trait plus every element's data: address) against
// PICTURE_COMPOSED_CHARS; past it the plate says so and offers no click, nothing composed.
describe('the size of what a click composes', () => {
  // a 30,000-byte PNG: its data: address is 40,022 characters
  const big = transaction(
    [
      envelope(
        'image/png',
        bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], new Uint8Array(29_992))
      ),
    ],
    { prevout: 0x71 }
  );
  const layer = { txid: big.txid, index: 0 };
  const url = 'data:image/png;base64,'.length + 4 * Math.ceil(30_000 / 3);
  const svgOf = (n: number) =>
    `<svg xmlns="http://www.w3.org/2000/svg">${`<image href="btcfs://${big.txid}i0"/>`.repeat(n)}</svg>`;
  // the composed SVG's length, exactly (fifth round, READ-M5 M5-3: the count added each address to
  // the trait and so counted the replaced ones as well): the SVG serialized with each layer's
  // address emptied, plus each address written in its place
  const composed = (n: number) => svgOf(0).length + n * (`<image href=""/>`.length + url);
  const elementsUnder = (bound: number) =>
    Math.floor((bound - svgOf(0).length) / (`<image href=""/>`.length + url));
  it('refuses by name a picture whose layers would compose past the bound, composing nothing', async () => {
    answer({ [big.txid]: big.raw });
    const btoaSpy = vi.spyOn(globalThis, 'btoa');
    const n = elementsUnder(PICTURE_COMPOSED_CHARS) + 1;
    const markup = svgOf(n);
    render(
      <OffChainPicture
        picture={{ kind: 'layered', undrawnParts: 0, markup, layers: [layer] }}
        subject="O"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const chars = composed(n).toLocaleString('en-US');
    expect(await screen.findByRole('alert')).toHaveTextContent(
      `The image did not load: its layers written into its SVG would be ${chars} characters, longer than this page draws (16,000,000).`
    );
    expect(screen.queryByRole('button')).toBeNull();
    // nothing composed: no address made (the count is of lengths)
    expect(btoaSpy).not.toHaveBeenCalled();
    expect(screen.queryByRole('img')).toBeNull();
  }, 60_000);
  it('draws one just under the bound, its layer written once', async () => {
    answer({ [big.txid]: big.raw });
    const n = elementsUnder(PICTURE_COMPOSED_CHARS);
    const btoaSpy = vi.spyOn(globalThis, 'btoa');
    render(
      <OffChainPicture
        picture={{ kind: 'layered', undrawnParts: 0, markup: svgOf(n), layers: [layer] }}
        subject="O"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const img = await screen.findByRole('img', undefined, { timeout: 30_000 });
    expect(img.getAttribute('src')).toMatch(/^data:image\/svg\+xml;base64,/);
    // the count was the SVG's own length, exactly (READ-M5 M5-3)
    const svg = atob(img.getAttribute('src')!.slice('data:image/svg+xml;base64,'.length));
    expect(svg.length).toBe(composed(n));
    // one address made for the layer, one for the composed SVG
    expect(btoaSpy).toHaveBeenCalledTimes(2);
  }, 90_000);
});

// Fourth fix round (READ-M4 M4-3): the caption says what happened, asked or not, read or not, and
// speaks of a click only where a control stands. It said "A click reads it" over a plate whose
// refusal took the button, and "Until then this page fetches nothing from it" of a web file whose
// host had been asked.
describe('the plate’s words by what happened', () => {
  afterEach(() => vi.useRealTimers());
  // re-pinned on purpose (eighth round, READ-M7 M7-2): the said sentence of the state cell
  const caption = saidOf;
  const tail =
    'CKB names the Bitcoin transaction, and this page cannot check the picture against Bitcoin.';
  it('says the click again after a failure another click can change', async () => {
    answer({});
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('alert');
    expect(caption(container)).toBe(
      `A click reads it from mempool.space again, as that host sends it: ${tail}`
    );
    expect(screen.getByRole('button', { name: 'Load the image' })).toBeInTheDocument();
  });
  it('says the host was asked, with no click, after a refusal of what it sent', async () => {
    const icon = transaction(
      [envelope('image/x-icon', bytes([0, 0, 1, 0], new Array(16).fill(1)))],
      {
        prevout: 0x53,
      }
    );
    answer({ [icon.txid]: icon.raw });
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'inscription', inscription: { txid: icon.txid, index: 0 } }}
        subject="Object #1"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('alert');
    expect(caption(container)).toBe(`Asked of mempool.space, as that host sends it: ${tail}`);
    expect(caption(container)).not.toMatch(/click/i);
  });
  it('says the host was not asked, with no click, after a refusal before any request', async () => {
    const many = Array.from({ length: 17 }, (_, i) => ({ txid: one.txid, index: i }));
    const fetchSpy = answer({ [one.txid]: one.raw });
    const markup = `<svg xmlns="http://www.w3.org/2000/svg">${many.map((l) => `<image href="btcfs://${l.txid}i${l.index}"/>`).join('')}</svg>`;
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'layered', undrawnParts: 0, markup, layers: many }}
        subject="O"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    await screen.findByRole('alert');
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(caption(container)).toBe(`This page did not ask mempool.space for it: ${tail}`);
  });
  it('says it was read, with no click, after a file this browser could not draw', async () => {
    answer({ [one.txid]: one.raw });
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    const img = await screen.findByRole('img');
    act(() => {
      fireEvent.error(img);
    });
    expect(caption(container)).toBe(`Read from mempool.space, as that host sent it: ${tail}`);
  });
  it('says a web file’s host was asked while it loads and after it failed', () => {
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'web', url: 'https://r.nervina.cn/meta_santa.png', host: 'r.nervina.cn' }}
        subject="Santa #1"
      />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(caption(container)).toBe(
      'Asked of r.nervina.cn on the click, with no referrer; this page keeps nothing.'
    );
    act(() => {
      fireEvent.error(container.querySelector('img')!);
    });
    expect(caption(container)).toBe(
      'Asked of r.nervina.cn, with no referrer; a click asks again. This page keeps nothing.'
    );
  });
});

// Fourth fix round (READ-M4 M4-4 a): the compose step is in the read's chain, so a refusal there
// is the failure sentence. Its tests passed with the step put back in the fulfilment handler (the
// type refusal is the read's); a layered picture whose markup does not parse fails at compose.
it('says a picture whose SVG it cannot compose did not load, after reading its layer', async () => {
  const fetchSpy = answer({ [two.txid]: two.raw });
  render(
    <OffChainPicture
      picture={{
        kind: 'layered',
        undrawnParts: 0,
        markup: `<svg xmlns="http://www.w3.org/2000/svg"><image href="btcfs://${two.txid}i0"></svg>`,
        layers: [{ txid: two.txid, index: 0 }],
      }}
      subject="O"
    />
  );
  fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'The image did not load: its IMAGE trait is not well-formed SVG.'
  );
  expect(fetchSpy).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole('button')).toBeNull();
  // what the host sent was read whole, then refused at compose (READ-M4 M4-3, follow-up found on
  // the preview: it said "Asked of", as of a file refused while read)
  // re-pinned on purpose (eighth round, READ-M7 M7-2): the said sentence of the state cell
  expect(saidOf(document.body)).toMatch(/^Read from mempool\.space, as that host sent it: /);
});

// Fourth fix round (READ-M4 M4-5): a <use> is no layer this page reads (an SVG drawn as an image
// draws no <use> of a data: address, in Chrome); a picture that has one says so on its plate.
it('says a picture has a part it does not draw, drawn by <use> from off CKB', () => {
  const markup = `<svg xmlns="http://www.w3.org/2000/svg"><image href="btcfs://${two.txid}i0"/><use href="btcfs://${one.txid}i0"/></svg>`;
  const { container } = render(
    <OffChainPicture
      picture={{ kind: 'layered', undrawnParts: 1, markup, layers: [{ txid: two.txid, index: 0 }] }}
      subject="O"
    />
  );
  expect(container.querySelector('figcaption')).toHaveTextContent(
    'Its SVG has 1 part drawn by <use> from off CKB, which this page does not draw.'
  );
});

// Sixth round (closing review C1): on a phone the plate before a click is short (its well was a
// 300 × 300 dark square before any picture). Seventh round (READ-M6 M6-1): the one change of its
// height is the reader's click. From the click on the well has its picture's square for the
// plate's life, reading, loaded, failed, refused, and the failure's words stand inside it as they
// do from md up (the well was 68 px while it read and grew to 300 when the host answered, up to 16
// requests × 20 s after the click; a failure line grew it by its lines, at the host's moment too).
// From md up the well is its square in every state. Measured on a phone in Chrome: the hand-back.
describe('the well’s size', () => {
  const LOAD = { name: 'Load the image' };
  /** The well as a square in every width, its controls (where drawn) laid inside it. */
  const expectSquare = (frame: Element) => {
    expect(frame).toHaveClass('aspect-square', 'md:aspect-square');
    const controls = frame.querySelector('[data-well-controls]');
    if (controls) expect(controls).toHaveClass('absolute', 'inset-0');
  };
  const frameOf = (container: HTMLElement) => container.querySelector('[data-picture-frame]')!;

  it('is its button alone below md before the click, and square from md up', () => {
    answer({ [one.txid]: one.raw });
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    const frame = frameOf(container);
    expect(frame).toHaveClass('md:aspect-square');
    expect(frame).not.toHaveClass('aspect-square');
    // in the flow below md (the well is as tall as its button), in the square's foot from md up
    const controls = frame.querySelector('[data-well-controls]')!;
    expect(controls).toHaveClass('md:absolute', 'md:inset-0');
    expect(controls).not.toHaveClass('absolute');
  });

  it('is square from the click on, while the host has not answered', () => {
    // a host that never answers: the plate reads for as long as the test looks
    vi.spyOn(globalThis, 'fetch').mockImplementation(() => new Promise<Response>(() => {}));
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', LOAD));
    expect(screen.getByRole('button', { name: /^Loading from mempool\.space/ })).toBeDisabled();
    expectSquare(frameOf(container));
  });

  it('is square once its picture is drawn', async () => {
    answer({ [one.txid]: one.raw });
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', LOAD));
    await screen.findByRole('img');
    expectSquare(frameOf(container));
  });

  it('is square after a failure another click can change, its words inside the square', async () => {
    answer({});
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    fireEvent.click(screen.getByRole('button', LOAD));
    const alert = await screen.findByRole('alert');
    const frame = frameOf(container);
    expectSquare(frame);
    expect(frame.querySelector('[data-well-controls]')).toContainElement(alert);
    expect(screen.getByRole('button', LOAD)).toBeEnabled();
  });

  it('is square after a refusal another click cannot change, its words inside the square', async () => {
    const icon = transaction(
      [envelope('image/x-icon', bytes([0, 0, 1, 0], new Array(16).fill(1)))],
      { prevout: 0x52 }
    );
    answer({ [icon.txid]: icon.raw });
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'inscription', inscription: { txid: icon.txid, index: 0 } }}
        subject="Object #1"
      />
    );
    fireEvent.click(screen.getByRole('button', LOAD));
    const alert = await screen.findByRole('alert');
    expect(screen.queryByRole('button')).toBeNull();
    const frame = frameOf(container);
    expectSquare(frame);
    expect(frame.querySelector('[data-well-controls]')).toContainElement(alert);
  });
});

// Eighth round (READ-M7 M7-2): the plate's state sentence (what was or will be asked of the host)
// is rewritten by the state, and its line count changed with it at some widths (at 412 the loaded
// sentence one line shorter, at 320 too): on a phone everything under the plate moved a line at the
// host's moment. Its box is now as tall as its tallest state: every sentence the plate can say
// stands in one cell, the current one seen and heard, the others kept out of sight and out of the
// accessibility tree, so the box is the same in every state. Measured on phones: the hand-back.
describe('the plate’s state sentence', () => {
  const cell = (c: HTMLElement) => c.querySelector('[data-state-sentence]')!;
  const said = (c: HTMLElement) =>
    [...cell(c).children].filter((s) => !s.hasAttribute('aria-hidden')).map((s) => s.textContent);
  const box = (c: HTMLElement) => [...cell(c).children].map((s) => s.textContent);
  const tail =
    'CKB names the Bitcoin transaction, and this page cannot check the picture against Bitcoin.';

  it('holds the same sentences in every state of an inscription, one of them said', async () => {
    answer({ [one.txid]: one.raw });
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    const idle = box(container);
    expect(idle).toEqual([
      `A click reads it from mempool.space, as that host sends it: ${tail}`,
      `Reading it from mempool.space, as that host sends it: ${tail}`,
      `Read from mempool.space, as that host sent it: ${tail}`,
      `A click reads it from mempool.space again, as that host sends it: ${tail}`,
      `Asked of mempool.space, as that host sends it: ${tail}`,
      `This page did not ask mempool.space for it: ${tail}`,
    ]);
    expect(said(container)).toEqual([idle[0]]);
    // the others out of sight, not only out of the tree
    for (const s of [...cell(container).children].filter((x) => x.hasAttribute('aria-hidden')))
      expect(s).toHaveClass('invisible');
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(box(container)).toEqual(idle);
    expect(said(container)).toEqual([idle[1]]);
    await screen.findByRole('img');
    expect(box(container)).toEqual(idle);
    expect(said(container)).toEqual([idle[2]]);
  });

  it('holds the same sentences after a failure of a web file', () => {
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'web', url: 'https://r.nervina.cn/meta_santa.png', host: 'r.nervina.cn' }}
        subject="Santa #1"
      />
    );
    const idle = box(container);
    expect(said(container)).toEqual([
      'A click asks r.nervina.cn for it, with no referrer. Until then this page fetches nothing from it, and it keeps nothing.',
    ]);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(box(container)).toEqual(idle);
    act(() => {
      fireEvent.error(container.querySelector('img')!);
    });
    expect(box(container)).toEqual(idle);
    expect(said(container)).toEqual([
      'Asked of r.nervina.cn, with no referrer; a click asks again. This page keeps nothing.',
    ]);
  });
});

// Eighth round (READ-M7 M7-3): on a phone the click made the well its square and sent its controls
// to the square's foot: the button the reader had just tapped, now "Loading from mempool.space…",
// was 232 px lower, and a failure's words and the retry appeared there, under the fold when the tap
// was low on the screen. Below md the controls stand at the square's head, the button where it was
// tapped and a failure's words under it; from md up at its foot, as before.
describe('the well’s controls on a phone', () => {
  const controlsOf = (c: HTMLElement) => c.querySelector('[data-well-controls]')!;
  it('keeps the button at the square’s head below md, and its foot from md up, in every state', async () => {
    answer({});
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    // the column reversed below md: the button (after the words in the source) stands first, at
    // the head (packed to the column's end, which reversed is the top); from md up as before
    const atHead = ['flex-col-reverse', 'justify-end', 'md:flex-col'];
    expect(controlsOf(container)).toHaveClass(...atHead);
    fireEvent.click(screen.getByRole('button', { name: 'Load the image' }));
    expect(controlsOf(container)).toHaveClass(...atHead);
    const alert = await screen.findByRole('alert');
    const controls = controlsOf(container);
    expect(controls).toHaveClass(...atHead);
    // the words come before the button in the source: reversed below md, under it
    const button = screen.getByRole('button', { name: 'Load the image' });
    expect(alert.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(controls).not.toHaveClass('flex-col');
  });
});

// Ninth round (READ-M8 M8-3): a host is anyone's text and one word, and a grid's track is never
// narrower than its longest word: a 74-glyph host (an IPFS subdomain gateway) made the state cell
// 585 px wide in a 300 px caption, two lines past its edge and a phone's page scrolling sideways
// (one line before the cell). Its sentences break anywhere, as the plate's other minted text does.
// Measured in Chrome at 390 and 320: the hand-back.
describe('a web host longer than the caption’s line', () => {
  it('breaks anywhere in every sentence of the state cell', () => {
    const host = 'bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi.ipfs.dweb.link';
    expect(host).toHaveLength(74);
    const { container } = render(
      <OffChainPicture
        picture={{ kind: 'web', url: `https://${host}/santa.png`, host }}
        subject="Santa #1"
      />
    );
    const sentences = [...container.querySelector('[data-state-sentence]')!.children];
    expect(sentences).toHaveLength(3);
    for (const s of sentences) expect(s).toHaveClass('[overflow-wrap:anywhere]');
  });
});

// Ninth round (READ-M8 M8-5): a layered picture's label while it reads, "Loading from
// mempool.space… 3 of 9" (285.6 px and its padding in a well that gives the button 268), is two
// lines, and stood in an `h-9` box, the words touching both its edges, on every DOB/1 object for the
// whole read (a single inscription's at 320 too). The button grows with its label, a least height
// and its own padding, inside the well's square, which does not change.
describe('the plate’s one control and a long label', () => {
  it('is at least its one line tall and grows with its label', () => {
    vi.spyOn(globalThis, 'fetch').mockImplementation(() => new Promise<Response>(() => {}));
    const nine = Array.from({ length: 9 }, (_, i) => ({ txid: one.txid, index: i }));
    const markup = `<svg xmlns="http://www.w3.org/2000/svg">${nine.map((l) => `<image href="btcfs://${l.txid}i${l.index}"/>`).join('')}</svg>`;
    render(
      <OffChainPicture
        picture={{ kind: 'layered', undrawnParts: 0, markup, layers: nine }}
        subject="O"
      />
    );
    for (const name of ['Load the image', /^Loading from mempool\.space… \d of 9$/]) {
      if (typeof name !== 'string') fireEvent.click(screen.getByRole('button'));
      const button = screen.getByRole('button', { name });
      expect(button).toHaveClass('min-h-9', 'py-1.5');
      expect(button).not.toHaveClass('h-9');
    }
  });
});

// Ninth round (READ-M8 M8-2): the sentences share one cell, its box the tallest's, by three classes
// no test held (with the cell a block, or the sentences' placement gone, every test passed, and the
// six sentences stood one under another, some 400 px of blank under the picture).
describe('the plate’s state cell’s layout', () => {
  it('lays every sentence in the one cell of a grid', () => {
    const { container } = render(<OffChainPicture picture={inscription} subject="Object #1" />);
    const cell = container.querySelector('[data-state-sentence]')!;
    expect(cell).toHaveClass('grid');
    expect(cell.children).toHaveLength(6);
    for (const sentence of cell.children)
      expect(sentence).toHaveClass('col-start-1', 'row-start-1');
  });
});
