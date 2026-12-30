//! 智能错误诊断（design 决定 E1 分层）：本地规则秒级优先且离线可用；
//! 本地规则命中直接返回且不调用 AI（S11），未命中才回落 AI 诊断；
//! AI 兜底失败时返回「AI 诊断不可用」提示（不空卡片），流式中断保留已收内容。
//!
//! 本地规则（3.2 逐步补齐：拼写、权限、编码、路径）：规则命中即返回；
//! 全部未命中返回 `None` 交由路由回落 AI。

use crate::ai::gateway::{AiDiagnosis, AiGateway, DiagnosisInput, DiagnosisOutcome};

/// 本地规则诊断结果（秒级、离线可用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDiagnosis {
    /// 命中的规则名（展示与统计用）。
    pub rule: &'static str,
    /// 中文原因摘要。
    pub summary: String,
    /// 中文建议（含下一步怎么办）。
    pub suggestion: String,
    /// 相似正确命令建议（拼写规则命中时提供）。
    pub similar_command: Option<String>,
}

/// 分层诊断的最终结果。
#[derive(Debug, Clone, PartialEq)]
pub enum RoutedDiagnosis {
    /// 本地规则命中（不调用 AI，S11）。
    Local(LocalDiagnosis),
    /// AI 诊断成功。
    Ai(AiDiagnosis),
    /// AI 兜底失败（请求阶段失败或解析失败）且本地未命中：展示
    /// 「AI 诊断不可用」的本地模式提示与设置入口，不出空卡片（proposal）。
    Unavailable { reason: String },
    /// AI 诊断流式中断：保留已收内容，走重试入口（proposal 诊断流式中断口径）。
    Interrupted { partial: String },
}

/// 本地规则依次尝试（拼写、权限、编码、路径；命中即返回；全部未命中 →
/// `None`，由路由回落 AI）。
pub fn local_diagnose(input: &DiagnosisInput) -> Option<LocalDiagnosis> {
    spelling_rule(input)
        .or_else(|| permission_rule(input))
        .or_else(|| encoding_rule(input))
        .or_else(|| path_rule(input))
}

/// 分层路由（S11）：本地规则命中直接返回且不调用 AI；未命中才回落 AI 诊断。
pub async fn route_diagnosis(gateway: &AiGateway, input: &DiagnosisInput) -> RoutedDiagnosis {
    if let Some(local) = local_diagnose(input) {
        return RoutedDiagnosis::Local(local);
    }
    match gateway.diagnose_failure(input).await {
        Ok(DiagnosisOutcome::Ai(diagnosis)) => RoutedDiagnosis::Ai(diagnosis),
        Ok(DiagnosisOutcome::Interrupted { partial }) => RoutedDiagnosis::Interrupted { partial },
        Err(e) => RoutedDiagnosis::Unavailable { reason: e.to_string() },
    }
}

/// 「命令不存在」类报错识别：中文 5.1 / 中文 7 / 英文三种口径。
fn is_command_not_found(error_text: &str) -> bool {
    error_text.contains("CommandNotFoundException")
        || (error_text.contains("无法将") && error_text.contains("cmdlet"))
        || error_text.contains("is not recognized as the name of a cmdlet")
}

/// 提取报错里第一对引号中的内容（容忍直引号与全角引号）。
fn extract_first_quoted(text: &str) -> Option<&str> {
    const OPENERS: [char; 3] = ['\u{201C}', '"', '\''];
    const CLOSERS: [char; 3] = ['\u{201D}', '"', '\''];
    for (i, ch) in text.char_indices() {
        if let Some(pos) = OPENERS.iter().position(|&o| o == ch) {
            let rest = &text[i + ch.len_utf8()..];
            if let Some(end) = rest.find(CLOSERS[pos]) {
                let token = &rest[..end];
                if !token.is_empty() {
                    return Some(token);
                }
            }
        }
    }
    None
}

/// 拼写规则：报错为「命令不存在」且拼错的命令名与已知命令足够相似时，
/// 直接给出相似正确命令建议（S8/S11）。
fn spelling_rule(input: &DiagnosisInput) -> Option<LocalDiagnosis> {
    if !is_command_not_found(&input.error_text) {
        return None;
    }
    let bad = extract_first_quoted(&input.error_text)?;
    let suggestion = suggest_similar_command(bad)?;
    Some(LocalDiagnosis {
        rule: "rule:spelling",
        summary: format!("命令「{bad}」不存在，很可能是拼写错误。"),
        suggestion: format!("你是不是想用「{suggestion}」？已按此给出修正命令。"),
        similar_command: Some(suggestion.to_string()),
    })
}

