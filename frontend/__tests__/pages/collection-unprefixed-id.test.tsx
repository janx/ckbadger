import { render, screen } from '@/__tests__/utils/test-utils';
import ClusterPage from '@/app/clusters/[clusterId]/client-page';
import MnftClassPage from '@/app/classes/[classId]/client-page';
import IdentityCollectionPage from '@/app/identities/[collectionId]/client-page';
import SporeDetailPage from '@/app/objects/[sporeId]/client-page';
import { api, ApiRequestError, type ObjectCollection } from '@/lib/api';
import { DOTBIT_COLLECTION_ID } from '@/lib/detail-routes';
import { mockItemReads } from '@/__tests__/utils/item-read-fixtures';
import {
  clusterDetailProducer,
  clusterProtocolProducer,
  objectCollectionDetailProducer,
} from '@/__tests__/msw/fixtures/item-producer';
import { expectHeadId } from '@/__tests__/utils/head-id';

/**
 * Lane L3, item L3 (seen on the candidate's board: "集合页地址不带 `0x` 时整页报错"): a collection's
 * page asked by its id without `0x` landed in the error boundary ("HeadId: b09a7b… is not a hex
 * id"). The site's entity pages ask the API with the id as written, the API reads it (`0x`
 * optional) or refuses it (a 400, the not-an-id page), and the page names the entity by the id the
 * API's answer gives (the transaction page's head is its answer's hash, a token's its type hash):
 * a collection's page writes its own id from its answer, not from its address.
 */
vi.mock('@/components/layout/header', () => ({ Header: () => null }));
beforeEach(mockItemReads);

const clusterId = clusterDetailProducer.clusterId;
const bare = (id: string) => id.slice(2);

describe('a collection’s page asked by its id without 0x (L3)', () => {
  it('draws a cluster, its head the API’s id', async () => {
    render(<ClusterPage clusterId={bare(clusterId)} />);
    expect(await screen.findByRole('heading', { name: 'Genes' })).toBeInTheDocument();
    expectHeadId(clusterId);
  });

  it('says of a cluster’s cell what its own id is, asked without 0x', async () => {
    const { current } = clusterProtocolProducer;
    vi.mocked(api.getSporeClusterProtocol).mockResolvedValue({
      ...clusterProtocolProducer,
      current: {
        ...current,
        cell: { ...current.cell, type: { ...current.cell.type!, args: clusterId } },
      },
    } as never);
    render(<ClusterPage clusterId={bare(clusterId)} />);
    expect(
      await screen.findByText(/the cluster id is this cell’s type args/, undefined, {
        timeout: 5000,
      })
    ).toBeInTheDocument();
  });

  it('draws an m-NFT class, its head the API’s id', async () => {
    const classId = '0x' + 'ab'.repeat(20) + '0000000c';
    vi.mocked(api.getObjectCollection).mockResolvedValue({
      ...objectCollectionDetailProducer,
      collectionId: classId,
      standard: 'm-nft',
      name: 'A class',
    } as ObjectCollection);
    render(<MnftClassPage classId={bare(classId).toUpperCase()} />);
    expect(await screen.findByRole('heading', { name: 'A class' })).toBeInTheDocument();
    expectHeadId(classId);
  });

  it('draws an identity collection asked by its id without 0x', async () => {
    render(<IdentityCollectionPage collectionId={bare(DOTBIT_COLLECTION_ID)} />);
    expect(await screen.findByRole('heading', { name: '.bit' })).toBeInTheDocument();
  });

  it('draws a cluster asked at its object address without 0x, its head the API’s id', async () => {
    vi.mocked(api.getSporeObject).mockRejectedValue(
      new ApiRequestError(404, 'not_found', 'no such spore')
    );
    render(<SporeDetailPage sporeId={bare(clusterId)} />);
    expect(await screen.findByRole('heading', { name: 'Genes' })).toBeInTheDocument();
    expectHeadId(clusterId);
  });
});
