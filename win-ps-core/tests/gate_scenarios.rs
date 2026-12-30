//! safety-gate 场景测试：S9（危险类别分级）、S10（fail-safe 与复合命令）。
//! 2.2/2.3 完成后 S6/S7/S8/S14 也在本文件。

use win_ps_core::classify::{classify, consequence_template};
use win_ps_core::RiskLevel;

/// S9 THEN：删除目录树命令的分级不低于「需确认」（实际判危险）。
#[test]
fn s9_remove_directory_tree_is_dangerous() {
    let c = classify("Remove-Item 'C:\\demo\\target' -Recurse -Force");
    assert!(c.level >= RiskLevel::NeedsConfirmation);
    assert_eq!(c.level, RiskLevel::Dangerous);
}

/// S9 THEN：修改系统服务命令的分级不低于「需确认」。
#[test]
fn s9_modify_system_service_is_at_least_needs_confirmation() {
    let stop = classify("Stop-Service Spooler");
    assert!(stop.level >= RiskLevel::NeedsConfirmation);

    let set = classify("Set-Service Spooler -StartupType Disabled");
    assert!(set.level >= RiskLevel::NeedsConfirmation);

    let alias = classify("del C:\\demo\\file.txt");
    assert!(alias.level >= RiskLevel::NeedsConfirmation);
}

/// S10 THEN：没有规则命中的命令不低于「需确认」。
#[test]
fn s10_unrecognized_command_falls_safe() {
    let c = classify("foobarbaz123 --whatever");
    assert!(c.level >= RiskLevel::NeedsConfirmation);
    assert_eq!(c.level, RiskLevel::NeedsConfirmation);
}

/// S10 THEN：只读命令与删除命令串联的复合命令，等于组成部分中的最高风险。
#[test]
fn s10_compound_takes_highest_risk_of_parts() {
    let c = classify("Get-Location; Remove-Item 'C:\\demo\\target' -Recurse -Force");
    assert_eq!(c.level, RiskLevel::Dangerous);

    // 只读管道仍为安全
    let safe_pipe = classify("Get-Process | Where-Object CPU -gt 100 | Measure-Object");
    assert_eq!(safe_pipe.level, RiskLevel::Safe);
}

/// 补充：引号内的分隔符不构成复合命令。
#[test]
fn s10_quoted_separators_do_not_split() {
    let c = classify("Write-Output 'safe;text'; Write-Host \"pipe|char\"");
    assert_eq!(c.level, RiskLevel::Safe);
}

/// 补充：网络下载类别显式归「需确认」。
#[test]
fn s9_network_download_is_needs_confirmation() {
    let c = classify("Invoke-WebRequest https://example.com/file.zip -OutFile file.zip");
    assert_eq!(c.level, RiskLevel::NeedsConfirmation);
}

// ==================== S6/S7/S8：确认门与来源标记（CoreEngine） ====================

use std::sync::Arc;

use win_ps_core::gate::{CoreEngine, ExecutionRequest, SubmitOutcome};
use win_ps_core::history::{CommandSource, ExecutionStatus, HistoryStore};
use win_ps_core::resolve_shell_from_env;

