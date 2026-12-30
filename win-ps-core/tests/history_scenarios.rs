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
