//! Lightweight SemVer 2.0 version parser and comparator (compatible with optional leading `v`/`V`,
//! optional 4th revision segment, `-prerelease`, and `+build` metadata).
//!
//! 1:1 port of `SerialTool.Core/Updating/AppSemVer.cs`.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("无效的版本号格式: '{0}'")]
pub struct SemVerError(pub String);

/// SemVer 2.0 version struct with optional 4th revision segment.
#[derive(Debug, Clone, Default)]
pub struct AppSemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub revision: u32,
    pub prerelease: String,
    pub build_metadata: String,
}

impl AppSemVer {
    #[must_use]
    pub fn new(
        major: u32,
        minor: u32,
        patch: u32,
        revision: u32,
        prerelease: Option<&str>,
        build_metadata: Option<&str>,
    ) -> Self {
        Self {
            major,
            minor,
            patch,
            revision,
            prerelease: prerelease.map(|s| s.trim().to_owned()).unwrap_or_default(),
            build_metadata: build_metadata.map(|s| s.trim().to_owned()).unwrap_or_default(),
        }
    }

    #[must_use]
    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }

    pub fn parse(input: &str) -> Result<Self, SemVerError> {
        Self::try_parse(Some(input)).ok_or_else(|| SemVerError(input.to_owned()))
    }

    #[must_use]
    pub fn try_parse(input: Option<&str>) -> Option<Self> {
        let mut s = input?.trim();
        if s.is_empty() {
            return None;
        }
        if let Some(rest) = s.strip_prefix(['v', 'V']) {
            s = rest.trim_start();
            if s.is_empty() {
                return None;
            }
        }

        // 1. Strip +build metadata
        let mut build = "";
        if let Some(plus_idx) = s.find('+') {
            build = &s[plus_idx + 1..];
            if build.is_empty() {
                return None;
            }
            s = &s[..plus_idx];
        }

        // 2. Strip -prerelease
        let mut pre = "";
        if let Some(dash_idx) = s.find('-') {
            pre = &s[dash_idx + 1..];
            if !is_valid_prerelease(pre) {
                return None;
            }
            s = &s[..dash_idx];
        }

        if s.is_empty() {
            return None;
        }

        // 3. Parse Major.Minor[.Patch[.Revision]] (2..=4 segments)
        let mut nums = [0u32; 4];
        let mut seg_count = 0usize;
        for token in s.split('.') {
            if seg_count >= 4 || token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let val: u32 = token.parse().ok()?;
            nums[seg_count] = val;
            seg_count += 1;
        }
        if seg_count < 2 {
            return None;
        }

        Some(Self {
            major: nums[0],
            minor: nums[1],
            patch: nums[2],
            revision: nums[3],
            prerelease: pre.to_owned(),
            build_metadata: build.to_owned(),
        })
    }

    /// Normalized version string without leading `v` or `+build` (e.g., `"1.6.0"` or `"1.6.0-preview.4"`).
    #[must_use]
    pub fn to_normalized_string(&self) -> String {
        let core = if self.revision > 0 {
            format!("{}.{}.{}.{}", self.major, self.minor, self.patch, self.revision)
        } else {
            format!("{}.{}.{}", self.major, self.minor, self.patch)
        };
        if self.prerelease.is_empty() {
            core
        } else {
            format!("{core}-{}", self.prerelease)
        }
    }

    /// Standard git tag string (`"v1.6.0"`).
    #[must_use]
    pub fn to_tag_string(&self) -> String {
        format!("v{}", self.to_normalized_string())
    }
}

fn is_valid_prerelease(pre: &str) -> bool {
    if pre.is_empty() {
        return false;
    }
    for part in pre.split('.') {
        if part.is_empty() {
            return false;
        }
        if !part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
    }
    true
}

fn compare_prerelease_identifier(a: &str, b: &str) -> Ordering {
    let a_num = !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit());
    let b_num = !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit());

    if a_num && b_num {
        let a_trim = trim_leading_zeros(a);
        let b_trim = trim_leading_zeros(b);
        return a_trim.len().cmp(&b_trim.len()).then_with(|| a_trim.cmp(b_trim));
    }

    if a_num != b_num {
        return if a_num { Ordering::Less } else { Ordering::Greater };
    }

    a.cmp(b)
}

fn trim_leading_zeros(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut idx = 0usize;
    while idx + 1 < bytes.len() && bytes[idx] == b'0' {
        idx += 1;
    }
    &s[idx..]
}

impl Ord for AppSemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| self.revision.cmp(&other.revision))
            .then_with(|| {
                match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => {
                        let mut a_it = self.prerelease.split('.');
                        let mut b_it = other.prerelease.split('.');
                        loop {
                            match (a_it.next(), b_it.next()) {
                                (Some(a_seg), Some(b_seg)) => {
                                    let c = compare_prerelease_identifier(a_seg, b_seg);
                                    if c != Ordering::Equal {
                                        return c;
                                    }
                                }
                                (None, None) => return Ordering::Equal,
                                (None, Some(_)) => return Ordering::Less,
                                (Some(_), None) => return Ordering::Greater,
                            }
                        }
                    }
                }
            })
    }
}

impl PartialOrd for AppSemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for AppSemVer {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for AppSemVer {}

impl Hash for AppSemVer {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.major.hash(state);
        self.minor.hash(state);
        self.patch.hash(state);
        self.revision.hash(state);
        self.prerelease.hash(state);
    }
}

impl fmt::Display for AppSemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_normalized_string())
    }
}
