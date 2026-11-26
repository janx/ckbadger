'use client';

import { TopicCharts } from '@/components/charts/topic-charts';
import { useQuery } from '@tanstack/react-query';
import { DaoBoard, DaoHeading, DaoLede } from '@/components/dao/dao-board';
import { api } from '@/lib/api';
import { isAwaited } from '@/lib/query-state';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { useDocumentTitle } from '@/lib/use-document-title';

const DAO_TITLE = ['Nervos DAO'] as const;

export default function DaoPage() {
  useDocumentTitle(DAO_TITLE);
  const statistics = useQuery({ queryKey: ['dao-statistics'], queryFn: api.getDaoStatistics });
  const evidence = useQuery({ queryKey: ['dao-evidence'], queryFn: api.getDaoEvidence });
  const deposited = useQuery({
    queryKey: ['dao-total-deposit-history'],
    queryFn: api.getDaoTotalDepositChart,
  });
  const ratio = useQuery({
    queryKey: ['dao-circulation-ratio-history'],
    queryFn: api.getDaoCirculationRatioChart,
  });

  // The board is drawn once all four reads have answered (polish 2026-11-26, M1 step 4; finding
  // 1.2): drawn with the two histories still on their way, their charts came after and pushed
  // "Where secondary issuance goes" and the charts line down the first screen (0.21 on the gate's
  // baseline). A failed history is the board's to say, as before.
  const waiting = !useAnsweredOnce([statistics, evidence, deposited, ratio].some(isAwaited));
  const drawn = !waiting && statistics.data && evidence.data;

  // Hierarchy v3 (R13): the board opens with the title row and one short sentence; while the DAO
  // data loads the page shows the same title and sentence.
  const intro = (
    <div className="min-w-0">
      <DaoHeading />
      <DaoLede />
    </div>
  );

  return (
    <div className="min-h-screen">
      <main className="container mx-auto pb-16 pt-8">
        {!drawn && <div className="mb-7">{intro}</div>}
        {statistics.isError && (
          <div role="alert" className="text-rouge text-body mb-4">
            DAO statistics could not be loaded: {String(statistics.error)}
          </div>
        )}
        {evidence.isError && (
          <div role="alert" className="text-rouge text-body mb-4">
            DAO chain evidence could not be loaded: {String(evidence.error)}
          </div>
        )}
        {!statistics.isError && !evidence.isError && !drawn && (
          <div className="text-text text-body py-8">Loading indexed DAO evidence…</div>
        )}
        {drawn && (
          <DaoBoard
            statistics={statistics.data}
            evidence={evidence.data}
            depositedHistory={deposited.data}
            circulationHistory={ratio.data}
            historyError={deposited.isError || ratio.isError}
          />
        )}
        {!waiting && <TopicCharts topic="/dao" />}
      </main>
    </div>
  );
}
