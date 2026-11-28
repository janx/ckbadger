import {
  IMAGE_TRAIT_CHARS,
  objectPicture,
  onCkbAt,
  pictureAt,
  type ObjectPicture,
} from '@/lib/object-picture';

const T1 = '02017289951230c061fb11af6553b6b923285a9cbee90c63a1b76d1262bccb69';
const T2 = 'f1dce09bbb61961b3c61efbfa263a38511cf89dbdeed206f6ecc001a52c1fb01';
const T3 = '765415ac4bb47b2a4a31d917573edd19adb0ecb1b27a437bdef59f20845c8231';

describe('where an object’s picture is (ruling 5: the plate says it, a click loads it)', () => {
  it('reads a DOB/0 picture from its render hints: prev.type image, prev.bg the inscription', () => {
    // the review's object, 拯救民主 #4786: prev.bg is the image, Source a list of five
    const traits = [
      { name: 'Level', value: 'COPPER' },
      { name: 'prev.bg', value: `btcfs://${T1}i0` },
      { name: 'prev.type', value: 'image' },
      { name: 'Source', value: `btcfs://${T2}i0;btcfs://${T3}i1` },
    ];
    expect(objectPicture(traits)).toEqual<ObjectPicture>({
      kind: 'inscription',
      inscription: { txid: T1, index: 0 },
    });
  });

  it('reads a DOB/1 picture as its decoder’s SVG drawn over the inscriptions its layers name', () => {
    // its xlink prefix declared: an undeclared one is no well-formed XML (third fix round, READ-M3
    // M3-4: the layers are read by the XML parser; every live IMAGE trait declares its namespaces)
    const svg = `<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' viewBox='0 0 500 500'><image href='btcfs://${T2}i0' /><image xlink:href="btcfs://${T3}i1"/><image href='btcfs://${T2}i0' /></svg>`;
    const picture = objectPicture([
      { name: 'Background', value: 'Flames Red' },
      { name: 'IMAGE', value: svg },
    ]);
    expect(picture).toEqual<ObjectPicture>({
      kind: 'layered',
      undrawnParts: 0,
      markup: svg,
      // each inscription once, in the order the picture first draws it
      layers: [
        { txid: T2, index: 0 },
        { txid: T3, index: 1 },
      ],
    });
  });

  it('says a DOB/1 picture with a layer elsewhere is there, not loaded; one drawn on CKB is none', () => {
    const mixed = `<svg xmlns='http://www.w3.org/2000/svg'><image href='btcfs://${T2}i0'/><image href='ipfs://QmYDvPAX/108.png'/></svg>`;
    expect(objectPicture([{ name: 'IMAGE', value: mixed }])).toEqual<ObjectPicture>({
      kind: 'elsewhere',
      uri: 'ipfs://QmYDvPAX/108.png',
    });
    const onChain = `<svg xmlns='http://www.w3.org/2000/svg'><rect width='9' height='9' fill='#fff'/><image href='data:image/png;base64,AAAA'/></svg>`;
    expect(objectPicture([{ name: 'IMAGE', value: onChain }])).toBeNull();
  });

  // (third fix round, READ-M3 M3-8 a: "names no picture from the media profile's sources alone"
  // asserted objectPicture(undefined) and ([]), true whatever the rule does; the page that draws
  // it is tested in object-media.test.tsx, "draws an on-chain SVG …")

  it('reads an m-NFT class’s renderer by the same rule', () => {
    expect(pictureAt('https://r.nervina.cn/meta_santa.png')).toEqual({
      kind: 'web',
      url: 'https://r.nervina.cn/meta_santa.png',
      host: 'r.nervina.cn',
    });
    expect(pictureAt(`btcfs://${T1}i0`)).toEqual({
      kind: 'inscription',
      inscription: { txid: T1, index: 0 },
    });
    expect(pictureAt('ar://abc')).toEqual({ kind: 'elsewhere', uri: 'ar://abc' });
  });
});

