import {
  objectPicture,
  pictureAt,
  type MediaProfile,
  type ObjectPicture,
} from '@/lib/object-picture';

const T1 = '02017289951230c061fb11af6553b6b923285a9cbee90c63a1b76d1262bccb69';
const T2 = 'f1dce09bbb61961b3c61efbfa263a38511cf89dbdeed206f6ecc001a52c1fb01';
const T3 = '765415ac4bb47b2a4a31d917573edd19adb0ecb1b27a437bdef59f20845c8231';
const source = (uri: string, scheme: string) => ({
  uri,
  scheme,
  sourceLocation: 'dob_decoded_trait',
  dependencyTier: 'btc_ckb',
});
const profile = (...sources: ReturnType<typeof source>[]): MediaProfile =>
  ({ tier: 'btc_ckb', sources, issues: [] }) as MediaProfile;

describe('where an object’s picture is (ruling 5: the plate says it, a click loads it)', () => {
  it('reads a DOB/0 picture from its render hints: prev.type image, prev.bg the inscription', () => {
    // the review's object, 拯救民主 #4786: prev.bg is the image, Source a list of five
    const traits = [
      { name: 'Level', value: 'COPPER' },
      { name: 'prev.bg', value: `btcfs://${T1}i0` },
      { name: 'prev.type', value: 'image' },
      { name: 'Source', value: `btcfs://${T2}i0;btcfs://${T3}i1` },
    ];
    expect(
      objectPicture(profile(source(`btcfs://${T2}i0;btcfs://${T3}i1`, 'btcfs')), traits)
    ).toEqual<ObjectPicture>({ kind: 'inscription', inscription: { txid: T1, index: 0 } });
  });

  it('reads a DOB/1 picture as its decoder’s SVG drawn over the inscriptions its layers name', () => {
    const svg = `<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 500 500'><image href='btcfs://${T2}i0' /><image xlink:href="btcfs://${T3}i1"/><image href='btcfs://${T2}i0' /></svg>`;
    const picture = objectPicture(profile(source(`btcfs://${T2}i0`, 'btcfs')), [
      { name: 'Background', value: 'Flames Red' },
      { name: 'IMAGE', value: svg },
    ]);
    expect(picture).toEqual<ObjectPicture>({
      kind: 'layered',
      markup: svg,
      // each inscription once, in the order the picture first draws it
      layers: [
        { txid: T2, index: 0 },
        { txid: T3, index: 1 },
      ],
    });
  });

  it('says a DOB/1 picture with a layer elsewhere is there, not loaded; one drawn on CKB is none', () => {
    const mixed = `<svg><image href='btcfs://${T2}i0'/><image href='ipfs://QmYDvPAX/108.png'/></svg>`;
    expect(objectPicture(profile(), [{ name: 'IMAGE', value: mixed }])).toEqual<ObjectPicture>({
      kind: 'elsewhere',
      uri: 'ipfs://QmYDvPAX/108.png',
    });
    const onChain = `<svg><rect width='9' height='9' fill='#fff'/><image href='data:image/png;base64,AAAA'/></svg>`;
    expect(objectPicture(profile(), [{ name: 'IMAGE', value: onChain }])).toBeNull();
  });

  it('reads the media profile’s first source otherwise: an inscription, a web file, elsewhere', () => {
    expect(objectPicture(profile(source(`btcfs://${T1}i0`, 'btcfs')), undefined)).toEqual({
      kind: 'inscription',
      inscription: { txid: T1, index: 0 },
    });
    expect(
      objectPicture(profile(source('https://world3.ai/dob/souldragonegg.jpg', 'https')), [])
    ).toEqual({ kind: 'web', url: 'https://world3.ai/dob/souldragonegg.jpg', host: 'world3.ai' });
    expect(objectPicture(profile(source('ipfs://QmafNETq4k', 'ipfs')), undefined)).toEqual({
      kind: 'elsewhere',
      uri: 'ipfs://QmafNETq4k',
    });
    // a list of inscriptions names no one picture
    expect(
      objectPicture(profile(source(`btcfs://${T2}i0;btcfs://${T3}i1`, 'btcfs')), undefined)
    ).toEqual({ kind: 'elsewhere', uri: `btcfs://${T2}i0;btcfs://${T3}i1` });
    expect(objectPicture(profile(), undefined)).toBeNull();
    expect(objectPicture(undefined, undefined)).toBeNull();
  });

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
