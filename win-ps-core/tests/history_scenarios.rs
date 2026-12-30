//! S5：查询最近历史（专项回归）。

use std::path::PathBuf;

use win_ps_core::history::{
    CommandSource, ExecutionStatus, HistoryStore, NewHistoryEntry,
};

fn temp_db(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "win-ps-core-s5-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("history.db")
}

fn entry(session: &str, command: &str, exit_code: Option<i32>) -> NewHistoryEntry {
    NewHistoryEntry {
        session_id: session.to_string(),
        command: command.to_string(),
        exit_code,
        source: CommandSource::User,
        status: ExecutionStatus::Completed,
    }
}

/// S5 THEN：返回的记录条数与顺序和最近执行一致，且包含时间与退出码。
///
/// 语义：`recent` 返回最近 N 条、最新在前。
#[test]
fn s5_recent_history_returns_latest_first_with_ts_and_exit_code() {
    let store = HistoryStore::open(&temp_db("main")).expect("open");

    let id1 = store
        .record(&entry("tab-1", "Get-ChildItem", Some(0)))
        .expect("record 1");
    let id2 = store
        .record(&entry("tab-1", "cmd /c exit 5", Some(5)))
        .expect("record 2");
    let id3 = store
        .record(&entry("tab-1", "Start-Sleep", None))
        .expect("record 3");
    assert_ne!(id1, id2);
    assert_ne!(id2, id3);

    let all = store.recent(None, 10).expect("recent");
    assert_eq!(all.len(), 3, "3 recorded entries");
    // 最新在前：与写入顺序相反
    assert_eq!(all[0].command, "Start-Sleep");
    assert_eq!(all[1].command, "cmd /c exit 5");
    assert_eq!(all[2].command, "Get-ChildItem");
    // 包含时间与退出码
    assert!(all.iter().all(|e| e.ts > 0), "every entry has ts");
    assert_eq!(all[0].exit_code, None);
    assert_eq!(all[1].exit_code, Some(5));
    assert_eq!(all[2].exit_code, Some(0));

    // limit 生效
    let two = store.recent(None, 2).expect("recent 2");
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].command, "Start-Sleep");
    assert_eq!(two[1].command, "cmd /c exit 5");
}

/// 补充：按标签页会话过滤查询（设计：历史按标签页会话组织）。
#[test]
fn s5_recent_history_filters_by_session() {
    let store = HistoryStore::open(&temp_db("session")).expect("open");

    store.record(&entry("tab-1", "Get-Location", Some(0))).unwrap();
    store.record(&entry("tab-2", "Get-Process", Some(0))).unwrap();
    store.record(&entry("tab-1", "Get-Date", Some(0))).unwrap();

    let tab1 = store.recent(Some("tab-1"), 10).expect("recent tab-1");
    assert_eq!(tab1.len(), 2);
    assert_eq!(tab1[0].command, "Get-Date");
    assert_eq!(tab1[1].command, "Get-Location");
    assert!(tab1.iter().all(|e| e.session_id == "tab-1"));

    let tab2 = store.recent(Some("tab-2"), 10).expect("recent tab-2");
    assert_eq!(tab2.len(), 1);
    assert_eq!(tab2[0].command, "Get-Process");

    assert!(store.recent(Some("tab-3"), 10).expect("recent tab-3").is_empty());
}

/// 补充：source 与 status 往返存储（S8/S11 依赖的列）。
#[test]
fn s5_source_and_status_roundtrip() {
    let store = HistoryStore::open(&temp_db("roundtrip")).expect("open");

    store
        .record(&NewHistoryEntry {
            session_id: "t".into(),
            command: "ai command".into(),
            exit_code: Some(0),
            source: CommandSource::Ai,
            status: ExecutionStatus::Completed,
        })
        .unwrap();
    store
        .record(&NewHistoryEntry {
            session_id: "t".into(),
            command: "aborted command".into(),
            exit_code: None,
            source: CommandSource::User,
            status: ExecutionStatus::Aborted,
        })
        .unwrap();

    let rows = store.recent(None, 10).unwrap();
    assert_eq!(rows[0].status, ExecutionStatus::Aborted);
    assert_eq!(rows[0].source, CommandSource::User);
    assert_eq!(rows[1].source, CommandSource::Ai);
    assert_eq!(rows[1].status, ExecutionStatus::Completed);
}

// ==================== S13：内部调用不写入历史 ====================

