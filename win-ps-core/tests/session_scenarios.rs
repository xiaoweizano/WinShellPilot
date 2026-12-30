//! S2：工作目录与环境变量跨命令保持（基础回归）。

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use win_ps_core::executor::{spawn_execution, SpawnSpec};
use win_ps_core::probe;
use win_ps_core::{resolve_shell_from_env, SessionState};

fn scenario_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "win-ps-core-s2-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn spec_with(
    shell_path: PathBuf,
    command: String,
    cwd: Option<PathBuf>,
    env_delta: HashMap<String, String>,
    probe: Option<win_ps_core::SharedCapture>,
) -> SpawnSpec {
    SpawnSpec {
        shell_path,
        command,
        cwd,
        env_delta,
        probe,
    }
}

/// S2 THEN：显示的位置是该子目录，环境变量值与设置一致。
///
/// 第 1 条命令切换子目录并设置环境变量（内核捕获状态增量），
/// 第 2 条命令不重复设置，由内核注入上一条捕获的状态。
#[tokio::test]
async fn s2_cwd_and_env_persist_across_commands() {
    let shell = resolve_shell_from_env().expect("shell must resolve");
    let root = scenario_dir("root");
    let sub = root.join("sub-dir");
    fs::create_dir_all(&sub).unwrap();

    // 父进程环境基线（注入起点）
    let baseline: HashMap<String, String> = std::env::vars().collect();
    let mut state = SessionState::default();

    // 第 1 条：切换到子目录并设置环境变量
    let capture = probe::new_capture();
    let command1 = format!("Set-Location '{}'; $env:WPS2VAR='wp-value-42'", sub.display());
    let spec1 = spec_with(shell.path.clone(), command1, None, HashMap::new(), Some(capture.clone()));
    let result1 = spawn_execution(spec1).await.expect("spawn").collect().await;
    assert_eq!(result1.exit_code, Some(0), "stderr: {:?}", result1.stderr);

    let captured1 = capture.lock().unwrap().clone();
    probe::apply_to_state(&mut state, &captured1, &baseline).expect("probe must parse");
    assert_eq!(state.cwd.as_deref(), Some(sub.as_path()), "cwd captured");
    assert_eq!(
        state.env_delta.get("WPS2VAR").map(String::as_str),
        Some("wp-value-42"),
        "env delta captured: {:?}",
        state.env_delta
    );

    // 第 2 条：注入会话状态，显示当前位置与环境变量（不再做任何设置）
    let capture2 = probe::new_capture();
    let command2 =
        "Write-Output ('CWD=' + (Get-Location).Path); Write-Output ('VAR=' + $env:WPS2VAR)".to_string();
    let spec2 = spec_with(
        shell.path.clone(),
        command2,
        state.cwd.clone(),
        state.env_delta.clone(),
        Some(capture2.clone()),
    );
    let result2 = spawn_execution(spec2).await.expect("spawn").collect().await;
    assert_eq!(result2.exit_code, Some(0), "stderr: {:?}", result2.stderr);

    assert!(
        result2.stdout.contains(&format!("CWD={}", sub.display())),
        "cwd must persist, stdout: {:?}",
        result2.stdout
    );
    assert!(
        result2.stdout.contains("VAR=wp-value-42"),
        "env must persist, stdout: {:?}",
        result2.stdout
    );
}

/// 补充：sentinel 探测行不进入用户可见输出。
#[tokio::test]
async fn s2_probe_lines_are_hidden_from_user_output() {
    let shell = resolve_shell_from_env().expect("shell must resolve");
    let spec = spec_with(
        shell.path,
        "Write-Output 'visible-line'".to_string(),
        None,
        HashMap::new(),
        Some(probe::new_capture()),
    );
    let result = spawn_execution(spec).await.expect("spawn").collect().await;

    assert!(result.stdout.contains("visible-line"), "stdout: {:?}", result.stdout);
    assert!(!result.stdout.contains("__WPCWD__"), "sentinel leaked: {:?}", result.stdout);
    assert!(!result.stdout.contains("__WPENV__"), "sentinel leaked: {:?}", result.stdout);
}
