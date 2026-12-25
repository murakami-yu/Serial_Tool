//! Deterministic, idempotent 9-stage privacy redaction engine.
//!
//! 1:1 port of `SerialTool.Core/Diagnostics/PrivacyRedactor.cs`.
//! Preserves original CRLF/LF line endings, uses linear-time `regex` (zero ReDoS),
//! and enforces exact 28 UTF-16 code-unit lookback on Stage 7 (IPv4) without ever splitting
//! multi-byte UTF-8 characters (Chinese / emoji).

use std::net::Ipv6Addr;
use std::sync::OnceLock;

use regex::{Captures, Regex, RegexBuilder};

use crate::diagnostics::models::{PrivacyRedactionOptions, RedactionResult};

const BUILT_IN_WINDOWS_PROFILE_FOLDERS: &[&str] = &[
    "<user>",
    "Public",
    "Default",
    "Default User",
    "All Users",
];

const STANDARD_SYSTEM_OR_PROJECT_FOLDERS: &[&str] = &[
    "app",
    "logs",
    "crash",
    "terminal",
    "config",
    "diagnostics",
    "bin",
    "obj",
    "debug",
    "release",
    "src",
    "tests",
    "windows",
    "system32",
    "appdata",
    "local",
    "roaming",
    "temp",
    "tmp",
    "programdata",
    "desktop",
    "documents",
    "downloads",
    "public",
    "default",
    "users",
    "home",
];

const NON_SECRET_LITERAL_VALUES: &[&str] = &["<secret>", "null", "none", "(none)", "unknown"];

const NON_SERIAL_LITERAL_VALUES: &[&str] = &[
    "<serial>", "null", "none", "unknown", "empty", "true", "false", "default", "auto",
];

fn contains_ignore_ascii_case(list: &[&str], value: &str) -> bool {
    list.iter().any(|s| s.eq_ignore_ascii_case(value))
}

struct StaticRegexes {
    uri_creds: Regex,
    kv_secret: Regex,
    auth_header: Regex,
    user_at_host: Regex,
    win_user_path: Regex,
    unix_user_path: Regex,
    usb_serial: Regex,
    ftdi_serial: Regex,
    serial_kv: Regex,
    serial_spaced: Regex,
    ipv6_candidate: Regex,
    ipv4: Regex,
    version_ctx_suffix: Regex,
}

