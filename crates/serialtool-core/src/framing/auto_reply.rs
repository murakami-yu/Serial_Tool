//! Auto-reply rule and matcher for parsed protocol frames and raw byte streams.
//!
//! 1:1 port of `SerialTool.Core/Framing/AutoReply.cs`,
//! while also preserving the Spike `from_hex` / `matches` / `match_bytes` / `reply_bytes` helpers.

use memchr::memmem;

use crate::framing::parser::ParsedFrame;
use crate::hex;
use crate::line_ending::parse_hex;

/// Auto-reply rule (supports both protocol-frame matching and Spike raw-byte matching).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoReplyRule {
    pub name: String,
    pub enabled: bool,
    pub template: String,
    pub command_hex: String,
    pub match_hex: String,
    pub reply_hex: String,
    pub delay_ms: u32,
    pub once: bool,
    /// Pre-parsed match bytes (used by Spike `BackgroundSession`).
    pub match_bytes: Vec<u8>,
    /// Pre-parsed reply bytes (used by Spike `BackgroundSession`).
    pub reply_bytes: Vec<u8>,
}

impl Default for AutoReplyRule {
    fn default() -> Self {
        Self {
            name: "reply1".to_owned(),
            enabled: true,
            template: String::new(),
            command_hex: String::new(),
            match_hex: String::new(),
            reply_hex: String::new(),
            delay_ms: 0,
            once: false,
            match_bytes: Vec::new(),
            reply_bytes: Vec::new(),
        }
    }
}

impl AutoReplyRule {
    /// Spike-compatible constructor from HEX strings.
    pub fn from_hex(
        name: impl Into<String>,
        match_hex: &str,
        reply_hex: &str,
        delay_ms: u32,
        once: bool,
    ) -> Result<Self, crate::line_ending::HexParseError> {
        let match_bytes = parse_hex(match_hex)?;
        let reply_bytes = parse_hex(reply_hex)?;
        Ok(Self {
            name: name.into(),
            enabled: true,
            template: String::new(),
            command_hex: String::new(),
            match_hex: match_hex.to_owned(),
            reply_hex: reply_hex.to_owned(),
            delay_ms,
            once,
            match_bytes,
            reply_bytes,
        })
    }

    /// Spike raw-byte matcher.
    #[must_use]
    pub fn matches(&self, frame: &[u8]) -> bool {
        if !self.enabled || self.reply_bytes.is_empty() {
            return false;
        }
        if self.match_bytes.is_empty() {
            return true;
        }
        memmem::find(frame, &self.match_bytes).is_some()
    }
}

/// Pure-function protocol-frame auto-reply matcher.
pub struct AutoReplyMatcher;

impl AutoReplyMatcher {
    /// Return the first enabled rule matching `f`.
    #[must_use]
    pub fn match_first<'a>(
        rules: &'a [AutoReplyRule],
        f: &ParsedFrame,
    ) -> Option<&'a AutoReplyRule> {
        rules.iter().find(|r| Self::is_match(r, f))
    }

    /// Evaluate whether a single rule matches `f`:
    /// enabled + template + valid non-empty reply HEX + valid command/match HEX + all conditions satisfied.
    #[must_use]
    pub fn is_match(r: &AutoReplyRule, f: &ParsedFrame) -> bool {
        if !r.enabled {
            return false;
        }
        if !r.template.is_empty() && r.template != f.template_name {
            return false;
        }

        let Some(reply) = hex::try_parse(Some(&r.reply_hex)) else {
            return false;
        };
        if reply.is_empty() {
            return false;
        }

        let Some(cmd) = hex::try_parse(Some(&r.command_hex)) else {
            return false;
        };
        let Some(sub) = hex::try_parse(Some(&r.match_hex)) else {
            return false;
        };

        if !cmd.is_empty() {
            if f.command_offset < 0 {
                return false;
            }
            let cs = f.command_offset as usize;
            if cs.saturating_add(cmd.len()) > f.raw.len() {
                return false;
            }
            if f.raw[cs..cs + cmd.len()] != *cmd {
                return false;
            }
        }

        if !sub.is_empty() && memmem::find(&f.raw, &sub).is_none() {
            return false;
        }

        true
    }
}