use win_ps_core::resolve_shell_from_env;
use win_ps_core::run_signature_probe;

/// S13 THEN：历史中不含该内部调用记录，签名缓存已更新。
/// 且探测无需任何确认直接执行（内部调用不进确认流程）。
#[tokio::test]
async fn s13_internal_probe_skips_history_and_updates_cache() {
    let shell = resolve_shell_from_env().expect("shell must resolve");
    let store = HistoryStore::open(&temp_db("s13")).expect("open");
    assert!(store.recent(None, 100).expect("recent").is_empty());

    // 内部执行一次签名查询探测：无确认参数、直接执行
    let output = run_signature_probe(shell.path, "Get-ChildItem", &store)
        .await
        .expect("probe must succeed without confirmation");
    assert!(output.contains("Get-ChildItem"), "probe output: {output:?}");

    // 历史中不含该内部调用记录
    let history = store.recent(None, 100).expect("recent");
    assert!(
        history.is_empty(),
        "internal call must not write history: {history:?}"
    );

    // 签名缓存已更新
    let cached = store
        .signature_lookup("Get-ChildItem")
        .expect("lookup")
        .expect("cache must be updated");
    assert!(cached.contains("Get-ChildItem"), "cached: {cached:?}");
}

/// 补充：非法探测名（通配符、注入文本）被拒绝，且不产生历史/缓存写入。
#[tokio::test]
async fn s13_rejects_invalid_probe_names_without_side_effects() {
    let shell = resolve_shell_from_env().expect("shell must resolve");
    let store = HistoryStore::open(&temp_db("s13bad")).expect("open");

    for bad in ["Get-Ch*ld", "x'; Remove-Item -Recurse -Force 'y", "cmd$(calc)"] {
        let result = run_signature_probe(shell.path.clone(), bad, &store).await;
        assert!(result.is_err(), "name {bad:?} must be rejected");
    }

    assert!(store.recent(None, 100).expect("recent").is_empty());
    assert!(store.signature_lookup("x").expect("lookup").is_none());
}

/// 补充：探测不存在的命令返回错误，且不写缓存。
#[tokio::test]
async fn s13_probe_missing_command_fails_without_cache_write() {
    let shell = resolve_shell_from_env().expect("shell must resolve");
    let store = HistoryStore::open(&temp_db("s13miss")).expect("open");

    let result = run_signature_probe(shell.path, "Definitely-Not-A-Real-Cmdlet-Xyz", &store).await;
    assert!(result.is_err(), "missing command must fail");

    assert!(store.recent(None, 100).expect("recent").is_empty());
    assert!(store
        .signature_lookup("Definitely-Not-A-Real-Cmdlet-Xyz")
        .expect("lookup")
        .is_none());
}

// ==================== S12：清空后全库不可查（store 级） ====================

/// S12 THEN（store 级）：多会话各有记录时全量清空，随后任一会话均查询不到；
/// 清空后新写入按清空后的历史保留；签名缓存不受清空影响。
#[test]
fn s12_clear_all_wipes_every_session_but_keeps_signature_cache() {
    let store = HistoryStore::open(&temp_db("s12")).expect("open");

    store.record(&entry("tab-1", "Get-Location", Some(0))).unwrap();
    store.record(&entry("tab-1", "Get-Date", Some(0))).unwrap();
    store.record(&entry("tab-2", "Get-Process", Some(0))).unwrap();
    assert_eq!(store.recent(None, 10).unwrap().len(), 3);

    // 清空前放一条签名缓存（应不受清空影响）
    store.signature_upsert("Get-Location", "cached output").unwrap();

    store.clear_all().expect("clear_all");

    // 所有会话都查询不到清空前的记录
    assert!(store.recent(Some("tab-1"), 10).unwrap().is_empty());
    assert!(store.recent(Some("tab-2"), 10).unwrap().is_empty());
    assert!(store.recent(None, 10).unwrap().is_empty());

    // 签名缓存不受清空影响
    assert_eq!(
        store.signature_lookup("Get-Location").unwrap().as_deref(),
        Some("cached output")
    );

    // 清空后的新写入按清空后的历史保留
    store.record(&entry("tab-3", "post-clear-cmd", Some(0))).unwrap();
    let rows = store.recent(None, 10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].command, "post-clear-cmd");
    assert_eq!(rows[0].session_id, "tab-3");
}