fn rx() -> &'static StaticRegexes {
    static RX: OnceLock<StaticRegexes> = OnceLock::new();
    RX.get_or_init(|| {
        let ci = |pat: &str| {
            RegexBuilder::new(pat)
                .case_insensitive(true)
                .build()
                .expect("valid static regex")
        };
        let cs = |pat: &str| Regex::new(pat).expect("valid static regex");

        StaticRegexes {
            uri_creds: ci(
                r"(?P<scheme>\b(?:ssh|sftp|ftp|ftps|http|https|telnet|tcp|ws|wss)://)(?P<creds>[^\s/<>\x22']+)(?P<at>@)(?P<host>\[[^\]]+\]|[^\s/:@<>\x22']+)",
            ),
            kv_secret: ci(
                r#"(?P<prefix>\b(?:password|passwd|pwd|passphrase|access_token|refresh_token|auth_token|api[_-]?key|client_secret|token|secret)\b["']?\s*[:=：]\s*)(?:"(?P<dqval>[^"\r\n]+)"|'(?P<sqval>[^'\r\n]+)'|(?P<uval>[^\s,;\]})"'\x3c\x3e]+))"#,
            ),
            auth_header: ci(
                r#"(?P<prefix>\bAuthorization\s*:\s*(?:Bearer|Basic|Token)\s+)(?P<val>[^\s,;<>'"]+)"#,
            ),
            user_at_host: cs(
                r"(?P<user>[A-Za-z0-9][A-Za-z0-9._%+-]{0,63})@(?P<host>\[[0-9A-Fa-f:%]+\]|[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*)(?P<port>:\d{1,5})?",
            ),
            win_user_path: ci(
                r#"(?P<prefix>(?:[A-Za-z]:[\\/]+|\\\\\?[\\/]+[A-Za-z]:[\\/]+)(?:Users|Documents and Settings)[\\/]+)(?P<name>[^\\/\r\n"':*?<>|\s,;()\[\]（）【】，。]+(?: [A-Za-z0-9._-]+){0,2})"#,
            ),
            unix_user_path: cs(
                r#"(?P<prefix>/(?:Users|home)/)(?P<name>[^\\/\r\n"':*?<>|\s,;()\[\]（）【】，。]+)"#,
            ),
            usb_serial: ci(
                r#"(?P<prefix>\b(?:USB|HID|USBSTOR)[\\/]+VID_[0-9A-F]{4}&PID_[0-9A-F]{4}(?:&[^&\\/\s,;"'）)\]\r\n]+)*[\\/]+)(?P<sn>[^\\/\s,;"'）)\]<>\r\n]+)"#,
            ),
            ftdi_serial: ci(
                r#"(?P<prefix>\bFTDIBUS[\\/]+VID_[0-9A-F]{4}\+PID_[0-9A-F]{4}\+)(?P<sn>[^\\/\s,;"'）)\]+<>\r\n]+)"#,
            ),
            serial_kv: ci(
                r"(?P<prefix>(?:\bJ-Link\s+)?(?:\bS/N|\bSN|\bSerialNumber|\bSerial\s*No\.?)\s*[:=：]\s*)(?P<sn>[A-Za-z0-9][A-Za-z0-9_-]{3,31})",
            ),
            serial_spaced: ci(
                r"(?P<prefix>(?:\bJ-Link\s+)?(?:\bS/N|\bSerialNumber|\bSerial\s*No\.?)\s+)(?P<sn>[A-Za-z0-9][A-Za-z0-9_-]{3,31})",
            ),
            ipv6_candidate: cs(
                r"[0-9A-Fa-f:]+(?:\.\d{1,3}\.\d{1,3}\.\d{1,3})?(?:%[A-Za-z0-9_.-]+)?",
            ),
            ipv4: cs(
                r"(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?:\.(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}",
            ),
            version_ctx_suffix: ci(
                r#"(?:(?:\b(?:File|Assembly|Product|Runtime)?Version[*_`"']*\s*[:=]\s*[*_`"']*)|(?:\bWindows\s+NT\s+[*_`"']*)|(?:\.NET\s+[*_`"']*)|(?:版本[*_`"']*\s*[:：]?\s*[*_`"']*))$"#,
            ),
        }
    })
}

pub struct PrivacyRedactor;

impl PrivacyRedactor {
    #[must_use]
    pub fn redact(input: Option<&str>, options: Option<&PrivacyRedactionOptions>) -> String {
        Self::redact_with_stats(input, options).text
    }

    #[must_use]
    pub fn redact_with_stats(
        input: Option<&str>,
        options: Option<&PrivacyRedactionOptions>,
    ) -> RedactionResult {
        let Some(input) = input else {
            return RedactionResult {
                text: String::new(),
                replacement_count: 0,
            };
        };
        if input.is_empty() {
            return RedactionResult {
                text: String::new(),
                replacement_count: 0,
            };
        }

        let r = rx();
        let mut text = input.to_owned();
        let mut count = 0usize;

        // Stage 1: URI credentials
        text = r
            .uri_creds
            .replace_all(&text, |caps: &Captures<'_>| {
                let scheme = &caps["scheme"];
                let creds = &caps["creds"];
                let host = &caps["host"];

                let has_pass = creds.contains(':');
                let already_creds = creds == "<user>" || creds == "<user>:<secret>";
                let already_host = matches!(host, "<host>" | "<ip>" | "<ipv6>");
                if already_creds && already_host {
                    return caps[0].to_owned();
                }

                count += 1;
                let masked_creds = if has_pass { "<user>:<secret>" } else { "<user>" };
                format!("{scheme}{masked_creds}@<host>")
            })
            .into_owned();

