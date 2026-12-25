//! Streaming single-template and multi-template parallel frame parsers.
//!
//! 1:1 port of `SerialTool.Core/Framing/FrameParser.cs`.
//! Uses precompiled templates, head-cursor compaction, zero-allocation span probing,
//! footer resync probing, and timeout framing.

use std::time::SystemTime;

use memchr::memmem;

use crate::checksum::{self, ChecksumAlgorithm};
use crate::framing::template::{FrameField, FrameTemplate, TemplateValidationError};
use crate::hex;

/// Parsed frame (both valid and checksum/footer-error frames).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFrame {
    pub ts: SystemTime,
    pub raw: Vec<u8>,
    pub ok: bool,
    pub error: String,
    pub template_name: String,
    /// Offset of command field in `raw` (`-1` if absent).
    pub command_offset: i32,
    pub payload_offset: usize,
    pub payload_length: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseStatus {
    Frame,
    NeedMore,
    Mismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompiledFieldKind {
    Data,
    Cmd,
    Addr,
    Fixed,
    Length,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompiledLengthScope {
    Payload,
    CmdAndPayload,
    Total,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompiledChecksumScope {
    All,
    AfterHeader,
    Payload,
}

#[derive(Debug, Clone, Copy)]
struct TryResult {
    status: ParseStatus,
    total_len: usize,
    check_ok: bool,
    command_offset: i32,
    payload_offset: usize,
    payload_length: usize,
    garbage_len: usize,
    frame_len: usize,
}

impl TryResult {
    const NEED_MORE: Self = Self {
        status: ParseStatus::NeedMore,
        total_len: 0,
        check_ok: false,
        command_offset: 0,
        payload_offset: 0,
        payload_length: 0,
        garbage_len: 0,
        frame_len: 0,
    };

    const MISMATCH: Self = Self {
        status: ParseStatus::Mismatch,
        total_len: 0,
        check_ok: false,
        command_offset: 0,
        payload_offset: 0,
        payload_length: 0,
        garbage_len: 0,
        frame_len: 0,
    };
}

struct CompiledField {
    field: FrameField,
    kind: CompiledFieldKind,
    length_scope: CompiledLengthScope,
    match_bytes: Vec<u8>,
}

struct CompiledTemplate {
    template: FrameTemplate,
    header: Vec<u8>,
    footer: Vec<u8>,
    checksum_alg: ChecksumAlgorithm,
    checksum_size: usize,
    reverse_checksum: bool,
    checksum_scope: CompiledChecksumScope,
    timeout_ms: u64,
    is_timeout_mode: bool,
    effective_use_length: bool,
    effective_scan_to_footer: bool,
    fields: Vec<CompiledField>,
    cmd_bytes_total: usize,
    non_data_bytes_total: usize,
    after_data_bytes_total: usize,
    max_frame_length: usize,
}

impl CompiledTemplate {
    fn new(template: FrameTemplate) -> Result<Self, TemplateValidationError> {
        template.validate()?;
        let header = hex::try_parse(Some(&template.header))
            .ok_or_else(|| TemplateValidationError(format!("HEX 非法: {}", template.header)))?;
        let footer = hex::try_parse(Some(&template.footer))
            .ok_or_else(|| TemplateValidationError(format!("HEX 非法: {}", template.footer)))?;
        let checksum_alg = template.checksum_alg();
        let checksum_size = checksum::size_of(checksum_alg);
        let reverse_checksum =
            checksum_size > 1 && template.checksum_big_endian != checksum::wire_is_big_endian(checksum_alg);
        let checksum_scope = parse_checksum_scope(&template.checksum_scope);
        let framing_mode = if template.framing_mode.is_empty() {
            "length"
        } else {
            template.framing_mode.as_str()
        };
        let timeout_ms = if template.timeout_ms > 0 {
            template.timeout_ms as u64
        } else {
            20
        };
        let is_timeout_mode = framing_mode == "timeout";

        let mut fields = Vec::with_capacity(template.fields.len());
        let mut cmd_total = 0usize;
        let mut non_data_total = 0usize;
        let mut after_data_total = 0usize;
        let mut seen_data = false;
        let mut has_length_field = false;
        let mut data_scan_flag = false;

        for f in &template.fields {
            let kind = parse_field_kind(&f.kind);
            let len_scope = parse_length_scope(&f.length_scope);
            let match_bytes = if f.match_hex.trim().is_empty() {
                Vec::new()
            } else {
                hex::try_parse(Some(&f.match_hex))
                    .ok_or_else(|| TemplateValidationError(format!("HEX 非法: {}", f.match_hex)))?
            };

            if kind == CompiledFieldKind::Data {
                seen_data = true;
                data_scan_flag = f.scan_to_footer;
            } else {
                let sz = f.size.max(0) as usize;
                non_data_total += sz;
                if kind == CompiledFieldKind::Cmd {
                    cmd_total += sz;
                }
                if kind == CompiledFieldKind::Length {
                    has_length_field = true;
                }
                if seen_data {
                    after_data_total += sz;
                }
            }

            fields.push(CompiledField {
                field: f.clone(),
                kind,
                length_scope: len_scope,
                match_bytes,
            });
        }

        let effective_use_length = framing_mode == "length" && has_length_field;
        let effective_scan_to_footer = !footer.is_empty()
            && (framing_mode == "footer"
                || (framing_mode == "length" && !has_length_field && data_scan_flag));
        let max_frame_length = template.max_frame_length.max(16) as usize;

        Ok(Self {
            template,
            header,
            footer,
            checksum_alg,
            checksum_size,
            reverse_checksum,
            checksum_scope,
            timeout_ms,
            is_timeout_mode,
            effective_use_length,
            effective_scan_to_footer,
            fields,
            cmd_bytes_total: cmd_total,
            non_data_bytes_total: non_data_total,
            after_data_bytes_total: after_data_total,
            max_frame_length,
        })
    }
}

/// Single-template streaming frame parser.
pub struct FrameParser {
    ct: CompiledTemplate,
    buf: Vec<u8>,
    head: usize,
    last_feed_ms: Option<u64>,
    dropped_bytes: u64,
}

impl FrameParser {
    const COMPACT_THRESHOLD: usize = 4096;

    pub fn new(template: FrameTemplate) -> Result<Self, TemplateValidationError> {
        let ct = CompiledTemplate::new(template)?;
        Ok(Self {
            ct,
            buf: Vec::with_capacity(1024),
            head: 0,
            last_feed_ms: None,
            dropped_bytes: 0,
        })
    }

    #[must_use]
    pub const fn dropped_bytes(&self) -> u64 {
        self.dropped_bytes
    }

    fn available(&self) -> usize {
        self.buf.len() - self.head
    }

    fn current_span(&self) -> &[u8] {
        &self.buf[self.head..]
    }

    fn consume(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        self.head += count;
        if self.head >= self.buf.len() {
            self.buf.clear();
            self.head = 0;
        } else if self.head >= Self::COMPACT_THRESHOLD || self.head * 2 >= self.buf.len() {
            self.buf.drain(..self.head);
            self.head = 0;
        }
    }

    /// Feed incoming bytes using wall clock milliseconds (returns emitted frames).
    pub fn feed(&mut self, data: &[u8]) -> Vec<ParsedFrame> {
        self.feed_at(data, now_unix_ms())
    }

    /// Feed incoming bytes with an explicit monotonic/UTC millisecond timestamp.
    pub fn feed_at(&mut self, data: &[u8], now_ms: u64) -> Vec<ParsedFrame> {
        let mut emitted = Vec::new();
        self.feed_at_into(data, now_ms, &mut emitted);
        emitted
    }

    /// Feed incoming bytes into caller-provided `out` vec (zero extra vec alloc on hot paths).
    pub fn feed_at_into(&mut self, data: &[u8], now_ms: u64, out: &mut Vec<ParsedFrame>) {
        if self.ct.is_timeout_mode
            && self.available() > 0
            && let Some(last) = self.last_feed_ms
            && now_ms.saturating_sub(last) >= self.ct.timeout_ms
        {
            self.flush_timeout_core(out);
        }

        if !data.is_empty() {
            self.buf.extend_from_slice(data);
            self.last_feed_ms = Some(now_ms);
        }

        if self.ct.is_timeout_mode {
            self.trim_leading_garbage_for_timeout();
            if self.available() >= self.ct.max_frame_length {
                self.flush_timeout_core(out);
            }
            return;
        }

        while self.available() > 0 {
            let r = try_parse(&self.ct, self.current_span(), true);
            match r.status {
                ParseStatus::Frame => {
                    let raw = self.current_span()[r.garbage_len..r.garbage_len + r.frame_len].to_vec();
                    let err = if r.check_ok {
                        String::new()
                    } else {
                        build_verify_error(&self.ct, &raw, r.payload_offset, r.payload_length)
                    };
                    self.dropped_bytes += r.garbage_len as u64;
                    self.consume(r.total_len);
                    out.push(ParsedFrame {
                        ts: SystemTime::now(),
                        raw,
                        ok: r.check_ok,
                        error: err,
                        template_name: self.ct.template.name.clone(),
                        command_offset: r.command_offset,
                        payload_offset: r.payload_offset,
                        payload_length: r.payload_length,
                    });
                }
                ParseStatus::NeedMore => {
                    if let Some(idx) = memmem::find(self.current_span(), &self.ct.header)
                        && idx > 0
                    {
                        self.dropped_bytes += idx as u64;
                        self.consume(idx);
                    }
                    return;
                }
                ParseStatus::Mismatch => {
                    let span_len = self.available();
                    match memmem::find(self.current_span(), &self.ct.header) {
                        None => {
                            let keep = self.ct.header.len().saturating_sub(1);
                            if span_len > keep {
                                let drop = span_len - keep;
                                self.dropped_bytes += drop as u64;
                                self.consume(drop);
                            }
                            return;
                        }
                        Some(idx) if idx > 0 => {
                            self.dropped_bytes += idx as u64;
                            self.consume(idx);
                        }
                        Some(_) => {}
                    }
                    self.dropped_bytes += 1;
                    self.consume(1);
                }
            }
        }
    }

    /// Flush timeout-framed pending buffer if idle >= `timeout_ms`.
    pub fn flush_timeout(&mut self, now_ms: u64) -> Vec<ParsedFrame> {
        let mut emitted = Vec::new();
        self.flush_timeout_into(now_ms, &mut emitted);
        emitted
    }

    pub fn flush_timeout_into(&mut self, now_ms: u64, out: &mut Vec<ParsedFrame>) {
        if !self.ct.is_timeout_mode || self.available() == 0 {
            return;
        }
        let Some(last) = self.last_feed_ms else {
            return;
        };
        if now_ms.saturating_sub(last) < self.ct.timeout_ms {
            return;
        }
        self.flush_timeout_core(out);
    }

    /// Clear buffered bytes and timeout state.
    pub fn reset(&mut self) {
        self.buf.clear();
        self.head = 0;
        self.last_feed_ms = None;
    }

    fn trim_leading_garbage_for_timeout(&mut self) {
        if self.available() == 0 {
            return;
        }
        let span_len = self.available();
        match memmem::find(self.current_span(), &self.ct.header) {
            None => {
                let keep = self.ct.header.len().saturating_sub(1);
                if span_len > keep {
                    let drop = span_len - keep;
                    self.dropped_bytes += drop as u64;
                    self.consume(drop);
                }
            }
            Some(idx) if idx > 0 => {
                self.dropped_bytes += idx as u64;
                self.consume(idx);
            }
            Some(_) => {}
        }
    }

    fn flush_timeout_core(&mut self, out: &mut Vec<ParsedFrame>) {
        while self.available() > 0 {
            let r = try_parse_timeout(&self.ct, self.current_span());
            if r.status == ParseStatus::Frame {
                let raw = self.current_span()[r.garbage_len..r.garbage_len + r.frame_len].to_vec();
                let err = if r.check_ok {
                    String::new()
                } else {
                    build_verify_error(&self.ct, &raw, r.payload_offset, r.payload_length)
                };
                self.dropped_bytes += r.garbage_len as u64;
                self.consume(r.total_len);
                out.push(ParsedFrame {
                    ts: SystemTime::now(),
                    raw,
                    ok: r.check_ok,
                    error: err,
                    template_name: self.ct.template.name.clone(),
                    command_offset: r.command_offset,
                    payload_offset: r.payload_offset,
                    payload_length: r.payload_length,
                });
            } else {
                let drop = self.available();
                self.dropped_bytes += drop as u64;
                self.consume(drop);
            }
        }
        self.last_feed_ms = None;
    }
}

/// Multi-template parallel parser with priority arbitration and mixed streaming + timeout templates.
pub struct MultiFrameParser {
    templates: Vec<CompiledTemplate>,
    has_timeout_templates: bool,
    min_timeout_ms: u64,
    min_keep_bytes: usize,
    buf: Vec<u8>,
    head: usize,
    last_feed_ms: Option<u64>,
    dropped_bytes: u64,
}

impl MultiFrameParser {
    const HOLD_LIMIT: usize = 4096;
    const COMPACT_THRESHOLD: usize = 4096;

    pub fn new(templates: Vec<FrameTemplate>) -> Result<Self, TemplateValidationError> {
        if templates.is_empty() {
            return Err(TemplateValidationError("至少需要一个模板".to_owned()));
        }
        let mut compiled = Vec::with_capacity(templates.len());
        let mut has_timeout = false;
        let mut min_timeout = u64::MAX;
        let mut min_keep = usize::MAX;

        for t in templates {
            let ct = CompiledTemplate::new(t)?;
            if ct.is_timeout_mode {
                has_timeout = true;
                min_timeout = min_timeout.min(ct.timeout_ms);
            }
            let keep = ct.header.len().saturating_sub(1);
            min_keep = min_keep.min(keep);
            compiled.push(ct);
        }

        Ok(Self {
            templates: compiled,
            has_timeout_templates: has_timeout,
            min_timeout_ms: if has_timeout { min_timeout } else { 0 },
            min_keep_bytes: if min_keep == usize::MAX { 0 } else { min_keep },
            buf: Vec::with_capacity(1024),
            head: 0,
            last_feed_ms: None,
            dropped_bytes: 0,
        })
    }

    #[must_use]
    pub const fn dropped_bytes(&self) -> u64 {
        self.dropped_bytes
    }

    fn available(&self) -> usize {
        self.buf.len() - self.head
    }

    fn current_span(&self) -> &[u8] {
        &self.buf[self.head..]
    }

    fn consume(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        self.head += count;
        if self.head >= self.buf.len() {
            self.buf.clear();
            self.head = 0;
        } else if self.head >= Self::COMPACT_THRESHOLD || self.head * 2 >= self.buf.len() {
            self.buf.drain(..self.head);
            self.head = 0;
        }
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<ParsedFrame> {
        self.feed_at(data, now_unix_ms())
    }

    pub fn feed_at(&mut self, data: &[u8], now_ms: u64) -> Vec<ParsedFrame> {
        let mut out = Vec::new();
        self.feed_at_into(data, now_ms, &mut out);
        out
    }

    pub fn feed_at_into(&mut self, data: &[u8], now_ms: u64, out: &mut Vec<ParsedFrame>) {
        if self.has_timeout_templates
            && self.available() > 0
            && let Some(last) = self.last_feed_ms
            && now_ms.saturating_sub(last) >= self.min_timeout_ms
        {
            self.flush_timeout_into(now_ms, out);
        }

        if !data.is_empty() {
            self.buf.extend_from_slice(data);
            self.last_feed_ms = Some(now_ms);
        }

        self.parse_loop(out);
    }

    pub fn flush_timeout(&mut self, now_ms: u64) -> Vec<ParsedFrame> {
        let mut out = Vec::new();
        self.flush_timeout_into(now_ms, &mut out);
        out
    }

    pub fn flush_timeout_into(&mut self, now_ms: u64, out: &mut Vec<ParsedFrame>) {
        if !self.has_timeout_templates || self.available() == 0 {
            return;
        }
        let Some(last) = self.last_feed_ms else {
            return;
        };
        let idle_ms = now_ms.saturating_sub(last);
        if idle_ms < self.min_timeout_ms {
            return;
        }

        while self.available() > 0 {
            let mut best_error: Option<(TryResult, usize)> = None;
            let mut matched_idx: Option<(TryResult, usize)> = None;
            let mut any_pending_longer = false;

            {
                let span = self.current_span();
                for (ti, ct) in self.templates.iter().enumerate() {
                    if !ct.is_timeout_mode {
                        continue;
                    }
                    if idle_ms < ct.timeout_ms {
                        any_pending_longer = true;
                        continue;
                    }
                    let r = try_parse_timeout(ct, span);
                    if r.status != ParseStatus::Frame {
                        continue;
                    }
                    if r.check_ok {
                        matched_idx = Some((r, ti));
                        break;
                    }
                    if best_error.is_none() {
                        best_error = Some((r, ti));
                    }
                }
            }

            if let Some((r, ti)) = matched_idx {
                let raw = self.current_span()[r.garbage_len..r.garbage_len + r.frame_len].to_vec();
                let name = self.templates[ti].template.name.clone();
                self.dropped_bytes += r.garbage_len as u64;
                self.consume(r.total_len);
                out.push(ParsedFrame {
                    ts: SystemTime::now(),
                    raw,
                    ok: true,
                    error: String::new(),
                    template_name: name,
                    command_offset: r.command_offset,
                    payload_offset: r.payload_offset,
                    payload_length: r.payload_length,
                });
                self.parse_loop(out);
                continue;
            }

            if let Some((err, ti)) = best_error {
                let raw = self.current_span()[err.garbage_len..err.garbage_len + err.frame_len].to_vec();
                let err_msg = build_verify_error(&self.templates[ti], &raw, err.payload_offset, err.payload_length);
                let name = self.templates[ti].template.name.clone();
                self.dropped_bytes += err.garbage_len as u64;
                self.consume(err.total_len);
                out.push(ParsedFrame {
                    ts: SystemTime::now(),
                    raw,
                    ok: false,
                    error: err_msg,
                    template_name: name,
                    command_offset: err.command_offset,
                    payload_offset: err.payload_offset,
                    payload_length: err.payload_length,
                });
                self.parse_loop(out);
                continue;
            }

            if any_pending_longer {
                break;
            }

            let any_streaming_waiting = {
                let span = self.current_span();
                self.templates
                    .iter()
                    .filter(|ct| !ct.is_timeout_mode)
                    .any(|ct| try_parse(ct, span, true).status == ParseStatus::NeedMore)
            };
            if !any_streaming_waiting {
                let drop = self.available();
                self.dropped_bytes += drop as u64;
                self.consume(drop);
            }
            break;
        }

        if self.available() == 0 {
            self.last_feed_ms = None;
        }
    }

    pub fn reset(&mut self) {
        self.buf.clear();
        self.head = 0;
        self.last_feed_ms = None;
    }

    fn parse_loop(&mut self, out: &mut Vec<ParsedFrame>) {
        while self.available() > 0 {
            let mut best_error: Option<(TryResult, usize)> = None;
            let mut matched_ok: Option<(TryResult, usize)> = None;
            let mut waiting = false;

            {
                let span = self.current_span();
                for (ti, ct) in self.templates.iter().enumerate() {
                    if ct.is_timeout_mode {
                        if let Some(h_idx) = memmem::find(span, &ct.header) {
                            if span.len() - h_idx >= ct.max_frame_length {
                                let tr = try_parse_timeout(ct, span);
                                if tr.status == ParseStatus::Frame {
                                    if tr.check_ok {
                                        matched_ok = Some((tr, ti));
                                        break;
                                    }
                                    if best_error.is_none() {
                                        best_error = Some((tr, ti));
                                    }
                                }
                            } else {
                                waiting = true;
                            }
                        }
                        continue;
                    }

                    let r = try_parse(ct, span, true);
                    if r.status == ParseStatus::NeedMore {
                        waiting = true;
                    }
                    if r.status != ParseStatus::Frame {
                        continue;
                    }
                    if r.check_ok {
                        matched_ok = Some((r, ti));
                        break;
                    }
                    if best_error.is_none() {
                        best_error = Some((r, ti));
                    }
                }
            }

            if let Some((r, ti)) = matched_ok {
                let raw = self.current_span()[r.garbage_len..r.garbage_len + r.frame_len].to_vec();
                let name = self.templates[ti].template.name.clone();
                self.dropped_bytes += r.garbage_len as u64;
                self.consume(r.total_len);
                out.push(ParsedFrame {
                    ts: SystemTime::now(),
                    raw,
                    ok: true,
                    error: String::new(),
                    template_name: name,
                    command_offset: r.command_offset,
                    payload_offset: r.payload_offset,
                    payload_length: r.payload_length,
                });
                continue;
            }

            if let Some((err, ti)) = best_error {
                let raw = self.current_span()[err.garbage_len..err.garbage_len + err.frame_len].to_vec();
                let err_msg = build_verify_error(&self.templates[ti], &raw, err.payload_offset, err.payload_length);
                let name = self.templates[ti].template.name.clone();
                self.dropped_bytes += err.garbage_len as u64;
                self.consume(err.total_len);
                out.push(ParsedFrame {
                    ts: SystemTime::now(),
                    raw,
                    ok: false,
                    error: err_msg,
                    template_name: name,
                    command_offset: err.command_offset,
                    payload_offset: err.payload_offset,
                    payload_length: err.payload_length,
                });
                continue;
            }

            if waiting {
                if self.available() > Self::HOLD_LIMIT {
                    self.dropped_bytes += 1;
                    self.consume(1);
                    continue;
                }
                return;
            }

            let any_header = {
                let span = self.current_span();
                self.templates
                    .iter()
                    .any(|ct| !ct.header.is_empty() && memmem::find(span, &ct.header).is_some())
            };
            if !any_header {
                let span_len = self.available();
                if span_len > self.min_keep_bytes {
                    let drop = span_len - self.min_keep_bytes;
                    self.dropped_bytes += drop as u64;
                    self.consume(drop);
                }
                return;
            }
            self.dropped_bytes += 1;
            self.consume(1);
        }
    }
}

fn try_parse(ct: &CompiledTemplate, span: &[u8], allow_resync_probe: bool) -> TryResult {
    let header = &ct.header;
    let footer = &ct.footer;
    let ck_size = ct.checksum_size;

    let Some(start) = memmem::find(span, header) else {
        return TryResult::MISMATCH;
    };

    let mut offset = start + header.len();
    let mut cmd_offset: i32 = -1;
    let mut pay_offset: Option<usize> = None;
    let mut pay_len: i64 = -1;
    let mut has_length = false;

    for cf in &ct.fields {
        let f = &cf.field;
        match cf.kind {
            CompiledFieldKind::Cmd => {
                let sz = f.size.max(0) as usize;
                if span.len() < offset + sz {
                    return TryResult::NEED_MORE;
                }
                if !match_field_bytes(span, offset, sz, &cf.match_bytes) {
                    return TryResult::MISMATCH;
                }
                if cmd_offset < 0 {
                    cmd_offset = (offset - start) as i32;
                }
                offset += sz;
            }
            CompiledFieldKind::Addr | CompiledFieldKind::Fixed => {
                let sz = f.size.max(0) as usize;
                if span.len() < offset + sz {
                    return TryResult::NEED_MORE;
                }
                if !match_field_bytes(span, offset, sz, &cf.match_bytes) {
                    return TryResult::MISMATCH;
                }
                offset += sz;
            }
            CompiledFieldKind::Length => {
                let sz = f.size.max(0) as usize;
                if span.len() < offset + sz {
                    return TryResult::NEED_MORE;
                }
                if !ct.effective_use_length {
                    offset += sz;
                    continue;
                }

                let mut v = 0i64;
                for i in 0..sz {
                    let b = i64::from(span[offset + i]);
                    if f.big_endian {
                        v = (v << 8) | b;
                    } else {
                        v |= b << (8 * i);
                    }
                }

                let max_reasonable = ct.max_frame_length as i64 + i64::from(f.length_offset).abs() + 4096;
                if v > max_reasonable {
                    return TryResult::MISMATCH;
                }

                let scope_len = v + i64::from(f.length_offset);
                let computed_pay_len = match cf.length_scope {
                    CompiledLengthScope::CmdAndPayload => scope_len - ct.cmd_bytes_total as i64,
                    CompiledLengthScope::Total => {
                        scope_len
                            - (header.len() + ct.non_data_bytes_total + ck_size + footer.len()) as i64
                    }
                    CompiledLengthScope::Payload => scope_len,
                };

                if computed_pay_len < 0 || computed_pay_len > ct.max_frame_length as i64 {
                    return TryResult::MISMATCH;
                }
                pay_len = computed_pay_len;
                has_length = true;
                offset += sz;
            }
            CompiledFieldKind::Data if ct.effective_scan_to_footer => {
                return try_scan_to_footer(ct, span, start, offset, cmd_offset, allow_resync_probe);
            }
            CompiledFieldKind::Data => {
                let pl = if has_length {
                    pay_len
                } else {
                    i64::from(f.data_fixed_size)
                };
                if pl < 0 || pl > ct.max_frame_length as i64 {
                    return TryResult::MISMATCH;
                }
                pay_len = pl;
                pay_offset = Some(offset - start);
                offset += pl as usize;
            }
        }
    }

    let (pay_offset, pay_len) = match pay_offset {
        Some(po) => (po, pay_len.max(0) as usize),
        None => (offset - start, 0),
    };

    let total_rel = offset - start + ck_size + footer.len();
    if total_rel > ct.max_frame_length {
        return TryResult::MISMATCH;
    }
    if span.len() < start + total_rel {
        return TryResult::NEED_MORE;
    }

    let candidate = &span[start..start + total_rel];
    let check_ok = verify_span(ct, candidate, pay_offset, pay_len);
    TryResult {
        status: ParseStatus::Frame,
        total_len: start + total_rel,
        check_ok,
        command_offset: cmd_offset,
        payload_offset: pay_offset,
        payload_length: pay_len,
        garbage_len: start,
        frame_len: total_rel,
    }
}

fn try_parse_timeout(ct: &CompiledTemplate, span: &[u8]) -> TryResult {
    let Some(start) = memmem::find(span, &ct.header) else {
        return TryResult::MISMATCH;
    };
    let frame_len = (span.len() - start).min(ct.max_frame_length);
    let slice = &span[start..start + frame_len];
    let ck_size = ct.checksum_size;
    let footer_len = ct.footer.len();
    let mut pos = ct.header.len();
    let min_tail = ct.after_data_bytes_total + ck_size + footer_len;
    if slice.len() < pos + min_tail {
        return TryResult::MISMATCH;
    }

    let body_end = slice.len() - ck_size - footer_len;
    let mut cmd_offset: i32 = -1;
    let mut pay_offset: Option<usize> = None;
    let mut pay_len = 0usize;

    for cf in &ct.fields {
        let f = &cf.field;
        match cf.kind {
            CompiledFieldKind::Cmd => {
                let sz = f.size.max(0) as usize;
                if pos + sz > body_end {
                    return TryResult::MISMATCH;
                }
                if !match_field_bytes(slice, pos, sz, &cf.match_bytes) {
                    return TryResult::MISMATCH;
                }
                if cmd_offset < 0 {
                    cmd_offset = pos as i32;
                }
                pos += sz;
            }
            CompiledFieldKind::Addr | CompiledFieldKind::Fixed => {
                let sz = f.size.max(0) as usize;
                if pos + sz > body_end {
                    return TryResult::MISMATCH;
                }
                if !match_field_bytes(slice, pos, sz, &cf.match_bytes) {
                    return TryResult::MISMATCH;
                }
                pos += sz;
            }
            CompiledFieldKind::Length => {
                let sz = f.size.max(0) as usize;
                if pos + sz > body_end {
                    return TryResult::MISMATCH;
                }
                pos += sz;
            }
            CompiledFieldKind::Data => {
                pay_offset = Some(pos);
                let Some(p_end) = body_end.checked_sub(ct.after_data_bytes_total) else {
                    return TryResult::MISMATCH;
                };
                if p_end < pos {
                    return TryResult::MISMATCH;
                }
                pay_len = p_end - pos;
                pos = p_end;
            }
        }
    }

    let pay_offset = pay_offset.unwrap_or(pos);
    let check_ok = verify_span(ct, slice, pay_offset, pay_len);
    TryResult {
        status: ParseStatus::Frame,
        total_len: start + frame_len,
        check_ok,
        command_offset: cmd_offset,
        payload_offset: pay_offset,
        payload_length: pay_len,
        garbage_len: start,
        frame_len,
    }
}

fn try_scan_to_footer(
    ct: &CompiledTemplate,
    span: &[u8],
    start: usize,
    data_start: usize,
    cmd_offset: i32,
    allow_resync_probe: bool,
) -> TryResult {
    let footer = &ct.footer;
    let ck_size = ct.checksum_size;
    let max_len = ct.max_frame_length;
    let mut first_bad: Option<TryResult> = None;
    let mut search_from = data_start;

    while search_from + footer.len() <= span.len() {
        let Some(rel) = memmem::find(&span[search_from..], footer) else {
            break;
        };
        let f_pos = search_from + rel;
        if f_pos < data_start + ck_size {
            search_from = f_pos + 1;
            continue;
        }
        let ck_start = f_pos - ck_size;
        let total_rel = f_pos + footer.len() - start;
        if total_rel > max_len {
            return first_bad.unwrap_or(TryResult::MISMATCH);
        }

        let candidate = &span[start..start + total_rel];
        let pay_offset = data_start - start;
        let pay_len = ck_start - data_start;
        if verify_span(ct, candidate, pay_offset, pay_len) {
            return TryResult {
                status: ParseStatus::Frame,
                total_len: start + total_rel,
                check_ok: true,
                command_offset: cmd_offset,
                payload_offset: pay_offset,
                payload_length: pay_len,
                garbage_len: start,
                frame_len: total_rel,
            };
        }

        if first_bad.is_none() {
            first_bad = Some(TryResult {
                status: ParseStatus::Frame,
                total_len: f_pos + footer.len(),
                check_ok: false,
                command_offset: cmd_offset,
                payload_offset: pay_offset,
                payload_length: pay_len,
                garbage_len: start,
                frame_len: total_rel,
            });
        }
        search_from = f_pos + 1;
    }

    if span.len() - start > max_len {
        return first_bad.unwrap_or(TryResult::MISMATCH);
    }

    if allow_resync_probe
        && let Some(bad) = first_bad
        && bad.total_len > 0
        && bad.total_len < span.len()
    {
        let tail = &span[bad.total_len..];
        if tail.starts_with(&ct.header) {
            let probe = try_parse(ct, tail, false);
            if probe.status == ParseStatus::Frame && probe.check_ok {
                return bad;
            }
        }
    }

    TryResult::NEED_MORE
}

fn verify_span(ct: &CompiledTemplate, candidate: &[u8], pay_offset: usize, pay_len: usize) -> bool {
    let footer = &ct.footer;
    let ck_size = ct.checksum_size;

    if !footer.is_empty() && !candidate.ends_with(footer) {
        return false;
    }
    if ck_size > 0 {
        let ck_input = get_checksum_input_compiled(ct, candidate, pay_offset, pay_len);
        let mut calc = [0u8; 8];
        let written = compute_wire_checksum_compiled(ct, ck_input, &mut calc);
        let actual_start = candidate.len() - ck_size - footer.len();
        let actual = &candidate[actual_start..actual_start + ck_size];
        if calc[..written] != *actual {
            return false;
        }
    }
    true
}

fn build_verify_error(
    ct: &CompiledTemplate,
    candidate: &[u8],
    pay_offset: usize,
    pay_len: usize,
) -> String {
    let footer = &ct.footer;
    let ck_size = ct.checksum_size;

    if !footer.is_empty() && !candidate.ends_with(footer) {
        return "帧尾不匹配".to_owned();
    }
    if ck_size > 0 {
        let ck_input = get_checksum_input_compiled(ct, candidate, pay_offset, pay_len);
        let mut calc = [0u8; 8];
        let written = compute_wire_checksum_compiled(ct, ck_input, &mut calc);
        let actual_start = candidate.len() - ck_size - footer.len();
        let actual = &candidate[actual_start..actual_start + ck_size];
        if calc[..written] != *actual {
            return format!(
                "校验错误(期望 {} 实际 {})",
                hex::encode(&calc[..written]),
                hex::encode(actual)
            );
        }
    }
    String::new()
}

fn get_checksum_input_compiled<'a>(
    ct: &CompiledTemplate,
    raw: &'a [u8],
    pay_offset: usize,
    pay_len: usize,
) -> &'a [u8] {
    let tail_total = ct.checksum_size + ct.footer.len();
    if raw.len() < tail_total {
        return &[];
    }
    let body_end = raw.len() - tail_total;
    match ct.checksum_scope {
        CompiledChecksumScope::AfterHeader => {
            let h = ct.header.len();
            if h <= body_end { &raw[h..body_end] } else { &[] }
        }
        CompiledChecksumScope::Payload => {
            if pay_offset.saturating_add(pay_len) <= body_end {
                &raw[pay_offset..pay_offset + pay_len]
            } else {
                &[]
            }
        }
        CompiledChecksumScope::All => &raw[..body_end],
    }
}

pub(crate) fn get_checksum_input<'a>(
    t: &FrameTemplate,
    raw: &'a [u8],
    header_len: usize,
    ck_size: usize,
    footer_len: usize,
    pay_offset: usize,
    pay_len: usize,
) -> &'a [u8] {
    let tail_total = ck_size + footer_len;
    if raw.len() < tail_total {
        return &[];
    }
    let body_end = raw.len() - tail_total;
    match parse_checksum_scope(&t.checksum_scope) {
        CompiledChecksumScope::AfterHeader => {
            if header_len <= body_end {
                &raw[header_len..body_end]
            } else {
                &[]
            }
        }
        CompiledChecksumScope::Payload => {
            if pay_offset.saturating_add(pay_len) <= body_end {
                &raw[pay_offset..pay_offset + pay_len]
            } else {
                &[]
            }
        }
        CompiledChecksumScope::All => &raw[..body_end],
    }
}

