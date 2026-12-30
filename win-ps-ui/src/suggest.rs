//! 智能命令提示数据源（任务 3.1，design 决定 D1）：命令签名库（经执行内核
//! 动态查询并缓存）、常用外部工具静态命令表、用户命令历史；毫秒级、离线可用。
//!
//! UI 侧数据源抽象为 trait 以便测试注入；生产实现装配 win-ps-core 的
//! `suggest` 模块三路候选。候选含命令名、中文一句话说明与参数提示（S3）。

use std::path::PathBuf;
use std::sync::Arc;

use win_ps_core::ai::BoxFuture;
use win_ps_core::history::HistoryStore;
use win_ps_core::suggest::{
    external_tool_candidates, history_candidates, query_prefix_signatures, SuggestionSource,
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
}

/// 生产数据源：外部工具表 + 用户历史 + 命令签名库（core suggest 三路）。
pub struct CoreSuggestSource {
    pub history: Arc<HistoryStore>,
    pub shell_path: PathBuf,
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

            // 命令签名库：首个 token 是命令名样式（字母/连字符）时按前缀查询
            //（通配符探出候选命令名，并行取签名；缓存命中毫秒级）
            let head = prefix.split_whitespace().next().unwrap_or("").to_string();
            let is_command_like = !head.is_empty()
                && head
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            if is_command_like {
                let infos =
                    query_prefix_signatures(shell_path, &head, Arc::clone(&history), 8).await;
                for info in infos {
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
            }

            out.truncate(8);
            out
        })
    }
}

/// 候选来源标注（UI 测试断言辅助）。
pub fn source_label(source: SuggestionSource) -> &'static str {
    match source {
        SuggestionSource::Signature => "签名库",
        SuggestionSource::ExternalTool => "外部工具",
        SuggestionSource::History => "历史",
    }
}
