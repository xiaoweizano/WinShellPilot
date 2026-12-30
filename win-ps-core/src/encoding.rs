//! 编码适配：UTF-8 强制输出 + 系统代码页兜底解码（design 决定）。
//!
//! 中文 Windows PowerShell 5.1 的重定向输出默认跟随 ANSI 代码页（中文系统
//! 936 = GBK）。适配策略：启动参数强制 UTF-8（前缀对 pwsh 7 与 5.1 都生效），
//! 解码侧严格 UTF-8 优先，解码失败按系统 ANSI 代码页（GetACP）兜底。

use encoding_rs::Encoding;

/// 拼在每条命令前的 UTF-8 强制前缀。
///
/// `[Console]::OutputEncoding` 决定 PowerShell 自身文本输出与原生命令输出
/// 解码所用编码；`$OutputEncoding` 决定写往原生命令 stdin 的编码。
/// 对 5.1 的重定向输出实测生效（GBK → UTF-8），对 pwsh 7（默认 UTF-8）无害。
pub const UTF8_FORCE_PREFIX: &str =
    "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $OutputEncoding=[System.Text.Encoding]::UTF8; ";

/// 解码一行 PowerShell 输出字节：严格 UTF-8 优先，失败按系统 ANSI 代码页兜底。
///
/// UTF-8 多字节序列与 GBK 双字节都不含 0x0A，按行独立解码安全。
/// `-Command` 的文本输出不产生 UTF-16 流，只需防御 UTF-8 BOM。
pub fn decode_output(bytes: &[u8]) -> String {
    let bytes = strip_utf8_bom(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    codepage_encoding(ansi_codepage()).decode(bytes).0.into_owned()
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

/// 系统 ANSI 代码页（重定向输出跟随 ACP，而非控制台代码页）。
#[cfg(windows)]
fn ansi_codepage() -> u32 {
    extern "system" {
        fn GetACP() -> u32;
    }
    unsafe { GetACP() }
}

#[cfg(not(windows))]
fn ansi_codepage() -> u32 {
    936
}

/// 代码页 → 编码映射；未列出的按 GBK 兜底（design：中文环境优先）。
fn codepage_encoding(cp: u32) -> &'static Encoding {
    match cp {
        932 => encoding_rs::SHIFT_JIS,
        936 | 54936 => encoding_rs::GBK, // 简体中文 GBK / GB18030
        949 => encoding_rs::EUC_KR,
        950 => encoding_rs::BIG5,
        1250 => encoding_rs::WINDOWS_1250,
        1251 => encoding_rs::WINDOWS_1251,
        1252 => encoding_rs::WINDOWS_1252,
        65001 => encoding_rs::UTF_8,
        _ => encoding_rs::GBK,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 「中文输出测试」的 GBK（936）字节。
    const GBK_ZH: &[u8] = &[0xD6, 0xD0, 0xCE, 0xC4, 0xCA, 0xE4, 0xB3, 0xF6, 0xB2, 0xE2, 0xCA, 0xD4];

    #[test]
    fn decodes_strict_utf8_as_is() {
        let bytes = "中文输出测试".as_bytes();
        assert_eq!(decode_output(bytes), "中文输出测试");
    }

    #[test]
    fn strips_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("中文".as_bytes());
        assert_eq!(decode_output(&bytes), "中文");
    }

    #[test]
    fn gbk_bytes_fall_back_to_codepage_936_mapping() {
        // 直接测映射：GBK 字节按 936 解码得到正确中文
        let text = codepage_encoding(936).decode(GBK_ZH).0;
        assert_eq!(text, "中文输出测试");
    }

    #[test]
    fn utf8_prefix_is_valid_powershell() {
        // 前缀必须以分号结尾，避免与用户命令粘连改变语义
        assert!(UTF8_FORCE_PREFIX.trim_end().ends_with(';'));
    }
}