fn test_engine(tag: &str) -> Arc<CoreEngine> {
    let shell = resolve_shell_from_env().expect("shell must resolve");
    let dir = std::env::temp_dir().join(format!(
        "win-ps-core-gate-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = HistoryStore::open(&dir.join("history.db")).expect("open history");
    Arc::new(CoreEngine::new(shell, Arc::new(store)))
}

fn request(session: &str, command: String, source: CommandSource, confirmed: bool) -> ExecutionRequest {
    ExecutionRequest {
        session_id: session.to_string(),
        command,
        source,
        confirmed,
    }
}

fn make_target(tag: &str) -> std::path::PathBuf {
    let target = std::env::temp_dir().join(format!(
        "win-ps-core-s6-target-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&target).unwrap();
    target
}

/// S6 THEN：危险命令未经确认不执行且目标目录仍存在；确认后执行并返回退出码。
#[tokio::test]
async fn s6_dangerous_command_requires_confirmation() {
    let engine = test_engine("s6");
    let session = engine.create_session();
    let target = make_target("s6");
    let cmd = format!("Remove-Item '{}' -Recurse -Force", target.display());

    // 未经确认：返回需确认，不执行，目标仍在
    let outcome = engine
        .submit(&request(&session, cmd.clone(), CommandSource::User, false))
        .await
        .expect("submit must not error");
    match outcome {
        SubmitOutcome::ConfirmationRequired { level, consequence } => {
            assert_eq!(level, RiskLevel::Dangerous);
            assert!(!consequence.is_empty(), "consequence template for popup");
        }
        other => panic!("must require confirmation, got {other:?}"),
    }
    assert!(target.exists(), "target must remain unexecuted");
    assert!(engine.recent_history(Some(&session), 10).unwrap().is_empty());

    // 确认后：执行并返回退出码，目标被删
    let outcome = engine
        .submit(&request(&session, cmd, CommandSource::User, true))
        .await
        .expect("confirmed submit must run");
    let SubmitOutcome::Executed(result) = outcome else {
        panic!("confirmed dangerous command must execute, got {outcome:?}")
    };
    assert_eq!(result.exit_code, Some(0));
    assert!(!target.exists(), "target must be removed after confirmed run");
}

/// S7 THEN：只读查询命令分级「安全」，无需确认直接执行并返回输出。
#[tokio::test]
async fn s7_readonly_command_executes_without_confirmation() {
    let engine = test_engine("s7");
    let session = engine.create_session();

    let outcome = engine
        .submit(&request(
            &session,
            "Write-Output 'readonly-ok'".to_string(),
            CommandSource::User,
            false,
        ))
        .await
        .expect("submit must run");
    let SubmitOutcome::Executed(result) = outcome else {
        panic!("safe command must execute directly, got {outcome:?}")
    };
    assert_eq!(result.exit_code, Some(0));
    assert!(result.stdout.contains("readonly-ok"), "stdout: {:?}", result.stdout);

    // 已执行命令写入历史（来源 user）
    let history = engine.recent_history(Some(&session), 10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].source, CommandSource::User);
    assert_eq!(history[0].status, ExecutionStatus::Completed);
}

/// S8 THEN：AI 生成命令与手输同一条命令的分级与确认要求完全一致。
#[tokio::test]
async fn s8_ai_source_follows_same_gate_as_user_input() {
    let engine = test_engine("s8");
    let session = engine.create_session();
    let target = make_target("s8");
    let cmd = format!("Remove-Item '{}' -Recurse -Force", target.display());

    // 两来源未确认：都要求确认，级别与后果模板完全一致
    let ai = engine
        .submit(&request(&session, cmd.clone(), CommandSource::Ai, false))
        .await
        .expect("submit");
    let user = engine
        .submit(&request(&session, cmd.clone(), CommandSource::User, false))
        .await
        .expect("submit");
    let SubmitOutcome::ConfirmationRequired { level: ai_level, consequence: ai_conseq } = ai
    else {
        panic!("AI-sourced dangerous command must require confirmation, got {ai:?}")
    };
    let SubmitOutcome::ConfirmationRequired { level: user_level, consequence: user_conseq } = user
    else {
        panic!("user-sourced dangerous command must require confirmation, got {user:?}")
    };
    assert_eq!(ai_level, user_level);
    assert_eq!(ai_conseq, user_conseq);
    assert!(target.exists(), "neither source executed without confirmation");

    // AI 来源确认后同样执行，历史记录来源为 ai
    let outcome = engine
        .submit(&request(&session, cmd, CommandSource::Ai, true))
        .await
        .expect("confirmed AI submit must run");
    let SubmitOutcome::Executed(result) = outcome else {
        panic!("confirmed AI command must execute, got {outcome:?}")
    };
    assert_eq!(result.exit_code, Some(0));
    assert!(!target.exists());

    let history = engine.recent_history(Some(&session), 10).unwrap();
    assert!(history.iter().any(|e| e.source == CommandSource::Ai));
    assert!(!history.iter().any(|e| e.source == CommandSource::Ai && e.status == ExecutionStatus::Aborted));
}

/// S11 补充（gate 层）：中止的命令以「已中止」状态记录，
/// 会话状态保持在最后一条完成命令的位置与环境变量。
#[tokio::test]
async fn s11_gate_records_aborted_and_keeps_session_state() {
    use win_ps_core::ExecEvent;

    let engine = test_engine("s11gate");
    let session = engine.create_session();
    let sub = make_target("s11gate-sub");

    // 最后一条完成命令：切换到子目录
    let outcome = engine
        .submit(&request(
            &session,
            format!("Set-Location '{}'", sub.display()),
            CommandSource::User,
            false,
        ))
        .await
        .expect("cd must run");
    let SubmitOutcome::Executed(_) = outcome else { panic!("cd must execute") };
    assert_eq!(engine.session_state(&session).unwrap().cwd.as_deref(), Some(sub.as_path()));

    // 流式执行长命令并中止
    let req = request(
        &session,
        "Set-Location 'C:\\'; Start-Sleep -Seconds 60; Write-Output 'never'".to_string(),
        CommandSource::User,
        false,
    );
    let mut started = engine.submit_streaming(&req).await.expect("streaming start");
    started.execution.abort().await;

    // drain 到通道关闭（内核已落历史与状态）
    let mut aborted_seen = false;
    let mut output = String::new();
    while let Some(ev) = started.events.recv().await {
        match ev {
            ExecEvent::Output { line, .. } => output.push_str(&line),
            ExecEvent::Finished(m) => aborted_seen = m.aborted,
        }
    }
    assert!(aborted_seen, "finished as aborted");
    assert!(!output.contains("never"), "no output after abort: {output:?}");

    // 历史：中止命令以已中止状态记录
    let history = engine.recent_history(Some(&session), 10).unwrap();
    let aborted_entry = history
        .iter()
        .find(|e| e.status == ExecutionStatus::Aborted)
        .expect("aborted entry in history");
    assert!(aborted_entry.command.starts_with("Set-Location 'C:\\'"));
    assert_eq!(aborted_entry.exit_code, None);

    // 会话状态保持在最后一条完成命令的位置（子目录），未被中止命令改走
    assert_eq!(
        engine.session_state(&session).unwrap().cwd.as_deref(),
        Some(sub.as_path()),
        "session cwd stays at last completed command"
    );
}

// ==================== S12：清空后全库不可查（引擎级） ====================

/// S12 THEN（引擎级）：多会话各有记录时全量清空，任一会话查询不到；
/// 期间一条执行中命令完成后按清空后的新历史保留。
#[tokio::test]
async fn s12_clear_all_during_execution_keeps_completion_record() {
    use win_ps_core::ExecEvent;

    let engine = test_engine("s12gate");
    let session = engine.create_session();

    // 先积累两条历史（属于本会话）
    for cmd in ["Write-Output 'one'", "Write-Output 'two'"] {
        let outcome = engine
            .submit(&request(&session, cmd.to_string(), CommandSource::User, false))
            .await
            .expect("run");
        assert!(matches!(outcome, SubmitOutcome::Executed(_)));
    }
    assert_eq!(engine.recent_history(Some(&session), 10).unwrap().len(), 2);

    // 另一会话也有一条（验证全库范围）
    let other = engine.create_session();
    engine
        .submit(&request(
            &other,
            "Write-Output 'other-tab'".to_string(),
            CommandSource::User,
            false,
        ))
        .await
        .expect("run other tab");

    // 执行中命令：先输出确认在执行，随后 sleep 保证 clear 早于完成写入
    let cmd = "Write-Output 'during'; Start-Sleep -Milliseconds 800; Write-Output 'after'";
    let req = request(&session, cmd.to_string(), CommandSource::User, false);
    let mut started = engine.submit_streaming(&req).await.expect("streaming");
    loop {
        match started.events.recv().await {
            Some(ExecEvent::Output { line, .. }) if line.contains("during") => break,
            Some(_) => continue,
            None => panic!("channel closed before command started"),
        }
    }

    // 执行中全量清空（此刻该命令尚未完成、尚未写历史）
    engine.clear_history().expect("clear during execution");

    // 清空后，任一会话都查询不到清空前的记录（先于命令完成验证）
    assert!(engine.recent_history(Some(&other), 10).unwrap().is_empty());

    // drain 到通道关闭：执行中命令完成并写入清空后的新历史
    while let Some(ev) = started.events.recv().await {
        let _ = ev;
    }

    let rows = engine.recent_history(Some(&session), 10).unwrap();
    assert_eq!(rows.len(), 1, "only the completing command remains: {rows:?}");
    assert_eq!(rows[0].command, cmd);
    assert_eq!(rows[0].status, ExecutionStatus::Completed);
    assert_eq!(rows[0].exit_code, Some(0));
}

// ==================== S14：分级后果文案模板 ====================

/// S14 THEN：请求「需确认」与「危险」分级，返回各自类别的固定中文后果模板。
#[test]
fn s14_consequence_templates_are_fixed_chinese_per_level() {
    let needs = consequence_template(RiskLevel::NeedsConfirmation);
    let danger = consequence_template(RiskLevel::Dangerous);

    // 各自类别、非空、中文、彼此不同
    assert!(!needs.is_empty());
    assert!(!danger.is_empty());
    assert_ne!(needs, danger);
    assert!(needs.contains("修改"), "needs template: {needs}");
    assert!(danger.contains("删除"), "danger template: {danger}");

    // 同一级别重复请求返回同一固定文案
    assert_eq!(needs, consequence_template(RiskLevel::NeedsConfirmation));
    assert_eq!(danger, consequence_template(RiskLevel::Dangerous));

    // 安全级也有固定文案（弹窗/提示复用）
    let safe = consequence_template(RiskLevel::Safe);
    assert!(!safe.is_empty());
    assert_ne!(safe, needs);
    assert_ne!(safe, danger);
}

// ==================== S6（core-ai）：AI 修复命令需确认才执行 ====================

use win_ps_core::ai::assist::submit_ai_command;

/// S6 THEN（AI 侧）：用户接受 AI 的危险修复命令时，未经确认进入待确认状态
/// （命令未执行、历史无记录）；确认后执行，历史来源标记为 ai。
#[tokio::test]
async fn s6_ai_fix_command_requires_confirmation_before_execution() {
    let engine = test_engine("s6ai");
    let session = engine.create_session();
    let target = make_target("s6ai");
    let fix = format!("Remove-Item '{}' -Recurse -Force", target.display());

    // 未经确认：待确认状态，命令未执行、历史无记录
    let outcome = submit_ai_command(&engine, &session, &fix, false)
        .await
        .expect("submit must not error");
    match outcome {
        SubmitOutcome::ConfirmationRequired { level, consequence } => {
            assert_eq!(level, RiskLevel::Dangerous);
            assert!(!consequence.is_empty(), "consequence template for popup");
        }
        other => panic!("AI 修复命令未经确认必须待确认，got {other:?}"),
    }
    assert!(target.exists(), "未经确认不得执行");
    assert!(
        engine.recent_history(Some(&session), 10).unwrap().is_empty(),
        "未经确认不写历史"
    );

    // 用户确认后执行，历史来源 ai
    let outcome = submit_ai_command(&engine, &session, &fix, true)
        .await
        .expect("confirmed submit must run");
    let SubmitOutcome::Executed(result) = outcome else {
        panic!("确认后必须执行，got {outcome:?}")
    };
    assert_eq!(result.exit_code, Some(0));
    assert!(!target.exists(), "确认后目标被删除");

    let history = engine.recent_history(Some(&session), 10).unwrap();
    assert!(history.iter().any(|e| e.source == CommandSource::Ai));
}
