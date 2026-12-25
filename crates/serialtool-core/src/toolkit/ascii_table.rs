//! Standard 7-bit ASCII reference table (128 entries: 33 control + 95 printable) and multi-dimensional search.
//!
//! 1:1 port of `SerialTool.Core/Toolkit/AsciiTableData.cs`.

use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsciiFilterMode {
    All = 0,
    ControlOnly = 1,
    PrintableOnly = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsciiEntry {
    pub code: u8,
    pub dec: String,
    pub hex: String,
    pub bin: String,
    pub symbol: String,
    pub c_escape: String,
    pub description_zh: String,
    pub is_control: bool,
}

impl AsciiEntry {
    #[must_use]
    pub fn hex_byte(&self) -> String {
        format!("{:02X}", self.code)
    }
}

pub struct AsciiTableData;

impl AsciiTableData {
    #[must_use]
    pub fn all() -> &'static [AsciiEntry] {
        static TABLE: OnceLock<Vec<AsciiEntry>> = OnceLock::new();
        TABLE.get_or_init(build_table)
    }

    #[must_use]
    pub fn controls() -> Vec<&'static AsciiEntry> {
        Self::all().iter().filter(|e| e.is_control).collect()
    }

    #[must_use]
    pub fn printables() -> Vec<&'static AsciiEntry> {
        Self::all().iter().filter(|e| !e.is_control).collect()
    }

    #[must_use]
    pub fn filter(query: Option<&str>, mode: AsciiFilterMode) -> Vec<&'static AsciiEntry> {
        let source: Vec<&'static AsciiEntry> = match mode {
            AsciiFilterMode::ControlOnly => Self::controls(),
            AsciiFilterMode::PrintableOnly => Self::printables(),
            AsciiFilterMode::All => Self::all().iter().collect(),
        };

        let Some(query) = query else {
            return source;
        };
        if query.is_empty() {
            return source;
        }
        if query == " " {
            return source.into_iter().filter(|e| e.code == 0x20).collect();
        }
        let q = query.trim();
        if q.is_empty() {
            return source;
        }

        let parsed_hex_code = if (q.starts_with("0x") || q.starts_with("0X"))
            && q.len() > 2
            && q.len() <= 4
        {
            u8::from_str_radix(&q[2..], 16).ok().filter(|&b| b <= 0x7F)
        } else {
            None
        };

        let q_lower = q.to_lowercase();
        source
            .into_iter()
            .filter(|e| {
                if parsed_hex_code == Some(e.code) {
                    return true;
                }
                e.dec.to_lowercase().contains(&q_lower)
                    || e.hex.to_lowercase().contains(&q_lower)
                    || e.bin.to_lowercase().contains(&q_lower)
                    || e.symbol.to_lowercase().contains(&q_lower)
                    || e.c_escape.to_lowercase().contains(&q_lower)
                    || e.description_zh.to_lowercase().contains(&q_lower)
            })
            .collect()
    }
}

fn build_table() -> Vec<AsciiEntry> {
    (0..128u8)
        .map(|code| {
            let (symbol, c_escape, desc_zh, is_control) = describe(code);
            AsciiEntry {
                code,
                dec: code.to_string(),
                hex: format!("0x{code:02X}"),
                bin: format!("{code:08b}"),
                symbol,
                c_escape,
                description_zh: desc_zh,
                is_control,
            }
        })
        .collect()
}