fn compute_wire_checksum_compiled(
    ct: &CompiledTemplate,
    input: &[u8],
    destination: &mut [u8],
) -> usize {
    let written = checksum::compute_into(ct.checksum_alg, input, destination);
    if ct.reverse_checksum {
        destination[..written].reverse();
    }
    written
}

pub(crate) fn compute_wire_checksum(t: &FrameTemplate, input: &[u8]) -> Vec<u8> {
    let alg = t.checksum_alg();
    let mut calc = checksum::compute(alg, input);
    if calc.len() > 1 && t.checksum_big_endian != checksum::wire_is_big_endian(alg) {
        calc.reverse();
    }
    calc
}

pub(crate) fn parse_field_kind(kind: &str) -> CompiledFieldKind {
    match kind {
        "cmd" => CompiledFieldKind::Cmd,
        "addr" => CompiledFieldKind::Addr,
        "fixed" => CompiledFieldKind::Fixed,
        "length" => CompiledFieldKind::Length,
        _ => CompiledFieldKind::Data,
    }
}

pub(crate) fn parse_length_scope(scope: &str) -> CompiledLengthScope {
    match scope {
        "cmdAndPayload" | "cmdPayload" => CompiledLengthScope::CmdAndPayload,
        "total" | "full" => CompiledLengthScope::Total,
        _ => CompiledLengthScope::Payload,
    }
}

pub(crate) fn parse_checksum_scope(scope: &str) -> CompiledChecksumScope {
    match scope {
        "afterHeader" => CompiledChecksumScope::AfterHeader,
        "payload" | "payloadOnly" => CompiledChecksumScope::Payload,
        _ => CompiledChecksumScope::All,
    }
}

pub(crate) fn normalize_length_scope(scope: &str) -> &'static str {
    match scope {
        "cmdAndPayload" | "cmdPayload" => "cmdAndPayload",
        "total" | "full" => "total",
        _ => "payload",
    }
}

fn match_field_bytes(span: &[u8], offset: usize, size: usize, expected: &[u8]) -> bool {
    if expected.is_empty() {
        return true;
    }
    if expected.len() > size || offset + expected.len() > span.len() {
        return false;
    }
    span[offset..offset + expected.len()] == *expected
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
