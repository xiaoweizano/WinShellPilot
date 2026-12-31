//! 命令执行管线：异步 spawn、实时输出流、退出码、中止进程树。
//!
//! 模型（design 决定 C1）：每条命令独立启动
//! `pwsh/powershell -NoProfile -NonInteractive -Command <text>`；
//! 会话状态由调用方注入（工作目录用进程 cwd、环境变量显式注入）。
//! 中止（design）：执行任务持有子进程句柄，中止时结束整个进程树。

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, Mutex};

use crate::encoding::{decode_output, UTF8_FORCE_PREFIX};
use crate::error::{CoreError, Result};
use crate::probe::{try_capture_line, SharedCapture};
use crate::shell::ShellExecutable;

/// 事件通道缓冲上限：满时 reader 暂停，消费侧不受影响。
const EVENT_BUFFER: usize = 256;

/// 输出来自哪条流。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Stdout,
    Stderr,
}

/// 一条执行结束时的元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionMeta {
    /// 进程退出码；被中止（强杀）时为 `None`。
    pub exit_code: Option<i32>,
    pub aborted: bool,
    pub duration: Duration,
}

/// 执行过程中的事件：实时输出行与结束标记。
#[derive(Debug, Clone, PartialEq)]
pub enum ExecEvent {
    Output { stream: StreamKind, line: String },
    Finished(ExecutionMeta),
}

/// 一条命令执行后的完整结果（聚合输出 + 结束元数据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionResult {
    pub stdout: String,
    pub stderr: String,
    /// 进程退出码；被中止时为 `None`。
    pub exit_code: Option<i32>,
    /// 是否被中止（design：被中止的命令标注为已中止）。
    pub aborted: bool,
    pub duration: Duration,
}

/// 从完整结果取出结束元数据（收尾层不必手工拆开重组三字段）。
impl From<&ExecutionResult> for ExecutionMeta {
    fn from(result: &ExecutionResult) -> Self {
        Self {
            exit_code: result.exit_code,
            aborted: result.aborted,
            duration: result.duration,
        }
    }
}

/// 一次 spawn 的全部输入。
#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub shell_path: PathBuf,
    /// 用户命令文本；`probe` 为 `Some` 时自动拼接探测段。
    pub command: String,
    /// 会话工作目录注入；`None` 沿用进程默认。
    pub cwd: Option<PathBuf>,
    /// 会话环境变量增量注入（叠加在父进程环境之上）。
    pub env_delta: HashMap<String, String>,
    /// 会话状态探测：拼接探测段、在输出流中滤除 sentinel 行并捕获
    /// （执行完成后交 `probe::apply_to_state` 更新会话状态）。
    pub probe: Option<SharedCapture>,
}

/// 中止句柄：与事件流分离，可克隆共享（gate 流式路径把中止交给调用方）。
#[derive(Clone)]
pub struct Aborter {
    flag: Arc<AtomicBool>,
    child: Arc<Mutex<tokio::process::Child>>,
}

impl Aborter {
    /// 中止：结束整个进程树（design）。
    ///
    /// `taskkill /T /F` 杀进程树；兜底 `start_kill` 杀主进程。被中止的命令
    /// 由调用方按「已中止」处理，不捕获状态变化。
    pub async fn abort(&self) {
        self.flag.store(true, Ordering::SeqCst);
        let pid = self.child.lock().await.id();
        if let Some(pid) = pid {
            let _ = tokio::time::timeout(
                Duration::from_secs(5),
                Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .output(),
            )
            .await;
        }
        let mut child = self.child.lock().await;
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.start_kill();
        }
    }
}

/// 执行中任务的句柄：消费实时事件或中止。
pub struct ExecutionHandle {
    events: mpsc::Receiver<ExecEvent>,
    aborter: Aborter,
}

impl ExecutionHandle {
    /// 中止（委托内部 Aborter）。
    pub async fn abort(&self) {
        self.aborter.abort().await;
    }

    /// 取可克隆共享的中止句柄（事件流归本句柄独占消费）。
    pub fn aborter(&self) -> Aborter {
        self.aborter.clone()
    }

    /// 实时事件流（UI 逐行显示用）。
    pub fn events(&mut self) -> &mut mpsc::Receiver<ExecEvent> {
        &mut self.events
    }

