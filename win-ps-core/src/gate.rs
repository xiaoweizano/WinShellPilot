//! 安全闸门与执行编排（design 决定）：
//! - 只执行被用户确认的「需确认」及以上分级命令，未经确认一律不执行（S6）；
//! - 只读查询命令无需确认直接执行（S7）；
//! - AI 生成与用户手输命令适用同一套分级与确认规则，来源仅作记录（S8）；
//! - 会话状态只归内核，AI 层与 UI 只读查询（design「状态归属」）；
//! - 已执行命令写入历史（含来源标记与中止状态，S11「以已中止状态记录」）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use crate::classify::{classify, consequence_template, RiskLevel};
use crate::error::{CoreError, Result};
use crate::executor::{
    spawn_execution, Aborter, ExecutionMeta, ExecutionResult, ExecEvent, SpawnSpec,
};
use crate::history::{CommandSource, ExecutionStatus, HistoryStore, NewHistoryEntry};
use crate::probe::{self, SharedCapture};
use crate::session::SessionState;
use crate::shell::ShellExecutable;

/// 确认门的裁决结果。
enum GateDecision {
    Allow,
    Require {
        level: RiskLevel,
        consequence: String,
    },
}

/// 一次提交执行的请求。
#[derive(Debug, Clone)]
pub struct ExecutionRequest {
    pub session_id: String,
    pub command: String,
    /// 命令来源（AI / 手输），仅作记录；分级与确认要求与来源无关（S8）。
    pub source: CommandSource,
    /// 「需确认」及以上分级必须为 `true` 才执行；「安全」级忽略此字段。
    pub confirmed: bool,
}

/// 提交结果。
#[derive(Debug, Clone, PartialEq)]
pub enum SubmitOutcome {
    /// 已执行并完成（聚合结果；会话状态与历史已由内核落定）。
    Executed(ExecutionResult),
    /// 需要确认才可执行：未经确认，命令未执行、历史无记录。
    ConfirmationRequired {
        level: RiskLevel,
        /// 固定中文后果模板（供确认弹窗直接展示，S14）。
        consequence: String,
    },
}

/// 已启动（流式）执行的句柄：实时事件流 + 中止。
pub struct StartedExecution {
    /// 实时事件流（sentinel 行已被内核滤除）。
    pub events: mpsc::Receiver<ExecEvent>,
    /// 中止入口（结束整个进程树）。
    pub execution: Aborter,
}

/// 执行内核：会话、闸门、历史的唯一管理者。
pub struct CoreEngine {
    shell: ShellExecutable,
    history: Arc<HistoryStore>,
    sessions: Arc<Mutex<HashMap<String, SessionState>>>,
    baseline: Arc<HashMap<String, String>>,
    session_seq: AtomicU64,
}

impl CoreEngine {
    /// 用指定 shell 与历史库构造（测试入口）。
    pub fn new(shell: ShellExecutable, history: Arc<HistoryStore>) -> Self {
        Self {
            shell,
            history,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            baseline: Arc::new(std::env::vars().collect()),
            session_seq: AtomicU64::new(0),
        }
    }

    /// 生产入口：探测 shell（pwsh 7 优先回退 5.1）+ 默认历史库路径。
    pub fn open_default() -> Result<Self> {
        let shell = crate::shell::resolve_shell_from_env()?;
        let history = match HistoryStore::open_default() {
            Ok(store) => Arc::new(store),
            Err(CoreError::InvalidRequest(_)) => {
                return Err(CoreError::InvalidRequest(
                    "无法定位用户数据目录（APPDATA），历史库不可用".into(),
                ));
            }
            Err(e) => return Err(e),
        };
        Ok(Self::new(shell, history))
    }

    /// 新建一个标签页会话，返回会话 id。
    pub fn create_session(&self) -> String {
        let id = format!(
            "tab-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default(),
            self.session_seq.fetch_add(1, Ordering::SeqCst),
        );
        self.sessions
            .lock()
            .expect("sessions lock")
            .insert(id.clone(), SessionState::default());
        id
    }

    /// 只读查询会话状态（AI 层与 UI 不直接改状态，design「状态归属」）。
    pub fn session_state(&self, session_id: &str) -> Result<SessionState> {
        self.sessions
            .lock()
            .expect("sessions lock")
            .get(session_id)
            .cloned()
            .ok_or_else(|| CoreError::InvalidRequest(format!("未知会话：{session_id}")))
    }

    /// 实际使用的 shell 信息（版本策略报告）。
    pub fn shell_info(&self) -> &ShellExecutable {
        &self.shell
    }

    /// 提交一条命令：分级 → 确认门 → 执行 → 状态捕获 → 历史写入。
    /// 未确认的「需确认」及以上分级返回 `ConfirmationRequired`（业务态，非错误）。
    pub async fn submit(&self, req: &ExecutionRequest) -> Result<SubmitOutcome> {
        match self.gate(req)? {
            GateDecision::Require { level, consequence } => Ok(
                SubmitOutcome::ConfirmationRequired { level, consequence },
            ),
            GateDecision::Allow => {
                let capture = probe::new_capture();
                let result = self.run_and_finalize(req, capture).await?;
                Ok(SubmitOutcome::Executed(result))
            }
        }
    }

