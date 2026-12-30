//! 本地中文速查库（product 离线可用底线）：静态数据随应用分发；检索按
//! 关键词匹配；AI 调用尚未产生内容即失败（未配 key、断网、认证失败、
//! 配额不足、请求阶段的超时与服务端错误）时自动回落本库（S7），结果标注
//! 「本地模式」。速查库命令同样经安全闸门分级，不静默执行。

/// 一条速查库条目：中文任务 → 命令 + 中文解释。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheatEntry {
    /// 任务名（中文）。
    pub task: &'static str,
    /// 检索关键词（中文为主，含常用英文说法）。
    pub keywords: &'static [&'static str],
    /// 可直接执行的命令（把占位值换成用户目标即可）。
    pub command: &'static str,
    /// 中文解释（命令做什么、需要改哪里、结果怎么看）。
    pub explanation: &'static str,
}

/// 本地模式标注（UI 展示用；S7）。
pub const LOCAL_MODE_LABEL: &str = "本地模式";

/// 内置速查库数据（随应用分发）。
pub static CHEATSHEET: &[CheatEntry] = &[
    CheatEntry {
        task: "查端口占用",
        keywords: &["查端口", "端口占用", "端口", "占用", "port"],
        command: "netstat -ano | findstr :80",
        explanation: "netstat -ano 列出所有连接与监听端口及对应进程 PID；findstr :80 筛选 80 端口相关行。把 80 换成你要查的端口，最后一列是进程 PID。",
    },
    CheatEntry {
        task: "找文件",
        keywords: &["找文件", "查找文件", "搜索文件", "文件在哪", "find"],
        command: "Get-ChildItem -Path C:\\Users -Recurse -Filter *.txt -ErrorAction SilentlyContinue",
        explanation: "在 C:\\Users 下递归查找所有 .txt 文件。把路径换成你要搜的位置，*.txt 换成目标文件名或扩展名。",
    },
    CheatEntry {
        task: "看进程",
        keywords: &["进程", "看进程", "process", "cpu"],
        command: "Get-Process | Sort-Object CPU -Descending | Select-Object -First 10",
        explanation: "按 CPU 占用从高到低列出前 10 个进程，方便找出最耗资源的程序。",
    },
    CheatEntry {
        task: "结束进程",
        keywords: &["结束进程", "杀进程", "关闭程序", "kill"],
        command: "Stop-Process -Name notepad -Force",
        explanation: "强制结束名为 notepad 的进程。把 notepad 换成目标进程名；该操作会丢失未保存的数据，执行前确认进程名。",
    },
    CheatEntry {
        task: "看磁盘空间",
        keywords: &["磁盘", "磁盘空间", "空间", "硬盘", "disk"],
        command: "Get-PSDrive -PSProvider FileSystem",
        explanation: "列出各磁盘分区的已用与剩余空间（Used / Free，单位字节）。",
    },
    CheatEntry {
        task: "查 IP 地址",
        keywords: &["ip", "ip地址", "网络配置", "网卡"],
        command: "ipconfig /all",
        explanation: "显示所有网卡的完整网络配置：IP 地址、子网掩码、网关、DNS 等。",
    },
    CheatEntry {
        task: "测网络连通",
        keywords: &["ping", "连通", "断网", "网络通"],
        command: "Test-Connection -ComputerName www.baidu.com -Count 4",
        explanation: "向目标主机发 4 个测试包并统计延迟，检查网络是否连通。把网址换成你要测的目标。",
    },
    CheatEntry {
        task: "看系统信息",
        keywords: &["系统信息", "电脑信息", "配置", "系统版本", "systeminfo"],
        command: "systeminfo",
        explanation: "显示系统与硬件的完整信息：Windows 版本、内存大小、网卡、开机时间等。",
    },
    CheatEntry {
        task: "列出文件",
        keywords: &["列出", "看文件", "目录", "文件夹", "ls", "dir"],
        command: "Get-ChildItem",
        explanation: "列出当前目录下的文件与文件夹。可在后面加路径查看指定位置，如 Get-ChildItem D:\\。",
    },
    CheatEntry {
        task: "搜文件内容",
        keywords: &["搜索内容", "文件内容", "搜文本", "grep", "包含"],
        command: "Select-String -Path *.log -Pattern \"错误\"",
        explanation: "在当前目录所有 .log 文件中搜索包含「错误」二字的行并显示。把 *.log 和关键词换成你的目标。",
    },
    CheatEntry {
        task: "看运行中的服务",
        keywords: &["服务", "运行中的服务", "service"],
        command: "Get-Service | Where-Object Status -eq Running",
        explanation: "列出所有正在运行的服务及其显示名称。",
    },
    CheatEntry {
        task: "看开机时间",
        keywords: &["开机", "开机时间", "运行多久", "上次启动"],
        command: "(Get-CimInstance Win32_OperatingSystem).LastBootUpTime",
        explanation: "显示上次开机时间，可据此判断电脑运行了多久。",
    },
    CheatEntry {
        task: "看环境变量",
        keywords: &["环境变量", "path 变量", "env"],
        command: "Get-ChildItem Env:",
        explanation: "列出所有环境变量及其值，可用来排查 PATH 等配置问题。",
    },
];

/// 一条速查库命中：条目 + 命中的关键词。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheatMatch {
    pub entry: &'static CheatEntry,
    pub matched: &'static str,
}

/// 按关键词检索速查库（大小写不敏感；查询文本包含关键词即命中）。
///
/// 返回全部命中，按命中关键词长度降序（更具体的关键词排前面）。
pub fn search(query: &str) -> Vec<CheatMatch> {
    let q = query.to_lowercase();
    let mut out: Vec<CheatMatch> = Vec::new();
    for entry in CHEATSHEET {
        let mut best: Option<&'static str> = None;
        for kw in entry.keywords {
            if q.contains(&kw.to_lowercase()) {
                let better = match best {
                    None => true,
                    Some(b) => kw.chars().count() > b.chars().count(),
                };
                if better {
                    best = Some(kw);
                }
            }
        }
        if let Some(matched) = best {
            out.push(CheatMatch { entry, matched });
        }
    }
    out.sort_by(|a, b| b.matched.chars().count().cmp(&a.matched.chars().count()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_port_query() {
        let hits = search("查一下 80 端口被谁占用");
        assert!(!hits.is_empty(), "端口查询必须命中速查库");
        assert!(
            hits.iter().any(|m| m.entry.command.contains("netstat")),
            "命中结果：{:?}",
            hits.iter().map(|m| m.entry.task).collect::<Vec<_>>()
        );
    }

    #[test]
    fn search_is_case_insensitive_and_sorted() {
        let hits = search("看看 PROCESS");
        assert!(hits.iter().any(|m| m.entry.task == "看进程"));
        // 更长（更具体）的关键词命中排在前面
        let specific = search("查找文件名");
        if let Some(first) = specific.first() {
            let rest_ok = specific
                .windows(2)
                .all(|w| w[0].matched.chars().count() >= w[1].matched.chars().count());
            assert!(rest_ok, "必须按命中关键词长度降序");
            assert!(!first.entry.explanation.is_empty());
        }
    }

    #[test]
    fn search_no_match_returns_empty() {
        assert!(search("完全无关的查询内容xyz").is_empty());
    }
}