/// 权限规则：拒绝访问 / 需管理员类报错 → 权限不足提示（离线秒级，S8）。
fn permission_rule(input: &DiagnosisInput) -> Option<LocalDiagnosis> {
    const MARKERS: &[&str] = &[
        "拒绝访问",
        "AccessDenied",
        "Access denied",
        "UnauthorizedAccess",
        "需要管理员",
        "以管理员身份",
    ];
    if !MARKERS.iter().any(|m| input.error_text.contains(m)) {
        return None;
    }
    Some(LocalDiagnosis {
        rule: "rule:permission",
        summary: "命令因权限不足而失败。".into(),
        suggestion: "以管理员身份重新运行本程序后再试；或检查目标文件/服务的访问权限。".into(),
        similar_command: None,
    })
}

/// 编码规则：输出乱码（GBK/UTF-8 不匹配的特征）→ 编码提示（离线秒级，S8）。
fn encoding_rule(input: &DiagnosisInput) -> Option<LocalDiagnosis> {
    let garbled = input.error_text.contains("锟斤拷")
        || input.error_text.contains("烫烫烫")
        || input.error_text.contains("\u{FFFD}\u{FFFD}")
        || input.error_text.contains("乱码");
    if !garbled {
        return None;
    }
    Some(LocalDiagnosis {
        rule: "rule:encoding",
        summary: "输出出现乱码，多半是编码不匹配（GBK 与 UTF-8）。".into(),
        suggestion: "本产品已内置编码适配；若仍乱码，可把输出重定向为 UTF-8 再查看：命令 | Out-File out.txt -Encoding utf8。".into(),
        similar_command: None,
    })
}

/// 路径规则：找不到路径 / 文件不存在类报错 → 路径检查建议（离线秒级，S8）。
fn path_rule(input: &DiagnosisInput) -> Option<LocalDiagnosis> {
    const MARKERS: &[&str] = &[
        "找不到路径",
        "Cannot find path",
        "系统找不到指定的文件",
        "FileNotFoundException",
        "PathNotFound",
    ];
    if !MARKERS.iter().any(|m| input.error_text.contains(m)) {
        return None;
    }
    let path = extract_first_quoted(&input.error_text).unwrap_or_default();
    let summary = if path.is_empty() {
        "找不到目标路径，路径不存在或拼写有误。".to_string()
    } else {
        format!("找不到路径「{path}」，路径不存在或拼写有误。")
    };
    Some(LocalDiagnosis {
        rule: "rule:path",
        summary,
        suggestion: "检查路径拼写与盘符；用 Get-ChildItem 查看上级目录，确认实际名称后再试。".into(),
        similar_command: None,
    })
}

/// 已知命令表（拼写建议的比对范围；常用 cmdlet 与原生工具）。
static KNOWN_COMMANDS: &[&str] = &[
    "Get-Process", "Get-Service", "Get-ChildItem", "Get-Content", "Get-Item", "Get-Command",
    "Get-Help", "Get-Member", "Get-Location", "Get-Variable", "Get-EventLog", "Get-WinEvent",
    "Get-NetTCPConnection", "Get-ItemProperty", "Get-PSDrive", "Get-Date", "Get-Clipboard",
    "Get-ComputerInfo", "Get-Volume", "Get-Disk", "Get-FileHash", "Get-LocalUser",
    "Set-Location", "Set-Content", "Set-ItemProperty", "Set-Service", "Copy-Item", "Move-Item",
    "Remove-Item", "Rename-Item", "New-Item", "New-ItemProperty", "Clear-Host", "Clear-Content",
    "Write-Output", "Write-Host", "Out-File", "Out-Null", "Out-String", "Select-Object",
    "Select-String", "Where-Object", "ForEach-Object", "Sort-Object", "Measure-Object",
    "Compare-Object", "Test-Path", "Test-Connection", "Start-Process", "Start-Service",
    "Stop-Process", "Stop-Service", "Restart-Service", "Invoke-WebRequest", "Invoke-RestMethod",
    "Invoke-Command", "Invoke-Expression", "Expand-Archive", "Compress-Archive", "Format-Table",
    "Format-List", "ping", "ipconfig", "netstat", "tasklist", "taskkill", "tracert", "nslookup",
    "whoami", "hostname", "systeminfo", "sfc", "chkdsk", "git",
];

