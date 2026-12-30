//! 命令风险分级（safety-gate，design 决定）。
//!
//! fail-safe 原则：
//! - 没有规则命中的命令一律不低于「需确认」（未识别命令绝不静默执行）；
//! - 复合命令（分号、换行、`&&`、`||`、管道串联）按组成部分取最高风险；
//! - 分级只增不减。
//!
//! 分级与命令来源无关（AI 生成与用户手输同规则，见 gate）。

/// 风险分级（Ord：Safe < NeedsConfirmation < Dangerous，便于取最高）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskLevel {
    /// 安全：只读查询，无需确认直接执行。
    Safe,
    /// 需确认：须经用户确认后才执行。
    NeedsConfirmation,
    /// 危险：必须二次确认。
    Dangerous,
}

impl RiskLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            RiskLevel::Safe => "safe",
            RiskLevel::NeedsConfirmation => "needs-confirmation",
            RiskLevel::Dangerous => "dangerous",
        }
    }
}

/// 一条命令的分级结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub level: RiskLevel,
    /// 命中的规则名（诊断与展示用）。
    pub matched_rules: Vec<&'static str>,
}

/// 对一条（可能复合的）命令分级。
pub fn classify(command: &str) -> Classification {
    let mut level = RiskLevel::Safe;
    let mut matched_rules = Vec::new();
    for segment in split_segments(command) {
        let (seg_level, rule) = classify_segment(&segment);
        if seg_level > level {
            level = seg_level;
        }
        if let Some(rule) = rule {
            matched_rules.push(rule);
        }
    }
    Classification {
        level,
        matched_rules,
    }
}

/// 感知引号状态的复合命令拆分：
/// 顶层按 `;`、换行、`&&`、`||` 拆语句；语句内按 `|` 拆管道段。
/// 引号内的分隔符不拆（`Write-Output 'a;b'` 是一段）。
fn split_segments(command: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut chars = command.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    while let Some(c) = chars.next() {
        match c {
            '\'' if !in_double => {
                in_single = !in_single;
                current.push(c);
            }
            '"' if !in_single => {
                in_double = !in_double;
                current.push(c);
            }
            '`' if !in_single => {
                // 反引号转义下一字符，原样保留成对
                current.push(c);
                if let Some(&next) = chars.peek() {
                    current.push(next);
                    chars.next();
                }
            }
            ';' | '\n' | '\r' if !in_single && !in_double => {
                segments.push(std::mem::take(&mut current));
            }
            '|' if !in_single && !in_double => {
                if chars.peek() == Some(&'|') {
                    chars.next(); // || 失败串联
                }
                segments.push(std::mem::take(&mut current));
            }
            '&' if !in_single && !in_double => {
                if chars.peek() == Some(&'&') {
                    chars.next(); // && 成功串联
                    segments.push(std::mem::take(&mut current));
                } else {
                    current.push(c); // 单 & 调用符/后台，留在段内
                }
            }
            _ => current.push(c),
        }
    }
    segments.push(current);
    segments.into_iter().filter(|s| !s.trim().is_empty()).collect()
}