    /// 提交一条命令并保留实时输出流（UI 路径）。
    ///
    /// 内部代理任务转发事件；执行完成（含中止）后由内核完成状态捕获与
    /// 历史写入，事件通道在写完历史后关闭。
    pub async fn submit_streaming(
        self: &Arc<Self>,
        req: &ExecutionRequest,
    ) -> Result<StartedExecution> {
        match self.gate(req)? {
            GateDecision::Require { level, consequence } => {
                return Err(CoreError::ConfirmationRequired { level, consequence });
            }
            GateDecision::Allow => {}
        }
        let capture = probe::new_capture();
        let spec = self.spawn_spec(req, capture.clone());
        let mut handle = spawn_execution(spec).await?;
        let aborter = handle.aborter();
        let (tx, rx) = mpsc::channel(256);

        let engine = Arc::clone(self);
        let command = req.command.clone();
        let session_id = req.session_id.clone();
        let source = req.source;
        tokio::spawn(async move {
            let mut meta: Option<ExecutionMeta> = None;
            while let Some(event) = handle.events().recv().await {
                match event {
                    ExecEvent::Finished(m) => {
                        meta = Some(m.clone());
                        let _ = tx.send(ExecEvent::Finished(m)).await;
                        break;
                    }
                    other => {
                        if tx.send(other).await.is_err() {
                            // 调用方不再消费：继续吸收输出直到结束，保证落历史
                            continue;
                        }
                    }
                }
            }
            engine.finalize(&session_id, &command, source, meta, capture);
            drop(tx); // 历史与状态落定后关闭事件通道
        });

        Ok(StartedExecution {
            events: rx,
            execution: aborter,
        })
    }

    /// 确认门：空命令/未知会话直接报错；未确认的「需确认」及以上分级
    /// 返回 `Require`，不执行、不写历史（S6）；分级与确认要求与来源无关（S8）。
    fn gate(&self, req: &ExecutionRequest) -> Result<GateDecision> {
        if req.command.trim().is_empty() {
            return Err(CoreError::InvalidRequest("命令文本为空".into()));
        }
        if !self.sessions.lock().expect("sessions lock").contains_key(&req.session_id) {
            return Err(CoreError::InvalidRequest(format!(
                "未知会话：{}",
                req.session_id
            )));
        }
        let classification = classify(&req.command);
        if classification.level >= RiskLevel::NeedsConfirmation && !req.confirmed {
            return Ok(GateDecision::Require {
                level: classification.level,
                consequence: consequence_template(classification.level).to_string(),
            });
        }
        Ok(GateDecision::Allow)
    }

    fn spawn_spec(&self, req: &ExecutionRequest, capture: SharedCapture) -> SpawnSpec {
        let (cwd, env_delta) = {
            let sessions = self.sessions.lock().expect("sessions lock");
            match sessions.get(&req.session_id) {
                Some(state) => (state.cwd.clone(), state.env_delta.clone()),
                None => (None, HashMap::new()),
            }
        };
        SpawnSpec {
            shell_path: self.shell.path.clone(),
            command: req.command.clone(),
            cwd,
            env_delta,
            probe: Some(capture),
        }
    }

    /// 执行并收尾：聚合结果 → 会话状态捕获 → 历史写入。
    async fn run_and_finalize(
        &self,
        req: &ExecutionRequest,
        capture: SharedCapture,
    ) -> Result<ExecutionResult> {
        let spec = self.spawn_spec(req, capture.clone());
        let handle = spawn_execution(spec).await?;
        let result = handle.collect().await;
        self.finalize(
            &req.session_id,
            &req.command,
            req.source,
            Some(ExecutionMeta {
                exit_code: result.exit_code,
                aborted: result.aborted,
                duration: result.duration,
            }),
            capture,
        );
        Ok(result)
    }

    /// 收尾（submit 与 submit_streaming 共用）：
    /// 被中止的命令以「已中止」状态记录且不捕获状态变化（design/S11）；
    /// 探测缺失（提前退出/抛错/中止）时保持会话状态不变。
    fn finalize(
        &self,
        session_id: &str,
        command: &str,
        source: CommandSource,
        meta: Option<ExecutionMeta>,
        capture: SharedCapture,
    ) {
        let (exit_code, aborted) = match meta {
            Some(m) => (m.exit_code, m.aborted),
            None => (None, true),
        };
        // 历史写入（含来源标记与中止状态）
        let _ = self.history.record(&NewHistoryEntry {
            session_id: session_id.to_string(),
            command: command.to_string(),
            exit_code,
            source,
            status: if aborted {
                ExecutionStatus::Aborted
            } else {
                ExecutionStatus::Completed
            },
        });

        // 会话状态捕获（中止/探测缺失时保持不变）
        if !aborted {
            let captured = capture.lock().expect("probe capture lock").clone();
            if captured.env_json.is_some() {
                let mut sessions = self.sessions.lock().expect("sessions lock");
                if let Some(state) = sessions.get_mut(session_id) {
                    let _ = probe::apply_to_state(state, &captured, &self.baseline);
                }
            }
        }
    }

    /// 清空全部标签会话的命令历史（设置页「清空历史」入口，S12）。
    pub fn clear_history(&self) -> Result<()> {
        self.history.clear_all()
    }

    /// 只读：最近历史（转发历史库查询，供 UI 与诊断）。
    pub fn recent_history(
        &self,
        session_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<crate::history::HistoryEntry>> {
        self.history.recent(session_id, limit)
    }
}
