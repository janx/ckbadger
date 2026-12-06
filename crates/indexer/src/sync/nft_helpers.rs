/// Look up the DotBit account-id for a given outpoint.  Prefers an already-
/// persisted store mapping (`db_account_id`) and falls back to the in-flight
/// batch mapping when the outpoint was created within the same batch.
#[cfg(test)]
pub(crate) fn resolve_dotbit_account_id_for_outpoint(
    db_account_id: Option<Vec<u8>>,
    prev_tx_hash: &[u8],
    prev_index: i16,
    batch_dotbit_outpoints: &std::collections::HashMap<(Vec<u8>, i16), Vec<u8>>,
) -> Option<Vec<u8>> {
    db_account_id.or_else(|| {
        batch_dotbit_outpoints
            .get(&(prev_tx_hash.to_vec(), prev_index))
            .cloned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn test_resolve_dotbit_account_id_for_outpoint_prefers_store_mapping() {
        let mut batch_dotbit_outpoints: HashMap<(Vec<u8>, i16), Vec<u8>> = HashMap::new();
        let tx_hash = vec![0x11; 32];
        let store_account = vec![0x22; 20];
        let batch_account = vec![0x33; 20];
        batch_dotbit_outpoints.insert((tx_hash.clone(), 7), batch_account);

        let resolved = resolve_dotbit_account_id_for_outpoint(
            Some(store_account.clone()),
            &tx_hash,
            7,
            &batch_dotbit_outpoints,
        );
        assert_eq!(resolved, Some(store_account));
    }

    #[test]
    fn test_resolve_dotbit_account_id_for_outpoint_falls_back_to_batch_mapping() {
        let mut batch_dotbit_outpoints: HashMap<(Vec<u8>, i16), Vec<u8>> = HashMap::new();
        let tx_hash = vec![0x44; 32];
        let batch_account = vec![0x55; 20];
        batch_dotbit_outpoints.insert((tx_hash.clone(), 3), batch_account.clone());

        let resolved =
            resolve_dotbit_account_id_for_outpoint(None, &tx_hash, 3, &batch_dotbit_outpoints);
        assert_eq!(resolved, Some(batch_account));
    }
}
