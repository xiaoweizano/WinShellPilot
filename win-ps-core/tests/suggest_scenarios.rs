//! S9：查询命令签名返回说明与参数（专项回归，经执行内核 + SQLite 缓存）。
//! S12：外部工具与用户历史候选（专项回归）。

use std::path::PathBuf;

use win_ps_core::history::{
    CommandSource, ExecutionStatus, HistoryStore, NewHistoryEntry,
};
use win_ps_core::resolve_shell_from_env;
use win_ps_core::suggest::{
    external_tool_candidates, history_candidates, query_signature, SuggestionSource,
};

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

fn temp_db(tag: &str) -> PathBuf {
    temp_dir(tag).join("history.db")
}

fn entry(session: &str, command: &str) -> NewHistoryEntry {
    NewHistoryEntry {
        session_id: session.to_string(),
        command: command.to_string(),
        exit_code: Some(0),
        source: CommandSource::User,
        status: ExecutionStatus::Completed,
    }
}

/// S9 THEN：查询内置命令返回说明与参数列表；探测结果写入 SQLite 签名缓存；
/// 第二次查询命中缓存（用无效 shell 路径也能返回，证明未再启动进程）；
/// 内部探测不写入命令历史（内部调用旁路）。
#[tokio::test]
async fn s9_signature_query_returns_synopsis_and_parameters_and_uses_cache() {
    let store = HistoryStore::open(&temp_db("s9")).expect("open store");
    let shell = resolve_shell_from_env().expect("shell must resolve in test env");

    let first = query_signature(shell.path.clone(), "Get-Process", &store)
        .await
        .expect("query must succeed");
    assert!(
        !first.synopsis.is_empty(),
        "说明必须非空：{:?}",
        first.synopsis
    );
    let param_names: Vec<&str> = first.parameters.iter().map(|p| p.name.as_str()).collect();
    assert!(
        param_names.contains(&"Name"),
        "参数列表须含 Name：{param_names:?}"
    );
    assert!(!first.from_cache, "首次查询是动态探测");
    assert_eq!(first.name, "Get-Process");

    // 探测结果已写入签名缓存
    assert!(
        store.signature_lookup("Get-Process").unwrap().is_some(),
        "探测结果必须写入 signature_cache"
    );

    // 内部调用旁路：签名查询不写入命令历史
    assert!(
        store.recent(None, 10).unwrap().is_empty(),
        "内部探测不得写入命令历史"
    );

    // 第二次查询命中缓存：无效 shell 路径也能返回（证明未再启动进程）
    let bogus = shell.path.parent().unwrap().join("no-such-shell.exe");
    let second = query_signature(bogus, "Get-Process", &store)
        .await
        .expect("cache hit must succeed");
    assert!(second.from_cache, "第二次查询必须命中缓存");
    assert_eq!(second.name, first.name);
    assert_eq!(second.synopsis, first.synopsis);
    assert_eq!(second.parameters.len(), first.parameters.len());
}

/// S12 THEN：输入外部工具（git）的子命令前缀与曾执行过的命令前缀，
/// 分别返回外部工具候选与历史命令候选。
#[test]
fn s12_external_tool_and_history_candidates() {
    // 外部工具：git 子命令前缀
    let ext = external_tool_candidates("git st", 10);
    assert!(
        ext.iter()
            .any(|s| s.text == "git status" && s.source == SuggestionSource::ExternalTool),
        "git st 应命中 git status：{ext:?}"
    );

    // 用户历史：曾执行过的命令按前缀提示
    let store = HistoryStore::open(&temp_db("s12")).expect("open store");
    store.record(&entry("t", "Get-Process -Name explorer")).unwrap();
    store.record(&entry("t", "git status")).unwrap();

    let hist = history_candidates(&store, "Get-Pro", 10).expect("history query");
    assert!(
        hist.iter().any(|s| s.text == "Get-Process -Name explorer"
            && s.source == SuggestionSource::History),
        "历史候选：{hist:?}"
    );
    assert!(history_candidates(&store, "git s", 10).unwrap().iter().any(|s| s.text == "git status"));
    // 空前缀不提示历史
    assert!(history_candidates(&store, "", 10).unwrap().is_empty());
}
