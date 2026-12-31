//! 智能命令提示数据源三路（design 决定 D1）：命令签名库（PowerShell 经执行
//! 内核动态查询并缓存到 SQLite）、常用外部工具静态命令表、用户命令历史；
//! 毫秒级、离线可用（缓存与静态表）。提示数据不含 AI（architecture D1）。

use std::collections::HashSet;
use std::path::PathBuf;

use serde::Deserialize;

use crate::error::{CoreError, Result};
use crate::history::HistoryStore;
use crate::internal::{run_command_names_probe, run_command_signature_probe};

/// 提示候选来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionSource {
    /// 本地命令签名库（动态查询 + 缓存）。
    Signature,
    /// 常用外部工具静态命令表。
    ExternalTool,
    /// 用户命令历史。
    History,
}

/// 一条提示候选。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// 提示文本（完整命令）。
    pub text: String,
    /// 中文说明。
    pub description: String,
    pub source: SuggestionSource,
}

/// 一个参数的签名信息。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SignatureParameter {
    pub name: String,
    /// 参数类型全名（如 `System.String[]`）。
    #[serde(rename = "type")]
    pub type_name: String,
    /// 是否必选参数。
    pub required: bool,
}

/// 一个命令的签名信息（说明 + 参数列表，S9）。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SignatureInfo {
    pub name: String,
    /// 命令类型（Function/Cmdlet/Alias…）。
    pub kind: String,
    /// 所属模块名（可能为空）。
    #[serde(default)]
    pub module: String,
    /// 命令说明（Get-Help SYNOPSIS）。
    #[serde(default)]
    pub synopsis: String,
    /// 参数列表（名称/类型/是否必选）。
    #[serde(default)]
    pub parameters: Vec<SignatureParameter>,
    /// 本次结果是否来自缓存（离线可用依据）。
    #[serde(default)]
    pub from_cache: bool,
}

/// 查询命令签名：缓存命中直接返回（`from_cache = true`）；未缓存或缓存
/// 损坏时经执行内核动态探测（Get-Command + Get-Help）并写缓存（S9）。
///
/// 缓存即签名库文件所在的 SQLite 表（`%APPDATA%\WinShellPilot\history.db`
/// 的 `signature_cache`，用户数据目录），离线时仅可用缓存。
pub async fn query_signature(
    shell_path: PathBuf,
    name: &str,
    store: &HistoryStore,
) -> Result<SignatureInfo> {
    if let Some(cached) = store.signature_lookup(name)? {
        if let Ok(info) = parse_signature_json(&cached) {
            return Ok(SignatureInfo {
                from_cache: true,
                ..info
            });
        }
    }
    let raw = run_command_signature_probe(shell_path, name, store).await?;
    let mut info = parse_signature_json(&raw)
        .map_err(|e| CoreError::Execution(format!("签名解析失败：{e}")))?;
    info.from_cache = false;
    Ok(info)
}

