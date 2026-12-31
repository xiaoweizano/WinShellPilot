//! 智能命令提示数据源（任务 3.1，design 决定 D1）：命令签名库（经执行内核
//! 动态查询并缓存）、常用外部工具静态命令表、用户命令历史；毫秒级、离线可用。
//!
//! UI 侧数据源抽象为 trait 以便测试注入；生产实现装配 win-ps-core 的
//! `suggest` 模块三路候选。候选含命令名、中文一句话说明与参数提示（S3）。
//!
//! 签名库候选只读缓存（毫秒级，不启动 PowerShell）；缓存无命中时在后台
//! 启动一次探测（同一前缀在途时不重复），探测完成后由控制器定时重查补齐。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use win_ps_core::ai::BoxFuture;
use win_ps_core::history::HistoryStore;
use win_ps_core::suggest::{
    cached_prefix_signatures, external_tool_candidates, history_candidates, query_prefix_signatures,
};

/// 一条 UI 提示候选：命令名 + 中文一句话说明 + 参数提示（S3）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestionItem {
    /// 提示文本（完整命令，采纳后补全到输入框）。
    pub text: String,
    /// 中文一句话说明。
    pub description: String,
    /// 参数提示（如 `-Name <String>（必选）`；无参数候选为空）。
    pub detail: String,
}

/// 提示数据源抽象（测试注入点；防抖后的查询经此发出）。
pub trait SuggestSource: Send + Sync {
    /// 按前缀查询候选列表（顺序即展示顺序）。
    fn candidates(&self, prefix: &str) -> BoxFuture<'_, Vec<SuggestionItem>>;

    /// 是否有后台签名探测在途（控制器据此定时重查候选；默认无探测）。
    fn probe_pending(&self) -> bool {
        false
    }
}

/// 生产数据源：外部工具表 + 用户历史 + 命令签名库（core suggest 三路）。
pub struct CoreSuggestSource {
    pub history: Arc<HistoryStore>,
    pub shell_path: PathBuf,
}

/// 后台签名探测的在途前缀集合（同一前缀在途时不重复启动探测）。
///
/// 进程内只有一个生产数据源实例；用模块级静态保存，不改结构体的字面量
/// 构造（`main.rs` 与场景测试直接构造 `CoreSuggestSource { history, shell_path }`）。
fn probe_in_flight() -> &'static Mutex<HashSet<String>> {
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

/// 在途探测的登记守卫：探测任务结束（含异常展开）时移除前缀。
struct ProbeGuard(String);

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        let mut set = probe_in_flight().lock().unwrap_or_else(|e| e.into_inner());
        set.remove(&self.0);
    }
}

/// 登记一个在途前缀并返回守卫；已有同前缀在途时返回 `None`（不重复启动）。
fn claim_probe(prefix: &str) -> Option<ProbeGuard> {
    let mut set = probe_in_flight().lock().unwrap_or_else(|e| e.into_inner());
    if set.insert(prefix.to_string()) {
        Some(ProbeGuard(prefix.to_string()))
    } else {
        None
    }
}

/// 常用内置命令的中文一句话说明（帮助未安装时 Get-Help 的 Synopsis 会
/// 退化为英文语法段，本地映射保证 S3 的中文说明）。未命中用原文降级。
static ZH_SYNOPSIS: &[(&str, &str)] = &[
    ("Get-Process", "获取正在运行的进程列表"),
    ("Stop-Process", "结束指定进程"),
    ("Start-Process", "启动新进程或程序"),
    ("Get-ChildItem", "列出目录内容"),
    ("Set-Location", "切换当前工作目录"),
    ("Get-Location", "显示当前工作目录"),
    ("Get-Content", "读取文件内容"),
    ("Set-Content", "写入文件内容"),
    ("Copy-Item", "复制文件或目录"),
    ("Move-Item", "移动或重命名文件与目录"),
    ("Remove-Item", "删除文件或目录"),
    ("New-Item", "创建新文件或目录"),
    ("Get-Item", "获取指定路径的项目"),
    ("Get-ItemProperty", "读取注册表或文件属性"),
    ("Set-ItemProperty", "设置注册表或文件属性"),
    ("Get-Service", "查看系统服务状态"),
    ("Start-Service", "启动系统服务"),
    ("Stop-Service", "停止系统服务"),
    ("Restart-Service", "重启系统服务"),
    ("Get-NetTCPConnection", "查看 TCP 连接（含端口占用）"),
    ("Get-NetAdapter", "查看网络适配器状态"),
    ("Test-Connection", "测试网络连通性"),
    ("Get-Command", "查找 PowerShell 命令"),
    ("Get-Help", "查看命令帮助"),
    ("Get-History", "查看会话历史命令"),
    ("Select-String", "在文本中搜索匹配行"),
    ("Get-Date", "显示当前日期时间"),
    ("Get-ComputerInfo", "查看系统信息"),
    ("Get-Volume", "查看磁盘卷信息"),
    ("Get-Clipboard", "读取剪贴板内容"),
    ("Set-Clipboard", "写入剪贴板内容"),
    ("Get-WinEvent", "查看事件日志"),
];

