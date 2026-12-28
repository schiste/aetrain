use std::{fs, io::Read, sync::Barrier, thread};

use aetrain_normalize::{
    FetchOptions, SourceManifest, SourcesLock, fetch_sources_with_options,
    load_source_state_registry,
};
use anyhow::Result;

#[test]
fn ten_writers_merge_two_cache_registries_and_one_sources_lock() -> Result<()> {
    let root =
        std::env::temp_dir().join(format!("aetrain-concurrent-fetch-{}", std::process::id()));
    fs::create_dir(&root)?;
    let caches = [root.join("first"), root.join("second")];
    let initial = r#"{"dataset_id":"test","updated_at":"before","sources":[]}"#;
    for cache in &caches {
        fs::create_dir(cache)?;
        fs::write(cache.join("source-state.json"), initial)?;
    }
    // A reader holding the previous version must see a complete old snapshot.
    let mut reader = fs::File::open(caches[0].join("source-state.json"))?;
    let lock = root.join("sources.lock.toml");
    let options = FetchOptions {
        lock_path: Some(lock.clone()),
        ..FetchOptions::default()
    };
    let mut inputs = Vec::new();
    for index in 0..10 {
        let input = root.join(format!("local-{index}.txt"));
        fs::write(&input, index.to_string())?;
        let manifest: SourceManifest = serde_json::from_value(serde_json::json!({
            "dataset_id": "test", "schema_version": 1, "description": "local files",
            "source": [{
                "id": format!("source-{index}"), "kind": "supplementary", "country_code": "FR",
                "adapter": "gtfs_basic", "url": format!("file://{}", input.display()),
                "file_name": "local.txt", "active": true
            }]
        }))?;
        inputs.push((manifest, &caches[index % 2]));
    }
    let start = Barrier::new(inputs.len());
    thread::scope(|scope| -> Result<()> {
        let mut tasks = Vec::new();
        for (manifest, cache) in inputs {
            let (start, options) = (&start, &options);
            tasks.push(scope.spawn(move || {
                start.wait();
                fetch_sources_with_options(&manifest, cache, options)
            }));
        }
        for task in tasks {
            task.join().expect("writer panicked")?;
        }
        Ok(())
    })?;

    let sources = SourcesLock::load(&lock)?.sources;
    assert_eq!(sources.len(), 10);
    for (offset, cache) in caches.iter().enumerate() {
        let registry = load_source_state_registry(cache)?;
        assert_eq!(registry.sources.len(), 5);
        for (i, state) in registry.sources.iter().enumerate() {
            let index = 2 * i + offset;
            assert_eq!(state.source_id, format!("source-{index}"));
            assert_eq!(fs::read_to_string(&state.local_path)?, index.to_string());
            assert_eq!(sources[index].source_id, state.source_id);
            assert_eq!(sources[index].sha256, state.sha256);
        }
    }
    let mut previous = String::new();
    reader.read_to_string(&mut previous)?;
    assert_eq!(previous, initial);
    drop(reader);
    fs::remove_dir_all(root)?;
    Ok(())
}