        // Stage 2: Key-value secrets & Authorization header
        text = r
            .kv_secret
            .replace_all(&text, |caps: &Captures<'_>| {
                let prefix = &caps["prefix"];
                let (quote, val) = if let Some(m) = caps.name("dqval") {
                    ("\"", m.as_str())
                } else if let Some(m) = caps.name("sqval") {
                    ("'", m.as_str())
                } else if let Some(m) = caps.name("uval") {
                    ("", m.as_str())
                } else {
                    ("", "")
                };
                if val.is_empty() || contains_ignore_ascii_case(NON_SECRET_LITERAL_VALUES, val) {
                    return caps[0].to_owned();
                }
                count += 1;
                if quote.is_empty() {
                    format!("{prefix}<secret>")
                } else {
                    format!("{prefix}{quote}<secret>{quote}")
                }
            })
            .into_owned();

        text = r
            .auth_header
            .replace_all(&text, |caps: &Captures<'_>| {
                let val = &caps["val"];
                if val == "<secret>" {
                    return caps[0].to_owned();
                }
                count += 1;
                format!("{}<secret>", &caps["prefix"])
            })
            .into_owned();

        // Stage 3: Bare user@host[:port] (skip all-digit hosts like COM3@115200)
        text = replace_with_context(&text, &r.user_at_host, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(prev) = prev_char(src, full.start())
                && (prev.is_ascii_alphanumeric()
                    || matches!(prev, '.' | '_' | '%' | '+' | '<' | ':' | '/' | '\\' | '-'))
            {
                return None;
            }
            if let Some(next) = next_char(src, full.end())
                && (next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '%' | '+' | '-'))
            {
                return None;
            }
            let host = &caps["host"];
            if !host.is_empty() && host.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let port = caps.name("port").map_or("", |m| m.as_str());
            count += 1;
            Some(format!("<user>@<host>{port}"))
        });

        // Stage 4: Windows & Unix user profile paths
        let explicit_user = options
            .and_then(|o| o.user_name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        text = replace_with_context(&text, &r.win_user_path, |src, caps| {
            let full = caps.get(0).unwrap();
            let prefix = &caps["prefix"];
            let raw_name = &caps["name"];
            // Mirror C# alternation: multi-word name (with spaces) only allowed when followed by `/` or `\`.
            let (name, keep_tail) = if raw_name.contains(' ') {
                let followed_by_sep = matches!(next_char(src, full.end()), Some('/' | '\\'));
                if followed_by_sep {
                    (raw_name, "")
                } else {
                    let first_space = raw_name.find(' ').unwrap();
                    (&raw_name[..first_space], &raw_name[first_space..])
                }
            } else {
                (raw_name, "")
            };

            if contains_ignore_ascii_case(BUILT_IN_WINDOWS_PROFILE_FOLDERS, name)
                && !explicit_user.is_some_and(|u| u.eq_ignore_ascii_case(name))
            {
                return None;
            }
            count += 1;
            Some(format!("{prefix}<user>{keep_tail}"))
        });

        text = replace_with_context(&text, &r.unix_user_path, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(prev) = prev_char(src, full.start())
                && (prev.is_ascii_alphanumeric() || matches!(prev, '_' | ':'))
            {
                return None;
            }
            let name = &caps["name"];
            if name == "<user>"
                || (name.eq_ignore_ascii_case("Shared")
                    && !explicit_user.is_some_and(|u| u.eq_ignore_ascii_case(name)))
            {
                return None;
            }
            count += 1;
            Some(format!("{}<user>", &caps["prefix"]))
        });

        // Stage 5: USB / FTDI / J-Link / SerialNumber serials
        text = r
            .usb_serial
            .replace_all(&text, |caps: &Captures<'_>| {
                let sn = &caps["sn"];
                if sn == "<serial>" {
                    return caps[0].to_owned();
                }
                count += 1;
                format!("{}<serial>", &caps["prefix"])
            })
            .into_owned();

        text = r
            .ftdi_serial
            .replace_all(&text, |caps: &Captures<'_>| {
                let sn = &caps["sn"];
                if sn == "<serial>" {
                    return caps[0].to_owned();
                }
                count += 1;
                format!("{}<serial>", &caps["prefix"])
            })
            .into_owned();

        text = replace_with_context(&text, &r.serial_kv, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(next) = next_char(src, full.end())
                && (next.is_ascii_alphanumeric() || matches!(next, '_' | '-'))
            {
                return None;
            }
            let sn = &caps["sn"];
            if contains_ignore_ascii_case(NON_SERIAL_LITERAL_VALUES, sn) {
                return None;
            }
            count += 1;
            Some(format!("{}<serial>", &caps["prefix"]))
        });

        text = replace_with_context(&text, &r.serial_spaced, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(next) = next_char(src, full.end())
                && (next.is_ascii_alphanumeric() || matches!(next, '_' | '-'))
            {
                return None;
            }
            let sn = &caps["sn"];
            if !sn.bytes().any(|b| b.is_ascii_digit()) {
                return None;
            }
            if contains_ignore_ascii_case(NON_SERIAL_LITERAL_VALUES, sn) {
                return None;
            }
            count += 1;
            Some(format!("{}<serial>", &caps["prefix"]))
        });

        // Stage 6: IPv6 (must run BEFORE Stage 7 IPv4 so `::ffff:192.168.1.1` -> `<ipv6>`)
        text = replace_with_context(&text, &r.ipv6_candidate, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(prev) = prev_char(src, full.start())
                && (prev.is_ascii_alphanumeric() || matches!(prev, '_' | ':'))
            {
                return None;
            }
            if let Some(next) = next_char(src, full.end())
                && (next.is_ascii_alphanumeric() || matches!(next, '_' | ':' | '.'))
            {
                return None;
            }
            let raw = full.as_str();
            let mut candidate = raw;
            let mut trailing_colon = false;
            if candidate.ends_with(':') && !candidate.ends_with("::") {
                candidate = &candidate[..candidate.len() - 1];
                trailing_colon = true;
            }
            if candidate.len() <= 2 || candidate == "::" {
                return None;
            }
            let mut colon_count = 0usize;
            let mut has_hex = false;
            for b in candidate.bytes() {
                if b == b':' {
                    colon_count += 1;
                } else if b.is_ascii_hexdigit() {
                    has_hex = true;
                }
            }
            if colon_count < 2 || !has_hex {
                return None;
            }
            // Strip optional zone id (`%12`, `%eth0`) before parsing with Ipv6Addr
            let addr_part = candidate.split('%').next().unwrap_or(candidate);
            if addr_part.parse::<Ipv6Addr>().is_err() {
                return None;
            }
            count += 1;
            Some(if trailing_colon {
                "<ipv6>:".to_owned()
            } else {
                "<ipv6>".to_owned()
            })
        });

        // Stage 7: Non-loopback IPv4 with exact 28 UTF-16 code-unit lookback
        text = replace_with_context(&text, &r.ipv4, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(prev) = prev_char(src, full.start())
                && (prev.is_alphanumeric() || matches!(prev, '_' | '.'))
            {
                return None;
            }
            if let Some(next) = next_char(src, full.end())
                && (next.is_alphanumeric() || matches!(next, '_' | '.'))
            {
                return None;
            }
            let val = full.as_str();
            if val == "127.0.0.1" || val == "0.0.0.0" {
                return None;
            }
            let preceding = slice_prev_utf16_units(src, full.start(), 28);
            if is_version_context(preceding) {
                return None;
            }
            count += 1;
            Some("<ip>".to_owned())
        });

        // Stage 8: Explicit MachineName
        if let Some(machine_name) = options
            .and_then(|o| o.machine_name.as_deref())
            .map(str::trim)
            .filter(|m| m.len() >= 2 && *m != "<machine>")
        {
            let escaped = regex::escape(machine_name);
            if let Ok(re) = RegexBuilder::new(&escaped).case_insensitive(true).build() {
                text = replace_with_context(&text, &re, |src, caps| {
                    let full = caps.get(0).unwrap();
                    if let Some(prev) = prev_char(src, full.start())
                        && (prev.is_ascii_alphanumeric() || matches!(prev, '_' | '-'))
                    {
                        return None;
                    }
                    if let Some(next) = next_char(src, full.end())
                        && (next.is_ascii_alphanumeric() || matches!(next, '_' | '-'))
                    {
                        return None;
                    }
                    count += 1;
                    Some("<machine>".to_owned())
                });
            }
        }

        // Stage 9: Explicit UserName & BaseDirectory-extracted username (context-aware)
        let user_candidates = collect_user_candidates(options);
        for user_name in user_candidates {
            text = redact_user_name_in_contexts(&text, &user_name, &mut count);
        }

        RedactionResult {
            text,
            replacement_count: count,
        }
    }
}

