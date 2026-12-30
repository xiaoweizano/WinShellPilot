//! safety-gate 场景测试：S9（危险类别分级）、S10（fail-safe 与复合命令）。
//! 2.2/2.3 完成后 S6/S7/S8/S14 也在本文件。

use win_ps_core::classify;
use win_ps_core::RiskLevel;

/// S9 THEN：删除目录树命令的分级不低于「需确认」（实际判危险）。
#[test]
fn s9_remove_directory_tree_is_dangerous() {
    let c = classify("Remove-Item 'C:\\demo\\target' -Recurse -Force");
    assert!(c.level >= RiskLevel::NeedsConfirmation);
    assert_eq!(c.level, RiskLevel::Dangerous);
}

/// S9 THEN：修改系统服务命令的分级不低于「需确认」。
#[test]
fn s9_modify_system_service_is_at_least_needs_confirmation() {
    let stop = classify("Stop-Service Spooler");
    assert!(stop.level >= RiskLevel::NeedsConfirmation);

    let set = classify("Set-Service Spooler -StartupType Disabled");
    assert!(set.level >= RiskLevel::NeedsConfirmation);

    let alias = classify("del C:\\demo\\file.txt");
    assert!(alias.level >= RiskLevel::NeedsConfirmation);
}

/// S10 THEN：没有规则命中的命令不低于「需确认」。
#[test]
fn s10_unrecognized_command_falls_safe() {
    let c = classify("foobarbaz123 --whatever");
    assert!(c.level >= RiskLevel::NeedsConfirmation);
    assert_eq!(c.level, RiskLevel::NeedsConfirmation);
}

/// S10 THEN：只读命令与删除命令串联的复合命令，等于组成部分中的最高风险。
#[test]
fn s10_compound_takes_highest_risk_of_parts() {
    let c = classify("Get-Location; Remove-Item 'C:\\demo\\target' -Recurse -Force");
    assert_eq!(c.level, RiskLevel::Dangerous);

    // 只读管道仍为安全
    let safe_pipe = classify("Get-Process | Where-Object CPU -gt 100 | Measure-Object");
    assert_eq!(safe_pipe.level, RiskLevel::Safe);
}

/// 补充：引号内的分隔符不构成复合命令。
#[test]
fn s10_quoted_separators_do_not_split() {
    let c = classify("Write-Output 'safe;text'; Write-Host \"pipe|char\"");
    assert_eq!(c.level, RiskLevel::Safe);
}

/// 补充：网络下载类别显式归「需确认」。
#[test]
fn s9_network_download_is_needs_confirmation() {
    let c = classify("Invoke-WebRequest https://example.com/file.zip -OutFile file.zip");
    assert_eq!(c.level, RiskLevel::NeedsConfirmation);
}