/// 相似命令建议：编辑距离 ≤ 2 的最佳匹配（更近、更短者优先）；
/// 拼错的命令本身已是已知命令时返回 `None`（问题不在拼写，交 AI 诊断）。
fn suggest_similar_command(bad: &str) -> Option<&'static str> {
    let bad = bad.trim();
    if bad.is_empty() {
        return None;
    }
    let bad_lower = bad.to_lowercase();
    if KNOWN_COMMANDS.iter().any(|c| c.to_lowercase() == bad_lower) {
        return None;
    }
    let mut best: Option<(usize, usize, &'static str)> = None;
    for candidate in KNOWN_COMMANDS {
        let distance = levenshtein(&bad_lower, &candidate.to_lowercase());
        if distance > 2 {
            continue;
        }
        let better = match best {
            None => true,
            Some((bd, bl, _)) => distance < bd || (distance == bd && candidate.len() < bl),
        };
        if better {
            best = Some((distance, candidate.len(), candidate));
        }
    }
    best.map(|(_, _, name)| name)
}

/// 编辑距离（Levenshtein，ASCII 不区分大小写由调用方预 lowercase）。
fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            cur.push((prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levenshtein_basics() {
        assert_eq!(levenshtein("get-proces", "get-process"), 1);
        assert_eq!(levenshtein("get-item", "get-items"), 1);
        assert_eq!(levenshtein("abc", "abc"), 0);
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("", "abc"), 3);
    }

    #[test]
    fn extracts_first_quoted_token() {
        assert_eq!(
            extract_first_quoted("无法将\u{201c}Get-Proces\u{201d}项识别为 cmdlet、函数"),
            Some("Get-Proces")
        );
        assert_eq!(
            extract_first_quoted("无法将\"Get-Proces\"项识别为 cmdlet"),
            Some("Get-Proces")
        );
        assert_eq!(
            extract_first_quoted("The term 'gcitm' is not recognized as the name of a cmdlet"),
            Some("gcitm")
        );
        assert_eq!(extract_first_quoted("没有引号的报错文本"), None);
    }

    #[test]
    fn suggests_similar_command() {
        assert_eq!(suggest_similar_command("Get-Proces"), Some("Get-Process"));
        assert_eq!(suggest_similar_command("get-process"), None, "本身已知命令不算拼写错");
        assert_eq!(suggest_similar_command("totally-unknown-thing"), None);
        assert_eq!(suggest_similar_command(""), None);
    }

    #[test]
    fn command_not_found_detection() {
        assert!(is_command_not_found(
            "Get-Proces : 无法将\u{201c}Get-Proces\u{201d}项识别为 cmdlet、函数、操作脚本文件或可运行程序的名称。"
        ));
        assert!(is_command_not_found(
            "The term 'Get-Proces' is not recognized as the name of a cmdlet"
        ));
        assert!(!is_command_not_found("找不到路径 C:\\x"));
    }

    fn input(error_text: &str) -> DiagnosisInput {
        DiagnosisInput {
            command: "测试命令".into(),
            exit_code: Some(1),
            error_text: error_text.to_string(),
        }
    }

    #[test]
    fn permission_rule_hits_access_denied() {
        let d = local_diagnose(&input(
            "Stop-Service : 无法停止服务，因为拒绝访问。 (AccessDenied)",
        ))
        .expect("权限规则应命中");
        assert_eq!(d.rule, "rule:permission");
        assert!(d.summary.contains("权限"));
        assert!(d.similar_command.is_none());
    }

    #[test]
    fn encoding_rule_hits_mojibake() {
        for text in [
            "输出乱码：锟斤拷锟斤拷",
            "替换字符：\u{FFFD}\u{FFFD}",
            "看起来是乱码",
        ] {
            let d = local_diagnose(&input(text)).expect("编码规则应命中");
            assert_eq!(d.rule, "rule:encoding", "文本：{text}");
        }
    }

    #[test]
    fn path_rule_hits_missing_path() {
        let d = local_diagnose(&input(
            "Get-Content : 找不到路径\u{201c}C:\\不存在\\a.txt\u{201d}，因为该路径不存在。",
        ))
        .expect("路径规则应命中");
        assert_eq!(d.rule, "rule:path");
        assert!(d.summary.contains("C:\\不存在\\a.txt"), "{}", d.summary);
    }

    #[test]
    fn unrelated_error_misses_all_rules() {
        assert!(local_diagnose(&input("OutOfMemoryException: 没有足够的内存继续执行命令。")).is_none());
    }
}