/// Slice up to `max_utf16_units` UTF-16 code units strictly preceding `byte_idx`
/// without ever slicing inside a multi-byte UTF-8 character.
#[must_use]
pub(crate) fn slice_prev_utf16_units(s: &str, byte_idx: usize, max_utf16_units: usize) -> &str {
    let prefix = &s[..byte_idx];
    let mut start_byte = byte_idx;
    let mut units = 0usize;
    for (bi, ch) in prefix.char_indices().rev() {
        let u = ch.len_utf16();
        if units + u > max_utf16_units {
            break;
        }
        units += u;
        start_byte = bi;
        if units == max_utf16_units {
            break;
        }
    }
    &s[start_byte..byte_idx]
}

fn is_version_context(preceding: &str) -> bool {
    if preceding.trim_end().is_empty() {
        return false;
    }
    rx().version_ctx_suffix.is_match(preceding)
}

fn collect_user_candidates(options: Option<&PrivacyRedactionOptions>) -> Vec<String> {
    let mut result = Vec::with_capacity(2);
    let Some(options) = options else {
        return result;
    };

    let mut try_add = |candidate: Option<&str>| {
        let Some(raw) = candidate else {
            return;
        };
        let trimmed = raw.trim();
        if trimmed.len() < 2
            || trimmed == "<user>"
            || contains_ignore_ascii_case(BUILT_IN_WINDOWS_PROFILE_FOLDERS, trimmed)
        {
            return;
        }
        if !result.iter().any(|existing: &String| existing.eq_ignore_ascii_case(trimmed)) {
            result.push(trimmed.to_owned());
        }
    };

    try_add(options.user_name.as_deref());

    if let Some(base_dir) = options.base_directory.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let r = rx();
        if let Some(caps) = r.win_user_path.captures(base_dir) {
            let full = caps.get(0).unwrap();
            let raw_name = &caps["name"];
            let name = if raw_name.contains(' ')
                && !matches!(next_char(base_dir, full.end()), Some('/' | '\\'))
            {
                raw_name.split(' ').next().unwrap_or(raw_name)
            } else {
                raw_name
            };
            try_add(Some(name));
        } else if let Some(caps) = r.unix_user_path.captures(base_dir) {
            try_add(Some(&caps["name"]));
        }
    }

    result
}

