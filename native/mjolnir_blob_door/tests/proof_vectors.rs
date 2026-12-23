use mjolnir_blob_conformance::{derive, object_bytes, positive_vectors};
use mjolnir_blob_door::{
    hash_to_base58,
    proof::{index_key, repair},
    store::object_key,
    CanonicalStore, DiskCache, MemoryStore, StoreError,
};

#[tokio::test]
async fn repair_reproduces_independent_postorder_vectors() {
    let scratch = tempfile::tempdir().unwrap();
    let cache = DiskCache::open(scratch.path().to_owned(), 0).await.unwrap();
    let store = MemoryStore::new();
    for v in positive_vectors() {
        let bytes = object_bytes(v.len);
        let expected = derive(&bytes);
        let key = object_key(&hash_to_base58(&expected.root));
        store.put(&key, bytes).await.unwrap();
        repair(&store, &cache, expected.root, v.len as u64)
            .await
            .unwrap();
        let index = store.get(&index_key(&expected.root)).await;
        if expected.index.is_empty() {
            assert!(matches!(index, Err(StoreError::NotFound)));
        } else {
            assert_eq!(index.unwrap(), expected.index, "{}", v.name);
        }
    }
}
