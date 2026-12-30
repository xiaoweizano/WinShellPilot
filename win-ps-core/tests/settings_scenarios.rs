//! S10：设置保存与读回（专项回归）。

use std::path::PathBuf;

use win_ps_core::settings::{AppSettings, SettingsStore};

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

/// S10 THEN：保存 provider、模型名与代理设置后重新读取，读回与保存值一致；
/// 「已完成引导」标记在同一存储中可读写。
#[test]
fn s10_settings_save_and_readback() {
    let dir = temp_dir("s10");
    let path = dir.join("settings.json");
    let store = SettingsStore::open(&path);

    // 文件不存在 → 默认值
    assert_eq!(store.load().expect("load"), AppSettings::default());

    let settings = AppSettings {
        provider: Some("deepseek".into()),
        model: Some("deepseek-chat".into()),
        proxy: Some("http://127.0.0.1:7890".into()),
        onboarded: true,
    };
    store.save(&settings).expect("save");
    assert_eq!(store.load().expect("readback"), settings);

    // 「已完成引导」标记在同一存储中可读写
    let mut updated = store.load().unwrap();
    updated.onboarded = false;
    store.save(&updated).unwrap();
    assert!(!store.load().unwrap().onboarded);

    // 非 key 设置为明文 JSON（key 才走 DPAPI）
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"provider\": \"deepseek\""), "明文 JSON：{raw}");
}

/// 补充：损坏的设置文件报错而非静默重置。
#[test]
fn s10_corrupted_file_is_error() {
    let dir = temp_dir("s10-bad");
    let path = dir.join("settings.json");
    std::fs::write(&path, "{ not json").unwrap();
    let store = SettingsStore::open(&path);
    assert!(store.load().is_err(), "损坏文件必须报错");
}