fn redact_user_name_in_contexts(text: &str, user_name: &str, count: &mut usize) -> String {
    let escaped = regex::escape(user_name);
    let ci = |pat: &str| RegexBuilder::new(pat).case_insensitive(true).build().ok();
    let mut out = text.to_owned();

    // 9a. Auth key-value: user=alice, username: alice, "user": "alice", 用户：alice
    let auth_pat = format!(
        r#"(?P<prefix>(?:\b(?:user(?:name)?|account|login|owner)\b["']?|用户|用户名|账号)\s*[:=：]\s*)(?:"{escaped}"|'{escaped}'|{escaped})"#
    );
    if let Some(re) = ci(&auth_pat) {
        out = replace_with_context(&out, &re, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(next) = next_char(src, full.end())
                && (next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
            {
                return None;
            }
            let prefix = &caps["prefix"];
            let tail = &full.as_str()[prefix.len()..];
            let quote = if tail.starts_with('"') && tail.ends_with('"') {
                "\""
            } else if tail.starts_with('\'') && tail.ends_with('\'') {
                "'"
            } else {
                ""
            };
            *count += 1;
            Some(format!("{prefix}{quote}<user>{quote}"))
        });
    }

    // 9b. Domain\user: CORP\alice (exclude single drive letter like C:\)
    let domain_pat = format!(r"(?P<prefix>\b[A-Za-z0-9._-]{{2,64}}\\){escaped}");
    if let Some(re) = ci(&domain_pat) {
        out = replace_with_context(&out, &re, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(prev) = prev_char(src, full.start())
                && matches!(prev, '\\' | '/')
            {
                return None;
            }
            if let Some(next) = next_char(src, full.end())
                && (next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '\\' | '-'))
            {
                return None;
            }
            *count += 1;
            Some(format!("{}<user>", &caps["prefix"]))
        });
    }

    // 9c. Host key-value & domain suffixes
    let host_kv_pat = format!(
        r#"(?P<prefix>(?:\b(?:host(?:name)?|machine|computer)\b["']?|主机|机器)\s*[:=：]\s*){escaped}"#
    );
    if let Some(re) = ci(&host_kv_pat) {
        out = replace_with_context(&out, &re, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(next) = next_char(src, full.end())
                && (next.is_ascii_alphanumeric() || matches!(next, '_' | '-'))
            {
                return None;
            }
            *count += 1;
            Some(format!("{}<user>", &caps["prefix"]))
        });
    }

    let host_domain_pat = format!(r"{escaped}(?P<suffix>\.(?:local|lan|internal|corp|home)\b)");
    if let Some(re) = ci(&host_domain_pat) {
        out = replace_with_context(&out, &re, |src, caps| {
            let full = caps.get(0).unwrap();
            if let Some(prev) = prev_char(src, full.start())
                && (prev.is_ascii_alphanumeric() || matches!(prev, '.' | '_' | '-'))
            {
                return None;
            }
            *count += 1;
            Some(format!("<user>{}", &caps["suffix"]))
        });
    }

    // 9d. Path segment: \alice\ or /alice/ (skip standard system/project folder names)
    if !contains_ignore_ascii_case(STANDARD_SYSTEM_OR_PROJECT_FOLDERS, user_name) {
        let path_seg_pat = format!(r"(?P<sep>[\\/]){escaped}");
        if let Some(re) = ci(&path_seg_pat) {
            out = replace_with_context(&out, &re, |src, caps| {
                let full = caps.get(0).unwrap();
                let ok_after = match next_char(src, full.end()) {
                    None => true,
                    Some(c) => {
                        c.is_whitespace()
                            || matches!(
                                c,
                                '\\' | '/' | '"' | '\'' | '）' | ')' | ',' | ';' | ']' | '，' | '。'
                            )
                    }
                };
                if !ok_after {
                    return None;
                }
                *count += 1;
                Some(format!("{}<user>", &caps["sep"]))
            });
        }
    }

    out
}

fn prev_char(s: &str, byte_idx: usize) -> Option<char> {
    s[..byte_idx].chars().next_back()
}

fn next_char(s: &str, byte_idx: usize) -> Option<char> {
    s[byte_idx..].chars().next()
}

/// Non-overlapping regex replacement where the callback sees the full source string
/// for O(1) lookbehind/lookahead character checks.
fn replace_with_context<F>(src: &str, re: &Regex, mut f: F) -> String
where
    F: FnMut(&str, &Captures<'_>) -> Option<String>,
{
    let mut out = String::with_capacity(src.len());
    let mut last_end = 0usize;
    let mut changed = false;

    for caps in re.captures_iter(src) {
        let m = caps.get(0).unwrap();
        if m.start() < last_end {
            continue;
        }
        if let Some(replacement) = f(src, &caps) {
            out.push_str(&src[last_end..m.start()]);
            out.push_str(&replacement);
            last_end = m.end();
            changed = true;
        }
    }

    if !changed {
        return src.to_owned();
    }
    out.push_str(&src[last_end..]);
    out
}
