import TransactionDetailPage from './client-page';

// the read its first draw waits for, warmed by its route (lane A3)
export { firstReads } from './client-page';

export default function Page() {
  return <TransactionDetailPage />;
}