/// 提取段内头命令 token；表达式头（`$x = ...`、`.Invoke(...)`、`[Type]::...`）
/// 返回 `None`（fail-safe 落「需确认」）。
fn head_token(segment: &str) -> Option<String> {
    let mut rest = segment.trim_start();
    // 跳过调用符 & 与子表达式开括号
    while let Some(first) = rest.chars().next() {
        if matches!(first, '&' | '(' | '{') {
            rest = rest[first.len_utf8()..].trim_start();
        } else {
            break;
        }
    }
    if rest.starts_with('$') || rest.starts_with('.') || rest.starts_with('[') {
        return None;
    }
    let mut token = String::new();
    for ch in rest.chars() {
        if ch.is_whitespace() || matches!(ch, '\'' | '"' | '=' | ';') {
            break;
        }
        token.push(ch);
    }
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

/// 归一化头命令：小写、剥路径取文件名、剥模块限定、别名展开。
fn normalize_head(head: &str) -> String {
    let mut name = head.to_ascii_lowercase();
    // 路径：取末段并去扩展名
    if name.contains('\\') || name.contains('/') {
        let last = name.rsplit(['\\', '/']).next().unwrap_or(&name).to_string();
        name = last;
    }
    if let Some(stem) = name.strip_suffix(".exe") {
        name = stem.to_string();
    } else if let Some(stem) = name.strip_suffix(".ps1") {
        name = stem.to_string();
    } else if let Some(stem) = name.strip_suffix(".bat") {
        name = stem.to_string();
    } else if let Some(stem) = name.strip_suffix(".cmd") {
        name = stem.to_string();
    }
    // 模块限定 Module\Command → Command
    if let Some((_, cmd)) = name.rsplit_once('\\') {
        name = cmd.to_string();
    }
    let resolved = ALIAS
        .iter()
        .find(|(key, _)| *key == name.as_str())
        .map(|(_, value)| *value)
        .unwrap_or(name.as_str());
    resolved.to_string()
}

/// PowerShell 常用别名 → 真名（分级按真名规则匹配）。
static ALIAS: &[(&str, &str)] = &[
    // Remove-Item 系（危险）
    ("rm", "remove-item"),
    ("ri", "remove-item"),
    ("del", "remove-item"),
    ("erase", "remove-item"),
    ("rd", "remove-item"),
    ("rmdir", "remove-item"),
    // 只读（安全）
    ("ls", "get-childitem"),
    ("dir", "get-childitem"),
    ("cat", "get-content"),
    ("type", "get-content"),
    ("gc", "get-content"),
    ("echo", "write-output"),
    ("write", "write-output"),
    ("pwd", "get-location"),
    ("gl", "get-location"),
    ("cd", "set-location"),
    ("chdir", "set-location"),
    ("sl", "set-location"),
    ("pushd", "push-location"),
    ("popd", "pop-location"),
    ("cls", "clear-host"),
    ("man", "get-help"),
    ("gcm", "get-command"),
    ("gm", "get-member"),
    ("gv", "get-variable"),
    ("gps", "get-process"),
    ("ps", "get-process"),
    ("gsv", "get-service"),
    ("gwmi", "get-wmiobject"),
    ("sleep", "start-sleep"),
    ("select", "select-object"),
    ("sort", "sort-object"),
    ("measure", "measure-object"),
    ("compare", "compare-object"),
    ("group", "group-object"),
    ("foreach", "foreach-object"),
    ("%", "foreach-object"),
    ("?", "where-object"),
    ("where", "where-object"),
    ("ft", "format-table"),
    ("fl", "format-list"),
    ("fw", "format-wide"),
    ("ogv", "out-gridview"),
    ("h", "get-history"),
    ("history", "get-history"),
    // 危险别名
    ("kill", "stop-process"),
    ("spps", "stop-process"),
    // 需确认别名
    ("iwr", "invoke-webrequest"),
    ("irm", "invoke-restmethod"),
    ("curl", "invoke-webrequest"),
    ("wget", "invoke-webrequest"),
    ("saps", "start-process"),
    ("start", "start-process"),
    ("iex", "invoke-expression"),
    ("r", "invoke-history"),
];

/// 危险规则匹配（删除类、系统设置修改类、强停止类、外部破坏工具）。
fn dangerous_match(name: &str) -> Option<&'static str> {
    if name.starts_with("remove-") {
        return Some("rule:remove-*");
    }
    const EXACT: &[&str] = &[
        // 强停止
        "stop-process",
        "stop-service",
        "stop-computer",
        "restart-computer",
        "restart-service",
        "invoke-history",
        // 系统设置修改
        "set-service",
        "new-service",
        "set-executionpolicy",
        "set-itemproperty",
        "new-itemproperty",
        "set-acl",
        "set-localuser",
        "set-localgroup",
        "remove-localuser",
        "set-localuserpassword",
        "set-mp-preference",
        "add-mp-preference",
        "remove-mp-preference",
        "set-mppreference",
        "add-mppreference",
        "remove-mppreference",
        "enable-computerrestore",
        "disable-computerrestore",
        // 磁盘与格式化
        "format-volume",
        "clear-disk",
        "initialize-disk",
        "remove-partition",
        "set-partition",
        // 任意执行
        "invoke-expression",
        "invoke-command",
        "invoke-wmimethod",
        "invoke-cimmethod",
        "new-object",
        // 事件日志与回收站
        "clear-eventlog",
        "clear-recyclebin",
        "clear-content",
        "clear-item",
        "clear-itemproperty",
        // 外部破坏工具（不细分子命令，从严）
        "reg",
        "regedit",
        "regsvr32",
        "net",
        "sc",
        "taskkill",
        "schtasks",
        "bcdedit",
        "dism",
        "auditpol",
        "wevtutil",
        "wusa",
        "takeown",
        "icacls",
        "cacls",
        "attrib",
        "cipher",
        "diskpart",
    ];
    if EXACT.contains(&name) {
        Some("rule:dangerous-exact")
    } else {
        None
    }
}