// Fix round (READ-M M2): a picture that is on CKB is never told it is elsewhere. The indexer lists
// every URI-shaped string of a text-like content as a "source"; only one read out of a decoded
// DOB's traits names a picture, and a data: or ckbfs: address is the cell's own bytes.
describe('what is not an off-chain picture', () => {
  // (third fix round, READ-M3 M3-8 a: "keeps an on-chain SVG whose root names the xlink namespace
  // drawn from CKB" asserted its own fixture's length; it is drawn in object-media.test.tsx)
  it('never takes a data: or ckbfs: address for a picture elsewhere', () => {
    expect(pictureAt('data:image/png;base64,AAAA')).toBeNull();
    expect(pictureAt('ckbfs://abcd')).toBeNull();
    expect(
      objectPicture([
        { name: 'prev.type', value: 'image' },
        { name: 'prev.bg', value: 'data:image/png;base64,AAAA' },
      ])
    ).toBeNull();
  });
  // re-pinned on purpose (second fix round, READ-M2 M2-4): a source of any location names no
  // picture; the rule reads the traits alone
  it('gives a text Spore that mentions a link, or a trait that does, no image plate', () => {
    expect(objectPicture(undefined)).toBeNull();
    expect(objectPicture([{ name: 'Website', value: 'https://example.com/about' }])).toBeNull();
  });
  it('names no picture for a renderer that is plain words', () => {
    expect(pictureAt('none')).toBeNull();
  });
});

// Fix round (READ-M M3): chain text does not crash a page. An address is parsed once, in a try;
// only http: and https: become a web file, carried as the parsed address; anything else is said.
describe('an address anyone can mint', () => {
  it('takes a parsed http(s) address, its scheme and host as the URL parser writes them', () => {
    expect(pictureAt('HTTPS://Example.com/x.png')).toEqual({
      kind: 'web',
      url: 'https://example.com/x.png',
      host: 'example.com',
    });
  });
  // re-pinned on purpose (second fix round, READ-M2 M2-10): one that does not parse is no picture
  // (it was "elsewhere": "a file outside CKB, http://"); it never throws
  it('takes an address that does not parse for no picture, never throwing', () => {
    for (const bad of ['http://', 'https://example.com:99999/x.png', 'http://[::1']) {
      expect(() => pictureAt(bad), bad).not.toThrow();
      expect(pictureAt(bad), bad).toBeNull();
    }
  });
});

// Second fix round (READ-M2 M2-4): no last branch. The rule is an IMAGE trait's layers, then
// prev.bg, then nothing: a source located in a decoded trait (any URI-shaped substring of any
// trait's text) met no live object and could still call a link a picture. And a layer is what an
// <image>, <feImage> or <use> draws: an <a href> around a picture on CKB is no layer elsewhere.
describe('the picture rule has no last branch', () => {
  it('names no picture from a link in a trait’s words', () => {
    expect(objectPicture([{ name: 'Website', value: 'see https://example.com/about' }])).toBeNull();
    expect(objectPicture(undefined)).toBeNull();
  });
  // re-pinned on purpose (fourth fix round, READ-M4 M4-5): a <use> is no layer (an SVG drawn as an
  // image draws no <use> of a data: address, in Chrome); it is a part the page says it does not draw
  it('reads layers from <image> and <feImage> only, never an <a href>, a <use> said apart', () => {
    const linked = `<svg xmlns="http://www.w3.org/2000/svg"><a href="https://creator.example"><image href="data:image/png;base64,AAAA"/></a></svg>`;
    expect(objectPicture([{ name: 'IMAGE', value: linked }])).toBeNull();
    const layers = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><a href="https://creator.example"><feImage href="btcfs://${T1}i0"/></a><use xlink:href="btcfs://${T2}i0"/></svg>`;
    expect(objectPicture([{ name: 'IMAGE', value: layers }])).toMatchObject({
      kind: 'layered',
      layers: [{ txid: T1, index: 0 }],
      undrawnParts: 1,
    });
  });
});

// Second fix round (READ-M2 M2-10): an address that does not parse as http(s) is no file: it is
// not a picture at all (it read "a file outside CKB, http://"); and a picture its traits name on
// CKB at a ckbfs:// address is said where it is (`onCkbAt`).
describe('what an address that names no file is', () => {
  it('is no picture when it does not parse as http(s)', () => {
    for (const bad of ['http://', 'https://example.com:99999/x.png', 'http://[::1'])
      expect(pictureAt(bad), bad).toBeNull();
  });
  it('names the ckbfs:// address a DOB/0 picture is at on CKB', () => {
    const traits = [
      { name: 'prev.type', value: 'image' },
      { name: 'prev.bg', value: 'ckbfs://ab12i0' },
    ];
    expect(objectPicture(traits)).toBeNull();
    expect(onCkbAt(traits)).toBe('ckbfs://ab12i0');
    expect(
      onCkbAt([
        { name: 'prev.type', value: 'image' },
        { name: 'prev.bg', value: `btcfs://${T1}i0` },
      ])
    ).toBeNull();
    expect(onCkbAt(undefined)).toBeNull();
  });
});