fn describe(code: u8) -> (String, String, String, bool) {
    let s = |a: &str, b: &str, c: &str, ctrl: bool| {
        (a.to_owned(), b.to_owned(), c.to_owned(), ctrl)
    };
    match code {
        0x00 => s("NUL", r"\0", "NUL — 空字符（字符串终止符）", true),
        0x01 => s("SOH", r"\x01", "SOH — 标题开始", true),
        0x02 => s("STX", r"\x02", "STX — 正文开始", true),
        0x03 => s("ETX", r"\x03", "ETX — 正文结束（Ctrl+C 中断）", true),
        0x04 => s("EOT", r"\x04", "EOT — 传输结束（Ctrl+D）", true),
        0x05 => s("ENQ", r"\x05", "ENQ — 询问请求", true),
        0x06 => s("ACK", r"\x06", "ACK — 确认应答", true),
        0x07 => s("BEL", r"\a", "BEL — 响铃警报", true),
        0x08 => s("BS", r"\b", "BS — 退格", true),
        0x09 => s("HT", r"\t", "HT — 水平制表符 (TAB)", true),
        0x0A => s("LF", r"\n", "LF — 换行", true),
        0x0B => s("VT", r"\v", "VT — 垂直制表符", true),
        0x0C => s("FF", r"\f", "FF — 换页 / 清屏", true),
        0x0D => s("CR", r"\r", "CR — 回车", true),
        0x0E => s("SO", r"\x0E", "SO — 移出（切换扩展字符集）", true),
        0x0F => s("SI", r"\x0F", "SI — 移入（恢复标准字符集）", true),
        0x10 => s("DLE", r"\x10", "DLE — 数据链路转义", true),
        0x11 => s("DC1", r"\x11", "DC1 — 设备控制 1 (XON 继续传输)", true),
        0x12 => s("DC2", r"\x12", "DC2 — 设备控制 2", true),
        0x13 => s("DC3", r"\x13", "DC3 — 设备控制 3 (XOFF 暂停传输)", true),
        0x14 => s("DC4", r"\x14", "DC4 — 设备控制 4", true),
        0x15 => s("NAK", r"\x15", "NAK — 否认应答", true),
        0x16 => s("SYN", r"\x16", "SYN — 同步空闲", true),
        0x17 => s("ETB", r"\x17", "ETB — 传输块结束", true),
        0x18 => s("CAN", r"\x18", "CAN — 取消", true),
        0x19 => s("EM", r"\x19", "EM — 介质结束", true),
        0x1A => s("SUB", r"\x1A", "SUB — 替换字符（Ctrl+Z）", true),
        0x1B => s("ESC", r"\x1B", "ESC — 转义（ANSI/VT 控制序列起始）", true),
        0x1C => s("FS", r"\x1C", "FS — 文件分隔符", true),
        0x1D => s("GS", r"\x1D", "GS — 组分隔符", true),
        0x1E => s("RS", r"\x1E", "RS — 记录分隔符", true),
        0x1F => s("US", r"\x1F", "US — 单元分隔符", true),

        0x20 => s("SP", " ", "SP — 空格", false),
        0x21 => s("!", "!", "感叹号", false),
        0x22 => s("\"", "\\\"", "双引号", false),
        0x23 => s("#", "#", "井号", false),
        0x24 => s("$", "$", "美元符号", false),
        0x25 => s("%", "%", "百分号", false),
        0x26 => s("&", "&", "与号 (Ampersand)", false),
        0x27 => s("'", r"\'", "单引号 / 撇号", false),
        0x28 => s("(", "(", "左圆括号", false),
        0x29 => s(")", ")", "右圆括号", false),
        0x2A => s("*", "*", "星号 / 乘号", false),
        0x2B => s("+", "+", "加号", false),
        0x2C => s(",", ",", "逗号", false),
        0x2D => s("-", "-", "连字符 / 减号", false),
        0x2E => s(".", ".", "句点 / 小数点", false),
        0x2F => s("/", "/", "正斜杠 / 除号", false),
        0x30..=0x39 => {
            let c = code as char;
            (c.to_string(), c.to_string(), format!("数字 {c}"), false)
        }
        0x3A => s(":", ":", "冒号", false),
        0x3B => s(";", ";", "分号", false),
        0x3C => s("<", "<", "小于号", false),
        0x3D => s("=", "=", "等于号", false),
        0x3E => s(">", ">", "大于号", false),
        0x3F => s("?", "?", "问号", false),
        0x40 => s("@", "@", "At 符号", false),
        0x41..=0x5A => {
            let c = code as char;
            (c.to_string(), c.to_string(), format!("大写字母 {c}"), false)
        }
        0x5B => s("[", "[", "左方括号", false),
        0x5C => s("\\", r"\\", "反斜杠", false),
        0x5D => s("]", "]", "右方括号", false),
        0x5E => s("^", "^", "脱字符 / 异或符号", false),
        0x5F => s("_", "_", "下划线", false),
        0x60 => s("`", "`", "反引号", false),
        0x61..=0x7A => {
            let c = code as char;
            (c.to_string(), c.to_string(), format!("小写字母 {c}"), false)
        }
        0x7B => s("{", "{", "左花括号", false),
        0x7C => s("|", "|", "竖线 / 管道符", false),
        0x7D => s("}", "}", "右花括号", false),
        0x7E => s("~", "~", "波浪号 / 取反符", false),
        0x7F => s("DEL", r"\x7F", "DEL — 删除字符", true),
        _ => unreachable!(),
    }
}
