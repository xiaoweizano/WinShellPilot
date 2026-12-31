//! S10：设置保存与读回（专项回归）。

mod common;

use common::temp_dir;
use win_ps_core::settings::{AppSettings, SettingsStore};

/// S10 THEN：保存 provider、模型名、代理与自定义 base URL 后重新读取，读回
/// 与保存值一致；「已完成引导」标记在同一存储中可读写。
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
        base_url: Some("https://api.example.com/v1".into()),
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

/// 补充：旧版设置文件（没有 base_url 字段）仍可读取，base_url 按默认 None。
#[test]
fn s10_settings_without_base_url_field_loads_with_default() {
    let dir = temp_dir("s10-legacy");
    let path = dir.join("settings.json");
    std::fs::write(
        &path,
        r#"{"provider":"deepseek","model":null,"proxy":null,"onboarded":true}"#,
    )
    .unwrap();
    let store = SettingsStore::open(&path);
    let settings = store.load().expect("旧版设置文件应可读取");
    assert_eq!(settings.provider.as_deref(), Some("deepseek"));
    assert_eq!(settings.base_url, None, "缺失的 base_url 按默认 None");
    assert!(settings.onboarded);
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