    /// 聚合等待：消费全部事件直到结束，返回完整结果。
    pub async fn collect(mut self) -> ExecutionResult {
        let mut stdout = String::new();
        let mut stderr = String::new();
        let mut meta: Option<ExecutionMeta> = None;
        while let Some(event) = self.events.recv().await {
            match event {
                ExecEvent::Output { stream, line } => match stream {
                    StreamKind::Stdout => {
                        stdout.push_str(&line);
                        stdout.push('\n');
                    }
                    StreamKind::Stderr => {
                        stderr.push_str(&line);
                        stderr.push('\n');
                    }
                },
                ExecEvent::Finished(m) => {
                    meta = Some(m);
                    break;
                }
            }
        }
        let meta = meta.unwrap_or(ExecutionMeta {
            exit_code: None,
            aborted: true,
            duration: Duration::ZERO,
        });
        ExecutionResult {
            stdout,
            stderr,
            exit_code: meta.exit_code,
            aborted: meta.aborted,
            duration: meta.duration,
        }
    }
}

/// 启动一次命令执行。必须在 tokio runtime 内调用。
pub async fn spawn_execution(spec: SpawnSpec) -> Result<ExecutionHandle> {
    if spec.command.trim().is_empty() {
        return Err(CoreError::InvalidRequest("命令文本为空".into()));
    }
    let mut cmd = Command::new(&spec.shell_path);
    // UTF-8 强制（design：编码适配优先走启动参数），再接用户命令与可选探测段
    let mut command_text = String::from(UTF8_FORCE_PREFIX);
    match &spec.probe {
        Some(_) => command_text.push_str(&crate::probe::append_probe(&spec.command)),
        None => command_text.push_str(&spec.command),
    }
    cmd.args(ShellExecutable::base_args())
        .arg(&command_text)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    for (key, value) in &spec.env_delta {
        cmd.env(key, value);
    }
    let mut child = cmd.spawn().map_err(CoreError::Io)?;

    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let (tx, rx) = mpsc::channel(EVENT_BUFFER);
    let abort_flag = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let child = Arc::new(Mutex::new(child));

    spawn_reader(stdout, StreamKind::Stdout, tx.clone(), spec.probe.clone());
    spawn_reader(stderr, StreamKind::Stderr, tx.clone(), None);

    // 结束监视：轮询 try_wait（每次短暂持锁，不阻塞 abort）。
    // 进程退出后发出 Finished；此后通道关闭（readers 已 EOF）。
    let flag = Arc::clone(&abort_flag);
    let child_for_wait = Arc::clone(&child);
    let finish_tx = tx;
    tokio::spawn(async move {
        const POLL: Duration = Duration::from_millis(20);
        let mut poll_errors = 0u32;
        let meta = loop {
            let outcome = {
                let mut guard = child_for_wait.lock().await;
                guard.try_wait()
            };
            match outcome {
                Ok(Some(status)) => {
                    let aborted = flag.load(Ordering::SeqCst);
                    break ExecutionMeta {
                        exit_code: if aborted { None } else { status.code() },
                        aborted,
                        duration: started.elapsed(),
                    };
                }
                Ok(None) => poll_errors = 0,
                Err(_) => {
                    poll_errors += 1;
                    if poll_errors > 50 {
                        break ExecutionMeta {
                            exit_code: None,
                            aborted: flag.load(Ordering::SeqCst),
                            duration: started.elapsed(),
                        };
                    }
                }
            }
            tokio::time::sleep(POLL).await;
        };
        let _ = finish_tx.send(ExecEvent::Finished(meta)).await;
    });

    Ok(ExecutionHandle {
        events: rx,
        aborter: Aborter {
            flag: abort_flag,
            child,
        },
    })
}

/// 按行读取一条输出流（字节级读取，行解码交给 encoding 适配层兜底）。
/// stdout 侧携带 probe 捕获器：sentinel 行被滤除，不进入用户可见输出。
fn spawn_reader<S: tokio::io::AsyncRead + Unpin + Send + 'static>(
    pipe: S,
    stream: StreamKind,
    tx: mpsc::Sender<ExecEvent>,
    probe: Option<SharedCapture>,
) {
    tokio::spawn(async move {
        let mut reader = BufReader::new(pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) => break, // EOF
                Ok(_) => {
                    // UTF-8 严格优先，失败按系统代码页兜底（encoding 适配层）
                    let text = decode_output(&buf);
                    let line = text.trim_end_matches(['\n', '\r']).to_string();
                    if let Some(capture) = &probe {
                        if try_capture_line(&line, capture) {
                            continue;
                        }
                    }
                    if tx
                        .send(ExecEvent::Output {
                            stream,
                            line,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
}