/// 中文说明映射表查找。
fn zh_synopsis(name: &str) -> Option<&'static str> {
    ZH_SYNOPSIS
        .iter()
        .find(|(cmd, _)| cmd.eq_ignore_ascii_case(name))
        .map(|(_, zh)| *zh)
}

/// 候选展示说明：本地中文映射优先；Get-Help 未安装时 Synopsis 退化为语法段
///（含 `[[-`），不展示原文；其余用探测到的说明原文。
fn display_synopsis(name: &str, synopsis: &str) -> String {
    if let Some(zh) = zh_synopsis(name) {
        return zh.to_string();
    }
    let cleaned = synopsis.trim();
    if cleaned.contains("[[-") {
        return String::new();
    }
    cleaned.to_string()
}

impl CoreSuggestSource {
    /// 签名参数 → 参数提示文本（`-Name <System.String>（必选）`）。
    fn parameter_hint(parameters: &[win_ps_core::suggest::SignatureParameter]) -> String {
        parameters
            .iter()
            .take(4)
            .map(|p| {
                if p.required {
                    format!("-{} <{}>（必选）", p.name, p.type_name)
                } else {
                    format!("-{} <{}>", p.name, p.type_name)
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl SuggestSource for CoreSuggestSource {
    fn candidates(&self, prefix: &str) -> BoxFuture<'_, Vec<SuggestionItem>> {
        let history = Arc::clone(&self.history);
        let shell_path = self.shell_path.clone();
        let prefix = prefix.to_string();
        Box::pin(async move {
            let mut out: Vec<SuggestionItem> = Vec::new();

            // 常用外部工具（静态表，毫秒级）
            out.extend(external_tool_candidates(&prefix, 8).into_iter().map(|s| SuggestionItem {
                text: s.text,
                description: s.description,
                detail: String::new(),
            }));

            // 用户历史（SQLite，毫秒级）
            if let Ok(hits) = history_candidates(&history, &prefix, 8) {
                out.extend(hits.into_iter().map(|s| SuggestionItem {
                    text: s.text,
                    description: s.description,
                    detail: String::new(),
                }));
            }

            // 命令签名库：首个 token 是命令名样式时按前缀读缓存（毫秒级，不
            // 启动 PowerShell）；缓存无命中时在后台启动一次探测，探测结果写回
            // 签名缓存，下一次查询（控制器定时重查）即可命中。
            //（与核心探测同一命令名字符规则，不在 UI 另写一份）
            let head = prefix.split_whitespace().next().unwrap_or("");
            if win_ps_core::is_command_name(head) {
                let cached = cached_prefix_signatures(&history, head, 8);
                let cache_hit = !cached.is_empty();
                for info in cached {
                    let detail = Self::parameter_hint(&info.parameters);
                    let description = display_synopsis(&info.name, &info.synopsis);
                    if !description.is_empty() || !detail.is_empty() {
                        out.push(SuggestionItem {
                            text: info.name,
                            description,
                            detail,
                        });
                    }
                }
                if !cache_hit {
                    // 后台探测（一次）：同一前缀在途时不重复启动
                    if let Some(guard) = claim_probe(head) {
                        let head = head.to_string();
                        let history = Arc::clone(&history);
                        let shell_path = shell_path.clone();
                        tokio::spawn(async move {
                            let _guard = guard;
                            // 结果写回签名缓存；探测失败静默（与核心查询口径一致）
                            let _ = query_prefix_signatures(shell_path, &head, history, 8).await;
                        });
                    }
                }
            }

            out.truncate(8);
            out
        })
    }

    fn probe_pending(&self) -> bool {
        !probe_in_flight()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }
}