// Third fix round (READ-M3 M3-4 with M3-7): a layer is what the XML says, read in linear time. The
// IMAGE trait is read by the browser's own XML parser (never inserted, inert: established in
// Chrome, the hand-back says how) on a text bounded first; a layer is an `image`, `feImage` or `use`
// element in the SVG namespace, its address its `href` (or `xlink:href`) as XML reads it. The
// expression it replaces took comments, CDATA and upper case for layers, missed `svg:image`, a `>`
// in an attribute and a character reference in the scheme, and ran in quadratic time.
describe('the layers of an IMAGE trait, as XML reads them', () => {
  const S = 'xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"';
  const at = (svg: string) => objectPicture([{ name: 'IMAGE', value: svg }]);
  it('reads no layer in a comment, a CDATA section or an upper-case name', () => {
    expect(
      at(`<svg ${S}><!-- <image href="ipfs://Qm1"/> --><rect width="1" height="1"/></svg>`)
    ).toBeNull();
    expect(
      at(
        `<svg ${S}><style><![CDATA[ /* btcfs://${T1}i0 <image href="btcfs://${T1}i0"/> */ ]]></style></svg>`
      )
    ).toBeNull();
    expect(at(`<svg ${S}><IMAGE HREF="ipfs://Qm1"/></svg>`)).toBeNull();
  });
  it('reads a character reference in the scheme as XML does', () => {
    expect(at(`<svg ${S}><image href="&#100;ata:image/png;base64,AAAA"/></svg>`)).toBeNull();
  });
  it('reads a prefixed SVG element, a > in an attribute, and any prefix of the xlink namespace', () => {
    const layered = (svg: string) => at(svg) as { kind: string; layers?: unknown[] } | null;
    expect(
      layered(
        `<s:svg xmlns:s="http://www.w3.org/2000/svg"><s:image href="btcfs://${T1}i0"/></s:svg>`
      )
    ).toMatchObject({ kind: 'layered', layers: [{ txid: T1, index: 0 }] });
    expect(
      layered(`<svg ${S}><image aria-label="a > b" href="btcfs://${T1}i0"/></svg>`)
    ).toMatchObject({
      kind: 'layered',
      layers: [{ txid: T1, index: 0 }],
    });
    expect(
      layered(
        // (an <image> since the fourth fix round: a <use> is no layer)
        `<svg xmlns="http://www.w3.org/2000/svg" xmlns:l="http://www.w3.org/1999/xlink"><image l:href="btcfs://${T2}i0"/></svg>`
      )
    ).toMatchObject({ kind: 'layered', layers: [{ txid: T2, index: 0 }] });
  });
  it('reads href before xlink:href, as a browser draws it', () => {
    expect(
      at(`<svg ${S}><image xlink:href="data:image/png;base64,AAAA" href="btcfs://${T1}i0"/></svg>`)
    ).toMatchObject({ kind: 'layered', layers: [{ txid: T1, index: 0 }] });
  });
  it('says a text it cannot read, and one longer than it reads, as unreadable', () => {
    expect(at(`<svg ${S}><image href="btcfs://${T1}i0"></svg>`)).toEqual({
      kind: 'unreadable',
      why: 'its IMAGE trait is not well-formed SVG',
    });
    // an undeclared prefix is no XML: its element no layer (it was one to the expression)
    expect(
      at(`<svg xmlns="http://www.w3.org/2000/svg"><image xlink:href="btcfs://${T1}i0"/></svg>`)
    ).toEqual({ kind: 'unreadable', why: 'its IMAGE trait is not well-formed SVG' });
    expect(at(`<svg ${S}>${' '.repeat(IMAGE_TRAIT_CHARS)}</svg>`)).toEqual({
      kind: 'unreadable',
      why: `its IMAGE trait is longer than this page reads (${IMAGE_TRAIT_CHARS.toLocaleString('en-US')} characters)`,
    });
  });
  it('finishes on a 1 MB adversarial text, and on one within the bound', () => {
    const t0 = performance.now();
    expect(at(`<svg ${S} ` + '<image '.repeat(150_000))).toMatchObject({ kind: 'unreadable' });
    expect(
      at(`<svg ${S} ` + '<image '.repeat(Math.floor((IMAGE_TRAIT_CHARS - 200) / 7)))
    ).toMatchObject({
      kind: 'unreadable',
    });
    // generous: the suite runs under load; the expression took 5.4 s on 438 KB
    expect(performance.now() - t0).toBeLessThan(3000);
  });
  it('reads one text once', () => {
    const parse = vi.spyOn(DOMParser.prototype, 'parseFromString');
    const svg = `<svg ${S}><image href="btcfs://${T3}i7"/></svg>`;
    at(svg);
    at(svg);
    expect(parse).toHaveBeenCalledTimes(1);
    parse.mockRestore();
  });
});

