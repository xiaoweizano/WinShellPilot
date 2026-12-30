//! S1：执行单条命令返回输出与退出码（基础回归）。
//! S11：中止执行中的命令（专项回归）。

use std::collections::HashMap;
use std::time::Duration;

use win_ps_core::executor::{spawn_execution, ExecEvent, SpawnSpec};
use win_ps_core::resolve_shell_from_env;

fn spec(command: &str) -> SpawnSpec {
    let shell = resolve_shell_from_env().expect("shell must resolve in test env");
    SpawnSpec {
        shell_path: shell.path,
        command: command.to_string(),
        cwd: None,
        env_delta: HashMap::new(),
        probe: None,
    }
}

/// S1 THEN：返回的输出包含该文本，退出码与命令实际退出码一致。
///
/// 1.2 阶段先用 ASCII 文本；中文显示由 1.4 编码适配（UTF-8 强制）保证，
/// 完成后在此补充中文文本断言。
#[tokio::test]
async fn s1_execute_returns_output_and_exit_code() {
    let handle = spawn_execution(spec("Write-Output 'engine-output-hello'; exit 5"))
        .await
        .expect("spawn must succeed");
    let result = handle.collect().await;

    assert!(!result.aborted);
    assert!(
        result.stdout.contains("engine-output-hello"),
        "stdout: {:?}",
        result.stdout
    );
    assert_eq!(result.exit_code, Some(5), "exit code must match `exit 5`");
}

/// S1 补充：成功命令退出码为 0。
#[tokio::test]
async fn s1_success_command_exits_zero() {
    let handle = spawn_execution(spec("Write-Output 'done'"))
        .await
        .expect("spawn must succeed");
    let result = handle.collect().await;

    assert_eq!(result.exit_code, Some(0));
    assert!(result.stdout.contains("done"));
}

/// S11 THEN：进程结束、不再有后续输出，命令以已中止标注，且退出码为空。
#[tokio::test]
async fn s11_abort_stops_process_and_marks_aborted() {
    let mut handle = spawn_execution(spec(
        "Write-Output 'started'; Start-Sleep -Seconds 60; Write-Output 'after-sleep-never'",
    ))
    .await
    .expect("spawn must succeed");

    // 等到首行输出，确认命令已在执行；已消费的行保留参与最终断言
    let mut seen_before_abort = String::new();
    loop {
        match handle.events().recv().await {
            Some(ExecEvent::Output { line, .. }) => {
                seen_before_abort.push_str(&line);
                if line.contains("started") {
                    break;
                }
            }
            Some(other) => panic!("unexpected event before first output: {other:?}"),
            None => panic!("stream closed before output"),
        }
    }

    handle.abort().await;

    // 手动 drain 到通道关闭：Finished 之后不应再有残余输出
    let mut stdout = String::new();
    let mut meta = None;
    while let Some(event) = handle.events().recv().await {
        match event {
            ExecEvent::Output { line, .. } => stdout.push_str(&line),
            ExecEvent::Finished(m) => meta = Some(m),
        }
    }
    let all_output = format!("{seen_before_abort}\n{stdout}");
    let meta = meta.expect("must receive Finished");

    assert!(meta.aborted, "must be marked aborted");
    assert_eq!(meta.exit_code, None, "aborted command has no exit code");
    assert!(all_output.contains("started"), "output: {all_output:?}");
    assert!(
        !all_output.contains("after-sleep-never"),
        "no output after abort: {all_output:?}"
    );
    assert!(meta.duration < Duration::from_secs(30), "abort must be immediate");
}
