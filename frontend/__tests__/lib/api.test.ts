import {
  api,
  isServiceUnavailableError,
  type DaoCalculatorResult,
  type ProtocolReadsResponse,
} from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import { expectTypeOf } from 'vitest';
const DOTBIT_COLLECTION_ID = '0x646f746269745f636f6c6c656374696f6e5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f';
const DID_CKB_COLLECTION_ID = '0x6469645f636b625f636f6c6c656374696f6e5f5f5f5f5f5f5f5f5f5f5f5f5f5f';
import { server } from '../msw/server';
import { http, HttpResponse } from 'msw';
import everDepositorsProducer from '@/__tests__/fixtures/dao-ever-depositors-api-producer.json';
import { pagedRead, poolPagedRead } from '@/__tests__/utils/paged-read';

describe('api', () => {
  describe('query parameter building', () => {
    beforeEach(() => {
      vi.spyOn(global, 'fetch');
    });

    afterEach(() => {
      vi.restoreAllMocks();
    });

    it('uses whole-asset read projections and preserves feed cursors', async () => {
      const seen: string[] = [];
      server.use(
        http.get('/api/:network/v1/*', ({ request }) => {
          const u = new URL(request.url);
          seen.push(u.pathname + u.search);
          return HttpResponse.json({ data: [] });
        })
      );
      await api.getInventorySummary();
      await api.getTokenHistory('0xab');
      await api.getTokenSupplyEvents('0xab', { limit: 100, cursor: '2:0' });
      await api.getTokenDistribution('0xab');
      await api.getTokenActivityFeed('0xab', { limit: 25, cursor: '9:3' });
      await api.getTokenTransactions('0xab', { limit: 25, cursor: '8:2' });
      await api.getItemCellVersions('spore', '0xcd');
      await api.getItemCellVersions('mnft', '0xef');
      await api.getItemCellVersions('did', '0x12');
      expect(seen).toEqual([
        '/api/mainnet/v1/assets/summary',
        '/api/mainnet/v1/tokens/0xab/history',
        '/api/mainnet/v1/tokens/0xab/supply-events?limit=100&cursor=2%3A0',
        '/api/mainnet/v1/tokens/0xab/distribution',
        '/api/mainnet/v1/tokens/0xab/activity-feed?limit=25&cursor=9%3A3',
        '/api/mainnet/v1/tokens/0xab/transactions?limit=25&cursor=8%3A2',
        '/api/mainnet/v1/spore/objects/0xcd/cell-versions',
        '/api/mainnet/v1/assets/objects/items/0xef/cell-versions',
        '/api/mainnet/v1/assets/identities/did/items/0x12/cell-versions',
      ]);
    });

    it('reads historical ever-depositors from its distinct completed-day chart', async () => {
      server.use(
        http.get('/api/:network/v1/dao/charts/ever-depositors', () =>
          HttpResponse.json(everDepositorsProducer)
        )
      );
      const chart = await api.getDaoEverDepositorsChart();
      expect(chart.data).toEqual(everDepositorsProducer.data);
      expect(chart.data.map((point) => point.value)).toEqual(['70', '71']);
      expect(chart.yAxisLabel).toBe('Ever-deposited locks');
    });

    it('uses canonical item/collection feeds and encodes whole-gallery trait filters', async () => {
      const seen: string[] = [];
      server.use(
        http.get('/api/:network/v1/*', ({ request }) => {
          const url = new URL(request.url);
          seen.push(url.pathname + url.search);
          return HttpResponse.json({ data: [] });
        })
      );
      await api.getSporeClusterProtocol('0xcc');
      await api.getItemProtocol('bit-cell', '0xab');
      await api.getItemActivityFeed('mnft', '0xab', { limit: 10, cursor: '100:2' });
      await api.getItemTransactions('did', '0xcd', { limit: 20, cursor: '99:1' });
      await api.getCollectionActivityFeed('identity', 'did:ckb');
      await api.getCollectionTransactions('object', '0xef');
      await api.getObjectGenetics('0xab');
      await api.getCollectionInsights('0xcd');
      await api.getCollectionGallery('0xcd', { limit: 24, traits: { Face: 'Blue / Green' } });
      await api.getDidPdsDistribution();
      expect(seen).toEqual([
        '/api/mainnet/v1/spore/clusters/0xcc/protocol',
        '/api/mainnet/v1/assets/identities/bit-cell/items/0xab/protocol',
        '/api/mainnet/v1/assets/objects/items/0xab/activity-feed?limit=10&cursor=100%3A2',
        '/api/mainnet/v1/assets/identities/did/items/0xcd/transactions?limit=20&cursor=99%3A1',
        '/api/mainnet/v1/assets/identities/did%3Ackb/activity-feed',
        '/api/mainnet/v1/assets/objects/0xef/transactions',
        '/api/mainnet/v1/spore/objects/0xab/genetics',
        '/api/mainnet/v1/spore/clusters/0xcd/insights',
        '/api/mainnet/v1/spore/clusters/0xcd/gallery?limit=24&traits=%7B%22Face%22%3A%22Blue+%2F+Green%22%7D',
        '/api/mainnet/v1/assets/identities/did/pds',
      ]);
    });

    it('uses exact owner holdings and server-side class pagination endpoints', async () => {
      server.use(
        http.get('/api/:network/v1/addresses/ckb1owner/holdings', () =>
          HttpResponse.json({ balance: '9007199254740993' })
        ),
        http.get('/api/:network/v1/addresses/ckb1owner/cells', ({ request }) => {
          const query = new URL(request.url).searchParams;
          expect(query.get('class')).toBe('identity');
          expect(query.get('cursor')).toBe('20:0xab:1');
          expect(query.get('limit')).toBe('50');
          return HttpResponse.json(
            pagedRead({ data: [], hasMore: false, nextCursor: null, limit: 50 })
          );
        })
      );
      expect((await api.getAddressHoldings('ckb1owner')).balance).toBe('9007199254740993');
      await api.getAddressCells('ckb1owner', { class: 'identity', limit: 50, cursor: '20:0xab:1' });
    });

    // Consistency round C14 (A6): one collection's objects, filtered by the API before paging.
    it('asks for one collection of an address by its id', async () => {
      server.use(
        http.get('/api/:network/v1/addresses/ckb1owner/cells', ({ request }) => {
          const query = new URL(request.url).searchParams;
          expect(query.get('class')).toBe('object');
          expect(query.get('collection')).toBe('0x40');
          expect(query.get('limit')).toBe('10');
          return HttpResponse.json(
            pagedRead({ data: [], hasMore: false, nextCursor: null, limit: 10 })
          );
        })
      );
      await api.getAddressCells('ckb1owner', { class: 'object', collection: '0x40', limit: 10 });
    });

    it('passes block activity and pool pagination to their canonical endpoints', async () => {
      server.use(
        http.get('/api/:network/v1/activities', ({ request }) => {
          expect(new URL(request.url).searchParams.get('blockNumber')).toBe('42');
          return HttpResponse.json(
            pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null })
          );
        }),
        http.get('/api/:network/v1/transactions/pool', ({ request }) => {
          const query = new URL(request.url).searchParams;
          expect(query.get('status')).toBe('proposed');
          expect(query.get('cursor')).toBe('123:0xab');
          expect(query.get('limit')).toBe('5');
          return HttpResponse.json(
            poolPagedRead({ data: [], limit: 5, nextCursor: null, total: 0 })
          );
        })
      );
      await api.getGlobalActivities({ blockNumber: 42 });
      await api.getPoolTransactions({ status: 'proposed', cursor: '123:0xab', limit: 5 });
    });

    // Lane A2: the transaction page's one read asks the detail for its activity; the other readers
    // of the detail do not ask, and pay nothing for it.
    it('asks the transaction detail for its activity only from getTransactionWithActivity', async () => {
      const asked: string[] = [];
      server.use(
        http.get('/api/:network/v1/transactions/0xabc/detail', ({ request }) => {
          asked.push(new URL(request.url).search);
          return HttpResponse.json({ hash: '0xabc', activity: null });
        })
      );
      expect(await api.getTransactionWithActivity('0xabc')).toMatchObject({ activity: null });
      await api.getTransactionDetail('0xabc');
      expect(asked).toEqual(['?activity=true', '']);
    });

    it('builds query params for getBlocks with cursor', async () => {
      server.use(
        http.get('/api/:network/v1/blocks', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('cursor')).toBe('test-cursor');
          expect(url.searchParams.get('limit')).toBe('25');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 25,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      await api.getBlocks({ cursor: 'test-cursor', limit: 25 });
    });

    it('builds query params for getTransactions with blockNumber', async () => {
      server.use(
        http.get('/api/:network/v1/transactions', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('block_number')).toBe('12345');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      await api.getTransactions({ blockNumber: 12345 });
    });

    it('serializes transaction activity filters for committed and pool queries', async () => {
      const paths: string[] = [];
      server.use(
        http.get('/api/:network/v1/transactions', ({ request }) => {
          const url = new URL(request.url);
          paths.push(url.searchParams.get('activity_type') ?? 'missing');
          return HttpResponse.json(
            pagedRead({ data: [], limit: 20, hasMore: false, nextCursor: null })
          );
        }),
        http.get('/api/:network/v1/transactions/pool', ({ request }) => {
          const url = new URL(request.url);
          paths.push(url.searchParams.get('activity_type') ?? 'missing');
          return HttpResponse.json(
            poolPagedRead({ data: [], total: 0, limit: 20, nextCursor: null })
          );
        })
      );
      await api.getTransactions({ activityType: 'identity' });
      await api.getPoolTransactions({ activityType: 'script' });
      expect(paths).toEqual(['identity', 'script']);
    });

    it('builds query params for getLiveCells with filters', async () => {
      server.use(
        http.get('/api/:network/v1/cells/live', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('lock_script_hash')).toBe('0xabc123');
          expect(url.searchParams.get('type_script_hash')).toBe('0xdef456');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      await api.getLiveCells({ lockScriptHash: '0xabc123', typeScriptHash: '0xdef456' });
    });

    // Lane S: the script page's "Newest cells" asks the API for one index newest block first.
    it('passes order to cells/by-script only when the caller sets it', async () => {
      const seen: Array<Record<string, string>> = [];
      server.use(
        http.get('/api/:network/v1/cells/by-script', ({ request }) => {
          seen.push(Object.fromEntries(new URL(request.url).searchParams));
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 5,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );
      await api.getCellsByScriptRef({
        codeHash: '0xabc',
        hashType: 'type',
        scriptKind: 'lock',
        limit: 5,
        order: 'desc',
      });
      await api.getCellsByScriptRef({ codeHash: '0xabc', hashType: 'type', scriptKind: 'lock' });
      expect(seen).toEqual([
        { code_hash: '0xabc', hash_type: 'type', script_kind: 'lock', limit: '5', order: 'desc' },
        { code_hash: '0xabc', hash_type: 'type', script_kind: 'lock' },
      ]);
    });

    it('getLiveCellSummary reads the fixed-size summary endpoint', async () => {
      server.use(
        http.get('/api/:network/v1/cells/live-summary', () => {
          return HttpResponse.json({
            tip: { block: 123, hash: `0x${'ab'.repeat(32)}` },
            liveCells: 6,
            classes: { dao: 1, typedNonDao: 2, plain: 3 },
            dataBearing: 4,
          });
        })
      );

      const summary = await api.getLiveCellSummary();

      expect(summary.tip.block).toBe(123);
      expect(summary.liveCells).toBe(6);
      expect(summary.classes).toEqual({ dao: 1, typedNonDao: 2, plain: 3 });
      expect(summary.dataBearing).toBe(4);
    });

    // Protocol drift round, lane W: the protocols this explorer reads as items, read from the
    // network's own route, the answer as the API states it
    it('getProtocolReads reads the protocol reads of the page network', async () => {
      const answer = {
        network: 'mainnet',
        protocols: [
          {
            familyId: 'dotcell-account',
            references: [
              {
                codeHash: `0x${'d9'.repeat(32)}`,
                hashType: 'type',
                binary: {
                  versionHash: `0x${'4e'.repeat(32)}`,
                  registered: false,
                  familyId: 'dotcell-account',
                  codeCell: { txHash: `0x${'b1'.repeat(32)}`, outputIndex: 0, blockNumber: 7 },
                },
              },
            ],
            // lane U: what the read could not read of the protocol, nothing here
            unreadableCells: { total: 0, live: 0, first: null, last: null, byReason: [] },
            unreadItems: 0,
          },
        ],
      } satisfies ProtocolReadsResponse;
      const seen: string[] = [];
      server.use(
        http.get('/api/:network/v1/protocol-reads', ({ request }) => {
          seen.push(new URL(request.url).pathname);
          return HttpResponse.json(answer);
        })
      );

      expect(await api.getProtocolReads()).toEqual(answer);
      expect(seen).toEqual(['/api/mainnet/v1/protocol-reads']);
    });

    it('builds query params for getTokens with search', async () => {
      server.use(
        http.get('/api/:network/v1/tokens', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('search')).toBe('USDT');
          expect(url.searchParams.get('standard')).toBe('sudt');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      await api.getTokens({ search: 'USDT', standard: 'sudt' });
    });

    it('builds query params for getDaoDeposits with status', async () => {
      server.use(
        http.get('/api/:network/v1/dao/deposits', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('status')).toBe('1');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      await api.getDaoDeposits({ status: 1 });
    });

    it('getAddressDaoSummary fetches DAO summary for address', async () => {
      server.use(
        http.get('/api/:network/v1/dao/summary/0xabc123', () => {
          return HttpResponse.json({
            hasDaoActivity: true,
            activeDepositsCount: 3,
            pendingWithdrawalsCount: 1,
            completedWithdrawalsCount: 5,
            totalLockedCapacity: '500000000000',
            totalLockedCkb: '5000',
            unclaimedCompensation: '12500000000',
            unclaimedCompensationCkb: '125',
            totalCompensationEarned: '25000000000',
            totalCompensationEarnedCkb: '250',
            estimatedApc: '4.86',
          });
        })
      );

      const result = await api.getAddressDaoSummary('0xabc123');
      expect(result.hasDaoActivity).toBe(true);
      expect(result.activeDepositsCount).toBe(3);
      expect(result.totalLockedCkb).toBe('5000');
      expect(result.estimatedApc).toBe('4.86');
    });

    it('builds query params for calculateDaoCompensation', async () => {
      server.use(
        http.get('/api/:network/v1/dao/calculator', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('capacity')).toBe('10000000000');
          expect(url.searchParams.get('deposit_block')).toBe('1000');
          expect(url.searchParams.get('withdraw_block')).toBe('2000');
          return HttpResponse.json({
            capacity: '10000000000',
            capacityCkb: '100',
            depositBlock: 1000,
            withdrawBlock: 2000,
            estimatedCompensation: '100000000',
            estimatedCompensationCkb: '1',
            totalWithdrawable: '10100000000',
            totalWithdrawableCkb: '101',
            apc: '3.5',
          });
        })
      );

      const result = await api.calculateDaoCompensation('10000000000', 1000, 2000);
      expect(result.apc).toBe('3.5');
      expectTypeOf<DaoCalculatorResult['apc']>().toEqualTypeOf<string | null>();
    });

    it('preserves undefined calculator APC as null', async () => {
      server.use(
        http.get('/api/:network/v1/dao/calculator', () =>
          HttpResponse.json({
            capacity: '10000000000',
            capacityCkb: '100',
            depositBlock: 1000,
            withdrawBlock: 1000,
            estimatedCompensation: '0',
            estimatedCompensationCkb: '0',
            totalWithdrawable: '10000000000',
            totalWithdrawableCkb: '100',
            apc: null,
          })
        )
      );
      const result = await api.calculateDaoCompensation('10000000000', 1000, 1000);
      expect(result.apc).toBeNull();
    });

    it('builds query params for getScripts with filters', async () => {
      server.use(
        http.get('/api/:network/v1/scripts', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('network')).toBe('mainnet');
          expect(url.searchParams.get('decoder_type')).toBe('lock');
          expect(url.searchParams.get('search')).toBe('secp256k1');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      await api.getScripts({ network: 'mainnet', decoderType: 'lock', search: 'secp256k1' });
    });

    it('maps script family list responses into known script rows', async () => {
      server.use(
        http.get('/api/:network/v1/scripts', () => {
          return HttpResponse.json(
            pagedRead({
              data: [
                {
                  familyId: 'default-lock',
                  name: 'Default Lock',
                  description: 'Default lock family',
                  scriptKind: 'lock',
                  website: null,
                  liveCellsCount: 10,
                  cellsCount: 14,
                  ownedCapacitySum: '1500',
                  ownedKnowledgeSum: '900',
                  versionsCount: 1,
                },
              ],
              total: 1,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      const result = await api.getScripts();
      expect(result.data).toEqual([
        expect.objectContaining({
          codeHash: 'family:default-lock',
          name: 'Default Lock',
          scriptKind: 'lock',
          ownedCapacitySum: '1500',
          ownedKnowledgeSum: '900',
          liveCellsCount: 10,
          cellsCount: 14,
        }),
      ]);
    });

    it('flattens script family detail into version deployment entries and preserves observed refs', async () => {
      server.use(
        http.get('/api/:network/v1/scripts/:name', ({ params }) => {
          expect(params.name).toBe('Default Lock');
          return HttpResponse.json({
            familyId: 'default-lock',
            name: 'Default Lock',
            description: 'Default lock family',
            category: null,
            scriptKind: 'lock',
            website: null,
            liveCellsCount: 10,
            cellsCount: 14,
            ownedCapacitySum: '1500',
            ownedKnowledgeSum: '900',
            versionsCount: 1,
            versions: [
              {
                versionHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
                name: 'Default Lock',
                description: 'Default lock family',
                scriptKind: 'lock',
                website: null,
                deprecated: false,
                canonicalReferenceHash:
                  '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
                canonicalHashType: 'type',
                deployedAt: 1700000000000,
                liveCellsCount: 10,
                cellsCount: 14,
                ownedCapacitySum: '1500',
                ownedKnowledgeSum: '900',
                codeCellsLiveCount: 1,
                codeCellsTotal: 2,
                deployments: [
                  {
                    hashType: 'type',
                    typeReferenceHash:
                      '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
                    dataReferenceHash:
                      '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
                    codeCellTxHash:
                      '0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                    codeCellOutputIndex: 0,
                    deployedAt: 1700000000000,
                  },
                  {
                    hashType: 'data',
                    typeReferenceHash:
                      '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
                    dataReferenceHash:
                      '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
                    codeCellTxHash:
                      '0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                    codeCellOutputIndex: 1,
                    deployedAt: 1700001000000,
                  },
                ],
                references: [
                  {
                    referenceHash:
                      '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
                    hashType: 'type',
                    liveCellsCount: 4,
                    cellsCount: 6,
                    ownedCapacitySum: '700',
                    ownedKnowledgeSum: '400',
                  },
                  {
                    referenceHash:
                      '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
                    hashType: 'data1',
                    liveCellsCount: 6,
                    cellsCount: 8,
                    ownedCapacitySum: '800',
                    ownedKnowledgeSum: '500',
                  },
                ],
              },
            ],
          });
        })
      );

      const result = await api.getScript('Default Lock');
      expect(result).toEqual([
        expect.objectContaining({
          codeHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
          hashType: 'type',
          typeHash: '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
          dataHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
          codeCellTxHash: '0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
          codeCellOutputIndex: 0,
          liveCellsCount: 10,
          cellsCount: 14,
          observedReferences: [
            expect.objectContaining({
              referenceHash: '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
              hashType: 'type',
            }),
            expect.objectContaining({
              referenceHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
              hashType: 'data1',
            }),
          ],
        }),
        expect.objectContaining({
          codeHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
          hashType: 'data',
          typeHash: '0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8',
          dataHash: '0x709f3fda12f561cfacf92273c57a98fede188a3f1a59b1f888d113f9cce08649',
          codeCellTxHash: '0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
          codeCellOutputIndex: 1,
          liveCellsCount: 10,
          cellsCount: 14,
        }),
      ]);
    });

    it('builds query params for getAssets with sorting', async () => {
      server.use(
        http.get('/api/:network/v1/assets', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('type')).toBe('token');
          expect(url.searchParams.get('sort_key')).toBe('transfers_24h');
          expect(url.searchParams.get('sort_direction')).toBe('asc');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      await api.getAssets({ type: 'token', sortKey: 'transfers24h', sortDirection: 'asc' });
    });

    it('builds query params for getAssets with standard filter', async () => {
      server.use(
        http.get('/api/:network/v1/assets', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('type')).toBe('object');
          expect(url.searchParams.get('standard')).toBe('spore');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      await api.getAssets({ type: 'object', standard: 'spore' });
    });

    it('fetches script capacity chart by script name', async () => {
      server.use(
        http.get('/api/:network/v1/scripts/:name/charts/capacity-history', ({ params }) => {
          expect(params.name).toBe('SECP256K1_BLAKE160');
          return HttpResponse.json({
            title: 'SECP256K1_BLAKE160 Capacity History',
            data: [],
            series: [],
          });
        })
      );

      const chart = await api.getScriptCapacityChart('SECP256K1_BLAKE160');
      expect(chart.title).toContain('Capacity History');
    });

    it('types the spore detail owned capacity as required and list items without it', async () => {
      server.use(
        http.get('/api/:network/v1/spore/objects/:id', () =>
          HttpResponse.json({
            sporeId: '0xspore',
            isLive: true,
            ownedCapacity: '16000000000',
            ownedKnowledge: '15800000000',
          })
        )
      );

      const spore = await api.getSporeObject('0xspore');

      expectTypeOf(spore.ownedCapacity).toEqualTypeOf<string>();
      expectTypeOf(spore.ownedKnowledge).toEqualTypeOf<string>();
      expect(spore.ownedCapacity).toBe('16000000000');
      expectTypeOf<
        Awaited<ReturnType<typeof api.getSporeObjects>>['data'][number]
      >().not.toHaveProperty('ownedCapacity');
      expectTypeOf<
        Awaited<ReturnType<typeof api.getSporesByCluster>>['data'][number]
      >().not.toHaveProperty('ownedKnowledge');
    });

    it('keeps a fiber channel delayEpoch as the exact decimal string the API sends', async () => {
      // A since-encoded relative epoch: its flag bits put it far above 2^53.
      const delayEpoch = '11529496521045180422';
      server.use(
        http.get('/api/:network/v1/fiber/channels/:id', () =>
          HttpResponse.json({ channelId: '0xchan', delayEpoch, timeline: [] })
        )
      );

      const channel = await api.getFiberChannel('0xchan');

      expectTypeOf(channel.delayEpoch).toEqualTypeOf<string | null>();
      expect(channel.delayEpoch).toBe(delayEpoch);
      expect(BigInt(channel.delayEpoch!)).toBe(BigInt('11529496521045180422'));
    });

    it('normalizes fiber stats from the backend response shape', async () => {
      server.use(
        http.get('/api/:network/v1/fiber/stats', () => {
          return HttpResponse.json({
            totalChannels: 42,
            openChannels: 10,
            totalCapacityLocked: '500000000000',
          });
        })
      );

      const stats = await api.getFiberStats();

      expect(stats).toEqual({
        totalChannels: 42,
        openChannels: 10,
        closedChannels: 32,
        totalCapacityLocked: '500000000000',
      });
    });

    // Lane L7 (board 18, ask 4): a script's capacity history is asked for a span by its length in
    // days; the API ends it at its last complete day (the page computes no date; it sent `from`
    // and `to` from the browser's clock, `to` a day not complete for 16 hours of each day).
    it('asks the script capacity chart by name for a span in days, with no date', async () => {
      server.use(
        http.get(
          '/api/:network/v1/scripts/:name/charts/capacity-history',
          ({ request, params }) => {
            expect(params.name).toBe('SECP256K1_BLAKE160');
            const url = new URL(request.url);
            expect([...url.searchParams.entries()]).toEqual([['days', '30']]);
            return HttpResponse.json({
              title: 'SECP256K1_BLAKE160 Capacity History',
              data: [{ date: '2024-01-31', values: {} }],
              series: [],
              firstDay: '2023-12-01',
            });
          }
        )
      );

      const chart = await api.getScriptCapacityChart('SECP256K1_BLAKE160', { days: 30 });
      expect(chart.title).toContain('Capacity History');
      expect(chart.firstDay).toBe('2023-12-01');
    });

    it('asks the script capacity chart by code hash for a span in days, with no date', async () => {
      server.use(
        http.get('/api/:network/v1/scripts/charts/capacity-history', ({ request }) => {
          const url = new URL(request.url);
          expect([...url.searchParams.entries()]).toEqual([
            ['code_hash', '0x1234'],
            ['script_kind', 'lock'],
            ['days', '365'],
          ]);
          return HttpResponse.json({ title: '0x1234 Capacity History', data: [], series: [] });
        })
      );

      const chart = await api.getScriptCapacityChartByCodeHash('0x1234', 'lock', { days: 365 });
      expect(chart.title).toContain('Capacity History');
    });

    it('builds query params for script capacity chart by code hash', async () => {
      server.use(
        http.get('/api/:network/v1/scripts/charts/capacity-history', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('code_hash')).toBe('0x1234');
          expect(url.searchParams.get('script_kind')).toBe('type');
          return HttpResponse.json({
            title: '0x1234 Capacity History',
            data: [],
            series: [],
          });
        })
      );

      const chart = await api.getScriptCapacityChartByCodeHash('0x1234', 'type');
      expect(chart.title).toContain('Capacity History');
    });

    it('fetches token capacity chart by type hash', async () => {
      server.use(
        http.get('/api/:network/v1/tokens/:typeHash/charts/capacity-history', ({ params }) => {
          expect(params.typeHash).toBe('0x1234');
          return HttpResponse.json({
            title: 'TEST Capacity History',
            data: [],
            series: [],
          });
        })
      );

      const chart = await api.getTokenCapacityChart('0x1234');
      expect(chart.title).toContain('Capacity History');
    });

    it('builds date range query params for token capacity chart', async () => {
      server.use(
        http.get(
          '/api/:network/v1/tokens/:typeHash/charts/capacity-history',
          ({ request, params }) => {
            expect(params.typeHash).toBe('0x1234');
            const url = new URL(request.url);
            expect(url.searchParams.get('from')).toBe('2024-01-10');
            expect(url.searchParams.get('to')).toBe('2024-01-20');
            return HttpResponse.json({
              title: 'TEST Capacity History',
              data: [],
              series: [],
            });
          }
        )
      );

      const chart = await api.getTokenCapacityChart('0x1234', {
        from: '2024-01-10',
        to: '2024-01-20',
      });
      expect(chart.title).toContain('Capacity History');
    });

    it('fetches spore cluster capacity chart', async () => {
      server.use(
        http.get(
          '/api/:network/v1/spore/clusters/:clusterId/charts/capacity-history',
          ({ params }) => {
            expect(params.clusterId).toBe('0xabcd');
            return HttpResponse.json({
              title: 'My Cluster Capacity History',
              data: [],
              series: [],
            });
          }
        )
      );

      const chart = await api.getSporeClusterCapacityChart('0xabcd');
      expect(chart.title).toContain('Capacity History');
    });

    it('fetches spore object capacity chart', async () => {
      server.use(
        http.get(
          '/api/:network/v1/spore/objects/:sporeId/charts/capacity-history',
          ({ params }) => {
            expect(params.sporeId).toBe('0x9999');
            return HttpResponse.json({
              title: 'Spore Capacity History',
              data: [],
              series: [],
            });
          }
        )
      );

      const chart = await api.getSporeObjectCapacityChart('0x9999');
      expect(chart.title).toContain('Capacity History');
    });

    it('fetches spore dob decoded result', async () => {
      server.use(
        http.get('/api/:network/v1/spore/objects/:sporeId/decode', ({ params }) => {
          expect(params.sporeId).toBe('0x9999');
          return HttpResponse.json({
            status: 'ok',
            sporeId: '0x9999',
            contentType: 'dob/0',
            dnaHex: '0a01ff00',
            traits: [{ name: 'Background', value: 'red' }],
            media: [],
            render: null,
            issues: [],
          });
        })
      );

      const decoded = await api.getSporeObjectDecoded('0x9999');
      expect(decoded.contentType).toBe('dob/0');
      expect(decoded.traits[0].name).toBe('Background');
    });

    it('fetches object collection detail', async () => {
      server.use(
        http.get('/api/:network/v1/assets/objects/:collectionId', ({ params }) => {
          expect(params.collectionId).toBe('0xcollection');
          return HttpResponse.json({
            collectionId: '0xcollection',
            standard: 'm-nft',
            name: 'Test Collection',
            totalCount: 10,
            liveCount: 7,
            holdersCount: 5,
            activitiesCount: 20,
            ownedCapacity: '1000',
            ownedKnowledge: '600',
          });
        })
      );

      const collection = await api.getObjectCollection('0xcollection');
      expect(collection.collectionId).toBe('0xcollection');
      expect(collection.ownedKnowledge).toBe('600');
    });

    it('fetches dotbit identity collection detail', async () => {
      server.use(
        http.get('/api/:network/v1/assets/identities/:collectionId', ({ params }) => {
          expect(params.collectionId).toBe('dotbit');
          return HttpResponse.json({
            collectionId: DOTBIT_COLLECTION_ID,
            standard: 'dotbit',
            name: '.bit',
            totalCount: 10,
            liveCount: 7,
            holdersCount: 5,
            activitiesCount: 20,
          });
        })
      );

      const collection = await api.getIdentityCollection('dotbit');
      expect(collection.standard).toBe('dotbit');
    });

    it('fetches did:ckb identity collection detail', async () => {
      server.use(
        http.get('/api/:network/v1/assets/identities/:collectionId', ({ params }) => {
          expect(params.collectionId).toBe('did:ckb');
          return HttpResponse.json({
            collectionId: DID_CKB_COLLECTION_ID,
            standard: 'did_ckb',
            name: 'did:ckb',
            totalCount: 10,
            liveCount: 7,
            holdersCount: 5,
            activitiesCount: 20,
          });
        })
      );

      const collection = await api.getIdentityCollection('did:ckb');
      expect(collection.standard).toBe('did_ckb');
    });

    it('fetches object collection capacity chart', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/objects/:collectionId/charts/capacity-history',
          ({ params }) => {
            expect(params.collectionId).toBe('0xcollection');
            return HttpResponse.json({
              title: 'Test Collection Capacity History',
              data: [],
              series: [],
            });
          }
        )
      );

      const chart = await api.getObjectCollectionCapacityChart('0xcollection');
      expect(chart.title).toContain('Capacity History');
    });

    it('fetches object collection capacity chart by collection id', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/objects/:collectionId/charts/capacity-history',
          ({ params }) => {
            expect(params.collectionId).toBe('0xcollection2');
            return HttpResponse.json({
              title: 'Collection Capacity History',
              data: [],
              series: [],
            });
          }
        )
      );

      const chart = await api.getObjectCollectionCapacityChart('0xcollection2');
      expect(chart.title).toContain('Capacity History');
    });

    it('builds query params for identity collection items search', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/identities/:collectionId/items',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.collectionId).toBe('dotbit');
            expect(url.searchParams.get('limit')).toBe('20');
            expect(url.searchParams.get('cursor')).toBe('abc');
            expect(url.searchParams.get('search')).toBe('alice');
            expect(url.searchParams.get('status')).toBe('live');
            return HttpResponse.json(
              pagedRead({
                data: [],
                limit: 20,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const result = await api.getIdentityCollectionItems('dotbit', {
        limit: 20,
        cursor: 'abc',
        search: 'alice',
        status: 'live',
      });
      expect(result.hasMore).toBe(false);
    });

    it('builds query params for identity collection holders', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/identities/:collectionId/holders',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.collectionId).toBe('dotbit');
            expect(url.searchParams.get('limit')).toBe('20');
            expect(url.searchParams.get('cursor')).toBe('2:abcd');
            return HttpResponse.json(
              pagedRead({
                data: [],
                total: 0,
                limit: 20,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const result = await api.getIdentityCollectionHolders('dotbit', {
        limit: 20,
        cursor: '2:abcd',
      });
      expect(result.total).toBe(0);
    });

    it('builds query params for identity collection activities', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/identities/:collectionId/activities',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.collectionId).toBe('dotbit');
            expect(url.searchParams.get('limit')).toBe('20');
            expect(url.searchParams.get('cursor')).toBe('300:1');
            expect(url.searchParams.get('action')).toBe('transfer');
            return HttpResponse.json(
              pagedRead({
                data: [],
                limit: 20,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const result = await api.getIdentityCollectionActivities('dotbit', {
        limit: 20,
        cursor: '300:1',
        action: 'transfer',
      });
      expect(result.hasMore).toBe(false);
    });

    it('builds query params for spore cluster holders', async () => {
      server.use(
        http.get('/api/:network/v1/spore/clusters/:clusterId/holders', ({ request, params }) => {
          const url = new URL(request.url);
          expect(params.clusterId).toBe('0xcluster');
          expect(url.searchParams.get('limit')).toBe('20');
          expect(url.searchParams.get('cursor')).toBe('4:ffff');
          return HttpResponse.json(
            pagedRead({
              data: [],
              total: 0,
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      const result = await api.getSporeClusterHolders('0xcluster', {
        limit: 20,
        cursor: '4:ffff',
      });
      expect(result.total).toBe(0);
    });

    it('builds query params for spore cluster activities', async () => {
      server.use(
        http.get('/api/:network/v1/spore/clusters/:clusterId/activities', ({ request, params }) => {
          const url = new URL(request.url);
          expect(params.clusterId).toBe('0xcluster');
          expect(url.searchParams.get('limit')).toBe('20');
          expect(url.searchParams.get('cursor')).toBe('300:0');
          expect(url.searchParams.get('action')).toBe('burn');
          return HttpResponse.json(
            pagedRead({
              data: [],
              limit: 20,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      const result = await api.getSporeClusterActivities('0xcluster', {
        limit: 20,
        cursor: '300:0',
        action: 'burn',
      });
      expect(result.hasMore).toBe(false);
    });

    it('fetches dotbit item detail', async () => {
      server.use(
        http.get('/api/:network/v1/assets/identities/dotbit/items/:nftId', ({ params }) => {
          expect(params.nftId).toBe('0xabc');
          return HttpResponse.json({
            nftId: '0xabc',
            name: 'alice.bit',
            standard: 'dotbit',
            ownerLockHash: '0xowner',
            isLive: false,
            createdAtBlock: 123,
            expiredAt: 1800000000,
            txHash: null,
            outputIndex: null,
          });
        })
      );

      const detail = await api.getDotbitItemDetail('0xabc');
      expect(detail.nftId).toBe('0xabc');
      expect(detail.name).toBe('alice.bit');
      expect(detail.isLive).toBe(false);
    });

    it('fetches dotbit item activities with query params', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/identities/dotbit/items/:nftId/activities',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.nftId).toBe('0xabc');
            expect(url.searchParams.get('limit')).toBe('20');
            expect(url.searchParams.get('cursor')).toBe('300:0');
            expect(url.searchParams.get('action')).toBe('transfer');
            return HttpResponse.json(
              pagedRead({
                data: [
                  {
                    txHash: '0xtx',
                    blockNumber: 300,
                    txIndex: 0,
                    timestamp: '1700000300',
                    actions: ['transfer'],
                  },
                ],
                limit: 20,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const activities = await api.getDotbitItemActivities('0xabc', {
        limit: 20,
        cursor: '300:0',
        action: 'transfer',
      });
      expect(activities.data).toHaveLength(1);
      expect(activities.data[0].actions[0]).toBe('transfer');
    });

    it('fetches did:ckb item detail', async () => {
      server.use(
        http.get('/api/:network/v1/assets/identities/did/items/:nftId', ({ params }) => {
          expect(params.nftId).toBe('0xdid');
          return HttpResponse.json({
            nftId: '0xdid',
            name: 'did:alice.ckb',
            standard: 'did_ckb',
            ownerLockHash: '0xowner',
            isLive: true,
            createdAtBlock: 321,
            txHash: null,
            outputIndex: null,
          });
        })
      );

      const detail = await api.getDidCkbItemDetail('0xdid');
      expect(detail.nftId).toBe('0xdid');
      expect(detail.name).toBe('did:alice.ckb');
      expect(detail.standard).toBe('did_ckb');
      expect(detail.isLive).toBe(true);
    });

    it('fetches did:ckb item activities with query params', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/identities/did/items/:nftId/activities',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.nftId).toBe('0xdid');
            expect(url.searchParams.get('limit')).toBe('20');
            expect(url.searchParams.get('cursor')).toBe('300:0');
            expect(url.searchParams.get('action')).toBe('transfer');
            return HttpResponse.json(
              pagedRead({
                data: [
                  {
                    txHash: '0xtx',
                    blockNumber: 300,
                    txIndex: 0,
                    timestamp: '1700000300',
                    actions: ['transfer'],
                  },
                ],
                limit: 20,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const activities = await api.getDidCkbItemActivities('0xdid', {
        limit: 20,
        cursor: '300:0',
        action: 'transfer',
      });
      expect(activities.data).toHaveLength(1);
      expect(activities.data[0].actions[0]).toBe('transfer');
    });

    it('fetches .bit Cell item detail', async () => {
      server.use(
        http.get('/api/:network/v1/assets/identities/bit-cell/items/:nftId', ({ params }) => {
          expect(params.nftId).toBe('0xbitcell');
          return HttpResponse.json({
            nftId: '0xbitcell',
            name: 'alice.bit-cell',
            standard: 'bit_cell',
            ownerLockHash: '0xowner',
            isLive: true,
            createdAtBlock: 456,
            expiredAt: 1800000000,
            txHash: '0xtx',
            outputIndex: 3,
          });
        })
      );

      const detail = await api.getBitCellItemDetail('0xbitcell');
      expect(detail.nftId).toBe('0xbitcell');
      expect(detail.standard).toBe('bit_cell');
      expect(detail.outputIndex).toBe(3);
    });

    it('fetches .bit Cell item activities with query params', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/identities/bit-cell/items/:nftId/activities',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.nftId).toBe('0xbitcell');
            expect(url.searchParams.get('limit')).toBe('20');
            expect(url.searchParams.get('cursor')).toBe('456:0');
            expect(url.searchParams.get('action')).toBe('transfer');
            return HttpResponse.json(
              pagedRead({
                data: [],
                limit: 20,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const activities = await api.getBitCellItemActivities('0xbitcell', {
        limit: 20,
        cursor: '456:0',
        action: 'transfer',
      });
      expect(activities.data).toEqual([]);
    });

    it('fetches .cell item detail by name as well as by id', async () => {
      const seen: string[] = [];
      server.use(
        http.get('/api/:network/v1/assets/identities/dotcell/items/:idOrName', ({ params }) => {
          seen.push(String(params.idOrName));
          return HttpResponse.json({
            identityId: '0x62d71147ac82b83c8531126cacb0d2f072bfd94a',
            label: 'support',
            name: 'support.cell',
            isLive: true,
            createdAtBlock: 18000000,
            createdAtTx: `0x${'7'.repeat(64)}`,
            layoutVersion: 3,
            firstByte: '0x03',
            namespaceArgs: `0x${'5'.repeat(64)}`,
            expiredAt: 1821507678,
            state: 'active',
            graceEndsAt: 1824099678,
            owner: {
              hashPrefix: '0x57d926a44d83fc13b21ce037b1e31f4223e3c867',
              lockHash: '0x57d926a44d83fc13b21ce037b1e31f4223e3c867cfa3f60e1324d5bfd5cd742d',
              address: null,
              scriptName: null,
            },
            manager: {
              hashPrefix: '0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019',
              lockHash: null,
              address: null,
              scriptName: null,
            },
            sale: null,
            records: [],
            recordsHash: `0x${'0'.repeat(64)}`,
            nextId: '0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019',
            parent: null,
            children: [],
            childrenHasMore: false,
            childrenNextCursor: null,
            liveOutPoint: { txHash: `0x${'7'.repeat(64)}`, index: 0 },
          });
        })
      );

      const byId = await api.getDotCellItemDetail('0x62d71147ac82b83c8531126cacb0d2f072bfd94a');
      const byName = await api.getDotCellItemDetail('support.cell');

      expect(seen).toEqual(['0x62d71147ac82b83c8531126cacb0d2f072bfd94a', 'support.cell']);
      expect(byId.name).toBe('support.cell');
      // An unresolvable prefix stays a prefix: no lock hash, no address.
      expect(byName.manager.lockHash).toBeNull();
      expect(byName.manager.address).toBeNull();
      expect(byName.manager.hashPrefix).toBe('0x1e3a88ca5cc39f1bd38c091b53e33b7c29ebd019');
    });

    it('fetches a page of .cell sub-names from the children endpoint', async () => {
      const childId = '0x2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e';
      server.use(
        http.get(
          '/api/:network/v1/assets/identities/dotcell/items/:idOrName/children',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.idOrName).toBe('support.cell');
            expect(url.searchParams.get('limit')).toBe('50');
            expect(url.searchParams.get('cursor')).toBe(childId);
            return HttpResponse.json(
              pagedRead({
                data: [{ identityId: childId, label: 'blog.support', name: 'blog.support.cell' }],
                limit: 50,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const page = await api.getDotCellItemChildren('support.cell', {
        limit: 50,
        cursor: childId,
      });
      expect(page.data.map((child) => child.name)).toEqual(['blog.support.cell']);
      expect(page.hasMore).toBe(false);
    });

    it('fetches .cell item activities with query params', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/identities/dotcell/items/:idOrName/activities',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.idOrName).toBe('support.cell');
            expect(url.searchParams.get('limit')).toBe('20');
            expect(url.searchParams.get('cursor')).toBe('456:0');
            expect(url.searchParams.get('action')).toBe('transfer');
            return HttpResponse.json(
              pagedRead({
                data: [],
                limit: 20,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const activities = await api.getDotCellItemActivities('support.cell', {
        limit: 20,
        cursor: '456:0',
        action: 'transfer',
      });
      expect(activities.data).toEqual([]);
    });

    it('fetches the .cell ring', async () => {
      server.use(
        http.get('/api/:network/v1/assets/identities/dotcell/ring', () => {
          return HttpResponse.json({
            namespaceArgs: `0x${'5'.repeat(64)}`,
            rootOutPoint: { txHash: `0x${'4'.repeat(64)}`, index: 0 },
            firstId: '0x62d71147ac82b83c8531126cacb0d2f072bfd94a',
            liveCount: 42,
          });
        })
      );

      const ring = await api.getDotCellRing();
      expect(ring.liveCount).toBe(42);
      expect(ring.rootOutPoint.index).toBe(0);
    });

    it('fetches the .cell names an address owns', async () => {
      server.use(
        http.get('/api/:network/v1/addresses/:addr/dotcell-names', ({ request, params }) => {
          const url = new URL(request.url);
          expect(params.addr).toBe('0xlockhash');
          expect(url.searchParams.get('limit')).toBe('50');
          return HttpResponse.json(
            pagedRead({
              data: [
                {
                  identityId: '0x62d71147ac82b83c8531126cacb0d2f072bfd94a',
                  label: 'support',
                  name: 'support.cell',
                  expiredAt: 1821507678,
                  // lane U: the row's unread mark, from the Rust catch-up (BRIEF-3, item 8)
                  unread: null,
                },
              ],
              limit: 50,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      const names = await api.getAddressDotCellNames('0xlockhash', { limit: 50 });
      expect(names.data).toHaveLength(1);
      expect(names.data[0].name).toBe('support.cell');
      expect(names.data[0].expiredAt).toBe(1821507678);
      expect(names.data[0].unread).toBeNull();
    });

    it('fetches mnft item detail', async () => {
      server.use(
        http.get('/api/:network/v1/assets/objects/items/:nftId', ({ params }) => {
          expect(params.nftId).toBe('0xmnfttoken');
          return HttpResponse.json({
            nftId: '0xmnfttoken',
            standard: 'm-nft',
            isLive: true,
            ownerLockHash: '0xowner',
            createdAtBlock: 123,
            tokenIndex: 99,
            characteristicHex: '0x0102030405060708',
            configure: 3,
            state: 1,
            txHash: '0xtx',
            outputIndex: 7,
            class: {
              classId: '0xclass',
              issuerId: '0xissuer',
              name: 'Class A',
              description: 'desc',
              renderer: 'renderer:v1',
              total: 100,
              issued: 99,
              configure: 1,
            },
            issuer: {
              issuerId: '0xissuer',
              name: 'Issuer A',
              classCount: 2,
              setCount: 3,
              infoHex: '0x7b7d',
            },
            lifecycle: [],
          });
        })
      );

      const detail = await api.getMnftItemDetail('0xmnfttoken');
      expect(detail.nftId).toBe('0xmnfttoken');
      expect(detail.class.classId).toBe('0xclass');
      expect(detail.tokenIndex).toBe(99);
    });

    it('fetches mnft item activities with query params', async () => {
      server.use(
        http.get(
          '/api/:network/v1/assets/objects/items/:nftId/activities',
          ({ request, params }) => {
            const url = new URL(request.url);
            expect(params.nftId).toBe('0xmnfttoken');
            expect(url.searchParams.get('limit')).toBe('20');
            expect(url.searchParams.get('cursor')).toBe('300:0');
            expect(url.searchParams.get('action')).toBe('transfer');
            return HttpResponse.json(
              pagedRead({
                data: [
                  {
                    txHash: '0xtx',
                    blockNumber: 300,
                    txIndex: 0,
                    timestamp: '1700000300',
                    actions: ['transfer'],
                  },
                ],
                limit: 20,
                hasMore: false,
                nextCursor: null,
              })
            );
          }
        )
      );

      const activities = await api.getMnftItemActivities('0xmnfttoken', {
        limit: 20,
        cursor: '300:0',
        action: 'transfer',
      });
      expect(activities.data[0].actions[0]).toBe('transfer');
    });

    it('builds query params for getAddressTokens', async () => {
      server.use(
        http.get('/api/:network/v1/addresses/:addr/tokens', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('limit')).toBe('50');
          expect(url.searchParams.get('cursor')).toBe('test-cursor');
          return HttpResponse.json(
            pagedRead({
              data: [
                {
                  typeScriptHash: '0x123',
                  standard: 'sudt',
                  name: 'Test Token',
                  symbol: 'TEST',
                  decimals: 8,
                  iconUrl: null,
                  balance: '1000000000000',
                },
              ],
              total: 1,
              limit: 50,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      const result = await api.getAddressTokens('0xabc', { limit: 50, cursor: 'test-cursor' });
      expect(result.data).toHaveLength(1);
      expect(result.data[0].symbol).toBe('TEST');
    });
  });

  describe('error handling', () => {
    it('throws error for non-ok responses', async () => {
      server.use(
        http.get('/api/:network/v1/blocks/999999', () => {
          return new HttpResponse(null, { status: 404 });
        })
      );

      await expect(api.getBlock('999999')).rejects.toThrow('API error: 404');
    });

    it('throws error for server errors', async () => {
      server.use(
        http.get('/api/:network/v1/statistics/network', () => {
          return new HttpResponse(null, { status: 500 });
        })
      );

      await expect(api.getNetworkStats()).rejects.toThrow('API error: 500');
    });

    it('includes backend error message when present', async () => {
      server.use(
        http.get('/api/:network/v1/statistics/network', () => {
          return HttpResponse.json(
            { error: 'internal_error', message: 'negative live capacity in list scripts' },
            { status: 500 }
          );
        })
      );

      await expect(api.getNetworkStats()).rejects.toThrow(
        'API error: 500 - negative live capacity in list scripts'
      );
    });

    it('preserves structured warmup_pending error details', async () => {
      server.use(
        http.get('/api/:network/v1/statistics/network', () => {
          return HttpResponse.json(
            { error: 'warmup_pending', message: 'script cache unavailable; warmup in progress' },
            { status: 503 }
          );
        })
      );

      await expect(api.getNetworkStats()).rejects.toMatchObject({
        code: 'warmup_pending',
        status: 503,
        apiMessage: 'script cache unavailable; warmup in progress',
      });
    });

    it('recognises a 503 service_unavailable for a transaction whose inputs are not resolvable yet', async () => {
      server.use(
        http.get('/api/:network/v1/transactions/:hash/detail', () => {
          return HttpResponse.json(
            {
              error: 'service_unavailable',
              message: 'inputs of uncommitted transaction 0xabc are not resolvable yet; retry',
            },
            { status: 503 }
          );
        })
      );

      const error = await api.getTransactionDetail('0xabc').catch((e: unknown) => e);
      expect(isServiceUnavailableError(error)).toBe(true);
    });

    it('does not mistake other 503s for service_unavailable', async () => {
      server.use(
        http.get('/api/:network/v1/statistics/network', () => {
          return HttpResponse.json(
            { error: 'warmup_pending', message: 'warmup in progress' },
            { status: 503 }
          );
        })
      );

      const error = await api.getNetworkStats().catch((e: unknown) => e);
      expect(isServiceUnavailableError(error)).toBe(false);
    });
  });

  describe('specific endpoints', () => {
    it('getBlock fetches by hash or number', async () => {
      const mockBlock = {
        number: 12345,
        hash: '0xabc',
        parentHash: '0xdef',
        timestamp: '2024-01-01T00:00:00Z',
        transactionsCount: 5,
      };

      server.use(
        http.get('/api/:network/v1/blocks/12345', () => {
          return HttpResponse.json(mockBlock);
        })
      );

      const result = await api.getBlock(12345);
      expect(result.number).toBe(12345);
    });

    it('getTransactionDetail fetches detailed tx info', async () => {
      const mockTxDetail = {
        hash: '0x123',
        blockNumber: 100,
        inputs: [],
        outputs: [],
        confirmations: 24,
      };

      server.use(
        http.get('/api/:network/v1/transactions/0x123/detail', () => {
          return HttpResponse.json(mockTxDetail);
        })
      );

      const result = await api.getTransactionDetail('0x123');
      expect(result.confirmations).toBe(24);
    });

    it('search returns results', async () => {
      const mockSearchResult = {
        results: [{ resultType: 'block', id: '12345', label: 'Block #12345', url: '/block/12345' }],
        query: '12345',
      };

      server.use(
        http.get('/api/:network/v1/search', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('q')).toBe('12345');
          return HttpResponse.json(mockSearchResult);
        })
      );

      const result = await api.search('12345');
      expect(result.results).toHaveLength(1);
      expect(result.results[0].resultType).toBe('block');
    });

    it('lookupScripts sends POST request, each script by its pair', async () => {
      server.use(
        http.post('/api/:network/v1/scripts/lookup', async ({ request }) => {
          const body = (await request.json()) as {
            scripts: { codeHash: string; hashType: string }[];
          };
          expect(body.scripts).toEqual([{ codeHash: '0xabc', hashType: 'type' }]);
          return HttpResponse.json({
            '0xabc:type': {
              codeHash: '0xabc',
              name: 'Test Script',
              scriptKind: 'lock',
              decoderType: null,
            },
          });
        })
      );

      const result = await api.lookupScripts([{ codeHash: '0xabc', hashType: 'type' }]);
      expect(result[scriptLookupKey('0xabc', 'type')].name).toBe('Test Script');
    });

    it('lookupScripts returns empty object for empty array', async () => {
      const result = await api.lookupScripts([]);
      expect(result).toEqual({});
    });

    it('getCodeCell sends request with code_hash and hash_type', async () => {
      server.use(
        http.get('/api/:network/v1/scripts/code-cell', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('code_hash')).toBe('0xabc123');
          expect(url.searchParams.get('hash_type')).toBe('type');
          return HttpResponse.json({
            txHash: '0xdef456',
            outputIndex: 0,
          });
        })
      );

      const result = await api.getCodeCell('0xabc123', 'type');
      expect(result.txHash).toBe('0xdef456');
      expect(result.outputIndex).toBe(0);
    });

    it('getCodeCell returns null values when not found', async () => {
      server.use(
        http.get('/api/:network/v1/scripts/code-cell', () => {
          return HttpResponse.json({
            txHash: null,
            outputIndex: null,
          });
        })
      );

      const result = await api.getCodeCell('0x000', 'data');
      expect(result.txHash).toBeNull();
      expect(result.outputIndex).toBeNull();
    });

    it('triggerCyclesCalculation sends POST request', async () => {
      server.use(
        http.post('/api/:network/v1/transactions/0x123/calculate-cycles', () => {
          return HttpResponse.json({ status: 'queued', cycles: null, error: null });
        })
      );

      const result = await api.triggerCyclesCalculation('0x123');
      expect(result.status).toBe('queued');
    });
  });

  describe('graph endpoints', () => {
    it('getCellGraph with custom depth', async () => {
      server.use(
        http.get('/api/:network/v1/graph/cell/0xabc/0', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('depth')).toBe('3');
          return HttpResponse.json({ nodes: [], links: [] });
        })
      );

      await api.getCellGraph('0xabc', 0, 3);
    });

    it('getTransactionGraph with default depth', async () => {
      server.use(
        http.get('/api/:network/v1/graph/transaction/0x123', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('depth')).toBe('2');
          return HttpResponse.json({ nodes: [], links: [] });
        })
      );

      await api.getTransactionGraph('0x123');
    });
  });

  describe('fork endpoints', () => {
    it('getForks returns paginated list', async () => {
      server.use(
        http.get('/api/:network/v1/forks', ({ request }) => {
          const url = new URL(request.url);
          expect(url.searchParams.get('limit')).toBe('10');
          return HttpResponse.json(
            pagedRead({
              data: [
                {
                  id: 1,
                  eventType: 'auto',
                  depth: 3,
                  forkPointNumber: 1000,
                  orphanedBlocksCount: 3,
                  orphanedTransactionsCount: 15,
                  detectedAt: '2024-01-15T10:30:00Z',
                },
              ],
              total: 1,
              limit: 10,
              hasMore: false,
              nextCursor: null,
            })
          );
        })
      );

      const result = await api.getForks({ limit: 10 });
      expect(result.data).toHaveLength(1);
      expect(result.data[0].eventType).toBe('auto');
      expect(result.data[0].depth).toBe(3);
    });

    it('getRecentReorg returns deep fork status', async () => {
      server.use(
        http.get('/api/:network/v1/forks/recent', () => {
          return HttpResponse.json({
            hasRecentReorg: true,
            reorg: {
              id: 1,
              eventType: 'auto',
              depth: 3,
            },
            deepFork: {
              detected: true,
              depth: 50,
              dbTip: 1000,
              chainTip: 1050,
              forkPoint: 1000,
            },
          });
        })
      );

      const result = await api.getRecentReorg();
      expect(result.hasRecentReorg).toBe(true);
      expect(result.deepFork.detected).toBe(true);
      expect(result.deepFork.depth).toBe(50);
    });
  });

  describe('address activities carry the unconfirmed segment', () => {
    it('reads pool rows with null chain position on page one', async () => {
      const page = await api.getAddressActivities('0x' + '11'.repeat(32), { limit: 50 });

      const poolRow = page.data[0];
      expect(poolRow.blockNumber).toBeNull();
      expect(poolRow.txIndex).toBeNull();
      expect(poolRow.timestamp).toBeNull();
      expect(poolRow.poolStatus).toBe('pending');
      expect(poolRow.timeAddedToPool).toBe('2026-09-23T12:00:00+00:00');
      expect(poolRow.interpretation?.status).toBe('partial');
      expect(poolRow.interpretation?.reasons?.[0].code).toBe('unresolved_input');

      // The committed row keeps its chain position and carries no pool fields.
      const committedRow = page.data[1];
      expect(committedRow.blockNumber).toBe(12345);
      expect(committedRow.poolStatus).toBeUndefined();

      expect(page.pool).toEqual({
        enabled: true,
        healthy: true,
        lastPolledAt: '2026-09-23T12:00:05+00:00',
        count: 1,
        pendingCkbDelta: '-50000000000',
        truncated: false,
      });
    });

    it('has no pool segment on a cursor page', async () => {
      const page = await api.getAddressActivities('0x' + '11'.repeat(32), {
        limit: 50,
        cursor: '12345:0',
      });

      expect(page.pool).toBeUndefined();
      expect(page.data.every((row) => row.poolStatus === undefined)).toBe(true);
    });

    // contracts W5-1 (BA-35): every unfiltered page declares the exact committed activity count.
    it('reads the activity total on every unfiltered page and none on a filtered one', async () => {
      const lock = '0x' + '11'.repeat(32);
      expect((await api.getAddressActivities(lock, { limit: 50 })).total).toBe(1);
      expect((await api.getAddressActivities(lock, { limit: 50, filter: 'all' })).total).toBe(1);
      expect((await api.getAddressActivities(lock, { limit: 50, cursor: '12345:0' })).total).toBe(
        1
      );
      expect(
        (await api.getAddressActivities(lock, { limit: 50, filter: 'dao' })).total
      ).toBeUndefined();
    });

    it('refuses an unfiltered page without its activity total', async () => {
      server.use(
        http.get('/api/:network/v1/addresses/:addr/activities', () =>
          HttpResponse.json(pagedRead({ data: [], limit: 50, hasMore: false, nextCursor: null }))
        )
      );
      await expect(api.getAddressActivities('0x' + '11'.repeat(32), { limit: 50 })).rejects.toThrow(
        `/addresses/0x${'11'.repeat(32)}/activities: unfiltered page has no activity total (contracts W5-1)`
      );
    });
  });
});