// Fourth fix round (READ-M4 M4-4 d): the parser itself given long well-formed texts within the
// bound (the "1 MB" tests are refused by their length before any parser sees them): 2,900 layer
// elements naming one inscription, and 200 nested groups (Chrome's XML parser refuses a document
// deeper than 256 elements, which the page then says it cannot read; 30,000 levels took the test
// realm's parser 12 s, so that depth is the Chrome probe's, in the hand-back). Each finishes under
// a generous bound (the suite runs under load).
describe('long well-formed IMAGE traits, parsed', () => {
  const S = 'xmlns="http://www.w3.org/2000/svg"';
  it('reads 2,900 elements of one layer as one layer', () => {
    const svg = `<svg ${S}>${`<image href="btcfs://${T1}i0"/>`.repeat(2_900)}</svg>`;
    expect(svg.length).toBeLessThanOrEqual(IMAGE_TRAIT_CHARS);
    const t0 = performance.now();
    expect(objectPicture([{ name: 'IMAGE', value: svg }])).toMatchObject({
      kind: 'layered',
      layers: [{ txid: T1, index: 0 }],
    });
    expect(performance.now() - t0).toBeLessThan(5000);
  });
  it('reads 200 nested groups and the layer at their bottom', () => {
    const svg = `<svg ${S}>${'<g>'.repeat(200)}<image href="btcfs://${T2}i3"/>${'</g>'.repeat(200)}</svg>`;
    expect(svg.length).toBeLessThanOrEqual(IMAGE_TRAIT_CHARS);
    const t0 = performance.now();
    expect(objectPicture([{ name: 'IMAGE', value: svg }])).toMatchObject({
      kind: 'layered',
      layers: [{ txid: T2, index: 3 }],
    });
    expect(performance.now() - t0).toBeLessThan(5000);
  });
});

// Fourth fix round (READ-M4 M4-5): an address that names no file is no layer; an error is the
// parser's, found by its namespace; a <use> is no layer this page reads. Established in Chrome
// (the hand-back's probe): a <use> whose address is a data: address draws nothing in an SVG drawn
// as an image, so a <use> layer written so would load short of it with no word.
describe('what is a layer, and what is an error', () => {
  const S = 'xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"';
  const at = (svg: string) => objectPicture([{ name: 'IMAGE', value: svg }]);
  it('takes an empty, blank or scheme-less address for no layer', () => {
    expect(at(`<svg ${S}><image href=""/><use href="   "/><image href="a.png"/></svg>`)).toBeNull();
    // the empty href is the one a browser draws, before the xlink:href
    expect(at(`<svg ${S}><image href="" xlink:href="btcfs://${T1}i0"/></svg>`)).toBeNull();
    expect(
      at(`<svg ${S}><image href="a.png"/><image href="btcfs://${T1}i0"/></svg>`)
    ).toMatchObject({
      kind: 'layered',
      layers: [{ txid: T1, index: 0 }],
    });
  });
  it('reads an SVG that holds its own parsererror element as the SVG it is', () => {
    expect(at(`<svg ${S}><parsererror/><image href="btcfs://${T1}i0"/></svg>`)).toMatchObject({
      kind: 'layered',
      layers: [{ txid: T1, index: 0 }],
    });
  });
  it('reads no <use> as a layer, and says a picture has a part it does not draw', () => {
    expect(
      at(`<svg ${S}><image href="btcfs://${T1}i0"/><use href="btcfs://${T2}i0"/></svg>`)
    ).toEqual({
      kind: 'layered',
      markup: expect.any(String),
      layers: [{ txid: T1, index: 0 }],
      undrawnParts: 1,
    });
    expect(at(`<svg ${S}><image href="btcfs://${T1}i0"/></svg>`)).toMatchObject({
      undrawnParts: 0,
    });
    // re-pinned on purpose (fifth round, READ-M5 M5-5): a picture whose only part off CKB is a
    // <use> is drawn from CKB, with the part it does not draw said (it was "a file outside CKB")
    expect(at(`<svg ${S}><use xlink:href="btcfs://${T2}i0"/></svg>`)).toEqual({
      kind: 'onCkb',
      undrawnParts: 1,
    });
    // a <use> of a part of its own document is the SVG's own
    expect(at(`<svg ${S}><defs><rect id="a"/></defs><use href="#a"/></svg>`)).toBeNull();
  });
});
