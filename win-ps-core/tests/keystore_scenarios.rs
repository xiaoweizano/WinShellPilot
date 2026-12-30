//! S1：key 加密落盘且读回可用（基础回归）。

use std::path::PathBuf;

use win_ps_core::keystore::{ApiKeyStore, StoredKey};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "win-ps-core-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// S1 THEN：存储文件中不含该 key 的明文，读取接口返回的 key 与保存值一致。
#[test]
fn s1_key_encrypted_at_rest_and_readable() {
    let dir = temp_dir("s1");
    let path = dir.join("ai.key.bin");
    let store = ApiKeyStore::open(&path);

    store.save("deepseek", "sk-secret-abc123").expect("save");

    let raw = std::fs::read(&path).expect("read stored file");
    assert!(
        !contains(&raw, b"sk-secret-abc123"),
        "存储文件不得含 key 明文"
    );
    assert!(
        !contains(&raw, b"deepseek"),
        "存储文件不得含 provider 明文"
    );

    let loaded = store.load().expect("load").expect("some");
    assert_eq!(
        loaded,
        StoredKey {
            provider: "deepseek".into(),
            key: "sk-secret-abc123".into(),
        }
    );
}

/// 补充：未保存时读取返回 None；clear 后同样返回 None；空 key 拒绝保存。
#[test]
fn s1_missing_file_returns_none_and_clear_removes() {
    let dir = temp_dir("s1-clear");
    let store = ApiKeyStore::open(dir.join("ai.key.bin"));

    assert!(store.load().expect("load missing must be None").is_none());

    store.save("openai", "sk-1").unwrap();
    assert!(store.load().unwrap().is_some());

    store.clear().unwrap();
    assert!(store.load().unwrap().is_none());

    assert!(store.save("openai", "").is_err(), "空 key 拒绝保存");
    assert!(store.save("", "sk-1").is_err(), "空 provider 拒绝保存");
}