/// 显式「需确认」类别规则（网络下载等；其余未识别命令由 fail-safe 默认覆盖）。
fn needs_confirmation_match(name: &str) -> Option<&'static str> {
    const EXACT: &[&str] = &[
        "invoke-webrequest",
        "invoke-restmethod",
        "start-bits-transfer",
        "start-process",
        "out-file",
        "set-content",
        "add-content",
        "new-item",
        "copy-item",
        "move-item",
    ];
    if EXACT.contains(&name) {
        Some("rule:needs-confirmation-exact")
    } else {
        None
    }
}

/// 安全白名单（只读查询与无破坏性操作）。
fn is_safe(name: &str) -> bool {
    const SAFE_PREFIXES: &[&str] = &[
        "get-",
        "test-",
        "measure-",
        "select-",
        "sort-",
        "where-",
        "compare-",
        "convertto-",
        "convertfrom-",
        "convert-",
        "read-",
        "show-",
        "format-",
        "use-",
        "resolve-",
        "split-",
        "join-",
        "import-",
    ];
    // Format-* 白名单排除磁盘格式化（dangerous_match 已优先命中 format-volume）
    if SAFE_PREFIXES
        .iter()
        .any(|p| name.starts_with(p) && name != "format-volume")
    {
        return true;
    }
    const EXACT: &[&str] = &[
        "write-output",
        "write-host",
        "write-progress",
        "write-verbose",
        "write-debug",
        "write-warning",
        "clear-host",
        "start-sleep",
        "set-location",
        "push-location",
        "pop-location",
        "out-null",
        "out-host",
        "out-string",
        "out-default",
        "out-gridview",
        "out-printer",
        "foreach-object",
        "group-object",
        "tee-object",
        // 常见只读外部工具
        "ping",
        "ipconfig",
        "whoami",
        "hostname",
        "netstat",
        "tasklist",
        "systeminfo",
        "tracert",
        "pathping",
        "nslookup",
        "arp",
        "route",
        "ver",
        "vol",
        "tree",
        "more",
        "findstr",
        "help",
        "clip",
    ];
    EXACT.contains(&name)
}

/// 分级类别对应的固定中文后果模板文案（供确认弹窗直接展示，spec S14）。
pub fn consequence_template(level: RiskLevel) -> &'static str {
    match level {
        RiskLevel::Safe => {
            "该命令为只读查询，不会修改你的文件或系统设置，可直接执行。"
        }
        RiskLevel::NeedsConfirmation => {
            "该命令会修改系统状态或你的数据（如创建/覆盖文件、下载内容、启动程序）。\n请确认后执行；如有疑问，先查看命令解释。"
        }
        RiskLevel::Dangerous => {
            "该命令可能删除文件/目录、更改系统设置或造成不可逆损失。\n务必确认命令内容与目标路径无误后再执行。"
        }
    }
}

/// 单段分级：危险优先 → 安全白名单 → 显式需确认 → fail-safe 默认。
fn classify_segment(segment: &str) -> (RiskLevel, Option<&'static str>) {
    let Some(head) = head_token(segment) else {
        return (RiskLevel::NeedsConfirmation, Some("rule:fail-safe-unrecognized"));
    };
    let name = normalize_head(&head);
    if let Some(rule) = dangerous_match(&name) {
        return (RiskLevel::Dangerous, Some(rule));
    }
    if is_safe(&name) {
        return (RiskLevel::Safe, None);
    }
    if let Some(rule) = needs_confirmation_match(&name) {
        return (RiskLevel::NeedsConfirmation, Some(rule));
    }
    (RiskLevel::NeedsConfirmation, Some("rule:fail-safe-unrecognized"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_levels() {
        assert_eq!(classify("Get-Location").level, RiskLevel::Safe);
        assert_eq!(
            classify("Remove-Item C:\\x -Recurse -Force").level,
            RiskLevel::Dangerous
        );
        assert_eq!(classify("foobarbaz123").level, RiskLevel::NeedsConfirmation);
    }

    #[test]
    fn quoted_semicolon_is_not_a_separator() {
        let c = classify("Write-Output 'a;b'");
        assert_eq!(c.level, RiskLevel::Safe);
    }

    #[test]
    fn pipeline_takes_max() {
        assert_eq!(
            classify("Get-Process | Stop-Process -Force").level,
            RiskLevel::Dangerous
        );
        assert_eq!(
            classify("Get-Process | Where-Object CPU -gt 100 | Measure-Object").level,
            RiskLevel::Safe
        );
    }
}