/// 前缀签名查询（S3 提示数据源）：先通配符探出候选命令名，再并行取签名。
/// 名单探测失败或候选名探测失败的单项静默跳过；结果按命令名排序。
pub async fn query_prefix_signatures(
    shell_path: PathBuf,
    prefix: &str,
    store: std::sync::Arc<HistoryStore>,
    limit: usize,
) -> Vec<SignatureInfo> {
    let names = match run_command_names_probe(shell_path.clone(), prefix, limit).await {
        Ok(names) => names,
        Err(_) => return Vec::new(),
    };
    let mut set = tokio::task::JoinSet::new();
    for name in names {
        let shell = shell_path.clone();
        let store = std::sync::Arc::clone(&store);
        set.spawn(async move { query_signature(shell, &name, &store).await.ok() });
    }
    let mut out = Vec::new();
    while let Some(joined) = set.join_next().await {
        if let Ok(Some(info)) = joined {
            out.push(info);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 缓存前缀签名查询（提示候选毫秒级路径，不启动 PowerShell）：从签名缓存的
/// `signature_cache` 表读已探测过的命令签名输出（按命令名前缀匹配），解析
/// JSON（复用 `parse_signature_json`，损坏数据跳过），标记 `from_cache = true`，
/// 结果按命令名排序。
///
/// 未命中的前缀返回空列表；调用方据此决定是否在后台启动一次探测。
pub fn cached_prefix_signatures(
    store: &HistoryStore,
    prefix: &str,
    limit: usize,
) -> Vec<SignatureInfo> {
    let outputs = match store.signature_outputs_with_prefix(prefix, limit) {
        Ok(outputs) => outputs,
        Err(_) => return Vec::new(),
    };
    let mut out: Vec<SignatureInfo> = Vec::new();
    for raw in outputs {
        if let Ok(mut info) = parse_signature_json(&raw) {
            info.from_cache = true;
            out.push(info);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 解析探测输出的结构化 JSON。
fn parse_signature_json(raw: &str) -> Result<SignatureInfo> {
    serde_json::from_str(raw.trim())
        .map_err(|e| CoreError::Execution(format!("签名 JSON 无效：{e}")))
}

/// 外部工具静态命令表（常用工具 + 中文说明子命令；随应用分发）。
struct ExternalTool {
    name: &'static str,
    description: &'static str,
    subcommands: &'static [(&'static str, &'static str)],
}

static EXTERNAL_TOOLS: &[ExternalTool] = &[
    ExternalTool {
        name: "git",
        description: "Git 版本管理",
        subcommands: &[
            ("status", "查看工作区状态"),
            ("add", "暂存文件"),
            ("commit", "提交更改"),
            ("push", "推送到远端"),
            ("pull", "拉取远端更新"),
            ("clone", "克隆仓库"),
            ("log", "查看提交历史"),
            ("diff", "查看差异"),
            ("branch", "查看或创建分支"),
            ("checkout", "切换分支"),
        ],
    },
    ExternalTool {
        name: "winget",
        description: "Windows 包管理器",
        subcommands: &[
            ("install", "安装软件包"),
            ("search", "搜索软件包"),
            ("list", "列出已安装软件"),
            ("upgrade", "升级软件包"),
            ("uninstall", "卸载软件包"),
        ],
    },
];

/// 外部工具候选：前缀形如 `git st` → `git status`（S12）。
///
/// 只输入工具名（如 `git`）时列出全部子命令候选；子命令按前缀匹配。
pub fn external_tool_candidates(prefix: &str, limit: usize) -> Vec<Suggestion> {
    let trimmed = prefix.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let tool_name = parts.next().unwrap_or("");
    let sub_prefix = parts.next().unwrap_or("").trim();

    let mut out = Vec::new();
    for tool in EXTERNAL_TOOLS {
        if !tool.name.eq_ignore_ascii_case(tool_name) {
            continue;
        }
        for (sub, desc) in tool.subcommands {
            if !sub_prefix.is_empty() && !sub.starts_with(sub_prefix) {
                continue;
            }
            out.push(Suggestion {
                text: format!("{} {}", tool.name, sub),
                description: format!("{} —— {}", tool.description, desc),
                source: SuggestionSource::ExternalTool,
            });
            if out.len() >= limit {
                return out;
            }
        }
    }
    out
}

/// 用户历史候选：曾执行过的命令按前缀过滤（最新在前、去重，S12）。
pub fn history_candidates(
    store: &HistoryStore,
    prefix: &str,
    limit: usize,
) -> Result<Vec<Suggestion>> {
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let lower = trimmed.to_lowercase();
    let entries = store.recent(None, 200)?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for entry in entries {
        if !entry.command.to_lowercase().starts_with(&lower) {
            continue;
        }
        if !seen.insert(entry.command.clone()) {
            continue;
        }
        out.push(Suggestion {
            text: entry.command,
            description: "历史命令".to_string(),
            source: SuggestionSource::History,
        });
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_tool_candidates_by_sub_prefix() {
        let hits = external_tool_candidates("git st", 10);
        assert!(
            hits.iter()
                .any(|s| s.text == "git status" && s.source == SuggestionSource::ExternalTool),
            "git st 应命中 git status：{hits:?}"
        );
        assert!(hits.iter().all(|s| !s.description.is_empty()));
        // 不匹配的前缀无候选
        assert!(external_tool_candidates("git zz", 10).is_empty());
        // 未知工具无候选
        assert!(external_tool_candidates("unknown-tool", 10).is_empty());
    }

    #[test]
    fn external_tool_candidates_lists_all_for_bare_tool_name() {
        let all = external_tool_candidates("git", 20);
        assert!(all.len() >= 10, "git 全部子命令候选：{}", all.len());
        let limit_two = external_tool_candidates("git", 2);
        assert_eq!(limit_two.len(), 2, "limit 生效");
    }

    /// 缓存前缀签名：按前缀命中、from_cache = true、按命令名排序；损坏的缓存
    /// 输出跳过；前缀里的 LIKE 通配符按字面量处理。
    #[test]
    fn cached_prefix_signatures_reads_cache_by_prefix() {
        let path = std::env::temp_dir().join(format!(
            "win-ps-core-suggest-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = HistoryStore::open(&path).expect("history store");
        let sig = |name: &str| {
            format!(
                r#"{{"name":"{name}","kind":"Cmdlet","module":"Microsoft.PowerShell.Management","synopsis":"syn","parameters":[]}}"#
            )
        };
        store.signature_upsert("Get-Process", &sig("Get-Process")).unwrap();
        store.signature_upsert("Get-ProcName", &sig("Get-ProcName")).unwrap();
        store.signature_upsert("Get-ChildItem", &sig("Get-ChildItem")).unwrap();
        store.signature_upsert("Get-Broken", "not json").unwrap();

        let hits = cached_prefix_signatures(&store, "Get-Proc", 8);
        let names: Vec<&str> = hits.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Get-ProcName", "Get-Process"], "按命令名排序");
        assert!(hits.iter().all(|i| i.from_cache), "缓存命中标记 from_cache");

        // 损坏的缓存输出跳过，不让整个查询失败
        assert!(cached_prefix_signatures(&store, "Get-Broken", 8).is_empty());
        // 前缀里的 `_` / `%` 是字面量，不是 LIKE 通配符
        assert!(cached_prefix_signatures(&store, "Get_Proc", 8).is_empty());
        assert!(cached_prefix_signatures(&store, "Get-%", 8).is_empty());
        // limit 生效（按命令名排序后取前 limit 条）
        let limited = cached_prefix_signatures(&store, "Get-Proc", 1);
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].name, "Get-ProcName");

        let _ = std::fs::remove_file(&path);
    }
}
