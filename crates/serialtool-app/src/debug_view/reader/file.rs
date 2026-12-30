//! Local, read-only snapshots. Positions are 64-bit file offsets, never scroll pixels.
use encoding_rs::{Encoding, GBK, UTF_8, UTF_16BE, UTF_16LE};
use std::{
    fmt::Write,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    ops::Range,
    os::windows::fs::MetadataExt,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

pub(super) type Result<T> = std::result::Result<T, &'static str>;
const CHANGED: &str = "文件已变化或不可读，请重新打开";
const BLOCK: u64 = 8192;
const HEX_BLOCK: u64 = 2048;
pub(super) const CODECS: [&Encoding; 4] = [UTF_8, GBK, UTF_16LE, UTF_16BE];

#[derive(Clone)]
pub(super) struct Document {
    file: Arc<Mutex<File>>,
    // Valid GBK restart offsets shared by clones. At most 65536 checkpoints per file.
    gbk_offsets: Arc<Mutex<Vec<u8>>>,
    stamp: Option<SystemTime>,
    pub name: String,
    pub len: u64,
    pub hex: bool,
    pub codec: usize,
    bom: usize,
}

pub(super) struct Page {
    pub doc: Document,
    pub number: u64,
    pub text: String,
    pub hit: Option<Range<usize>>,
    pub position: Option<usize>,
    pub invalid: bool,
}

fn detect(sample: &[u8], eof: bool) -> (usize, usize, bool) {
    if let Some((enc, bom)) = Encoding::for_bom(sample) {
        return (
            CODECS.iter().position(|&c| c == enc).unwrap_or_default(),
            bom,
            false,
        );
    }
    let utf = match std::str::from_utf8(sample) {
        Ok(_) => true,
        Err(err) => !eof && err.error_len().is_none(),
    };
    let codec = usize::from(!utf);
    let mut decoded = String::with_capacity(sample.len() * 3 + 8);
    let (status, _) = CODECS[codec]
        .new_decoder_without_bom_handling()
        .decode_to_string_without_replacement(sample, &mut decoded, eof);
    let controls = decoded
        .chars()
        .filter(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        .count();
    let binary = !matches!(status, encoding_rs::DecoderResult::InputEmpty)
        || sample.contains(&0)
        || controls * 40 > decoded.chars().count();
    (codec, 0, binary)
}

fn check_path(path: &Path) -> Result<()> {
    use serialtool_platform::windows::wndproc::local_disk_path;
    if !local_disk_path(path)
        || path.components().any(
            |c| matches!(c,std::path::Component::Normal(n) if n.to_string_lossy().contains(':')),
        )
    {
        return Err("仅支持本地磁盘上的普通文件");
    }
    // Inspect parents before going through any junction, symbolic link or cloud placeholder.
    for item in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = fs::symlink_metadata(item).map_err(|_| "无法访问文件，请检查路径和权限")?;
        if meta.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
            return Err("请先将文件复制到本地普通目录");
        }
        if item == path && !meta.is_file() {
            return Err("请选择一个文件，不能打开目录");
        }
    }
    Ok(())
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err("已取消")
    } else {
        Ok(())
    }
}

impl Document {
    pub fn open(path: &Path) -> Result<Self> {
        check_path(path)?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "txt" | "log" | "md" | "hex" | "bin" | "dat") {
            return Err("支持 TXT、LOG、MD、DAT、BIN 和 HEX 文件");
        }
        let mut file = File::open(path).map_err(|_| "无法打开文件，请检查权限或占用情况")?;
        let info = file.metadata().map_err(|_| CHANGED)?;
        if !info.is_file() {
            return Err("仅支持本地普通文件");
        }
        let len = info.len();
        let mut sample = vec![0; len.min(65536) as usize];
        file.read_exact(&mut sample).map_err(|_| CHANGED)?;
        let (codec, bom, binary) = detect(&sample, len == sample.len() as u64);
        Ok(Self {
            file: Arc::new(Mutex::new(file)),
            gbk_offsets: Arc::new(Mutex::new(vec![bom as u8])),
            stamp: info.modified().ok(),
            len,
            codec,
            bom,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .map(safe_char)
                .collect(),
            hex: ext == "bin" || (binary && matches!(ext.as_str(), "dat" | "hex")),
        })
    }

    pub fn stride(&self) -> u64 {
        if self.hex { HEX_BLOCK } else { BLOCK }
    }
    pub fn count(&self) -> u64 {
        self.len.div_ceil(self.stride()).max(1)
    }

    fn read(&self, start: u64, end: u64) -> Result<Vec<u8>> {
        let mut f = self.file.lock().map_err(|_| CHANGED)?;
        let meta = f.metadata().map_err(|_| CHANGED)?;
        if meta.len() != self.len || meta.modified().ok() != self.stamp {
            return Err(CHANGED);
        }
        let mut buf = vec![0; end.min(self.len).saturating_sub(start) as usize];
        f.seek(SeekFrom::Start(start))
            .and_then(|_| f.read_exact(&mut buf))
            .map_err(|_| CHANGED)?;
        Ok(buf)
    }

    // A shared boundary function keeps paging in either direction lossless, including CRLF.
    fn boundary(&self, n: u64, cancel: &AtomicBool) -> Result<u64> {
        if n == 0 {
            return Ok(self.bom as u64);
        }
        if n >= self.len {
            return Ok(self.len);
        }
        let b = self.read(n - 4, n + 4)?;
        let mut i = 4usize;
        if self.codec >= 2 {
            let word = |j| {
                let pair = [b[j], b[j + 1]];
                if self.codec == 2 {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            };
            if b.len() >= 6
                && ((word(2) == 13 && word(4) == 10)
                    || ((0xd800..=0xdbff).contains(&word(2))
                        && (0xdc00..=0xdfff).contains(&word(4))))
            {
                i += 2;
            }
        } else if b[3] == b'\r' && b[4] == b'\n' {
            i += 1;
        } else if self.codec == 0 {
            while i < b.len() && i < 7 && b[i] & 0xc0 == 0x80 {
                i += 1;
            }
        } else if b[3] >= 0x81 || b[3].is_ascii_digit() {
            return self.gbk_boundary(n, cancel);
        }
        Ok(n + i as u64 - 4)
    }

    // GBK lead/trail bytes can overlap. Index lazily rather than rescanning a long
    // uninterrupted run of Chinese characters from the start for every page.
    fn gbk_boundary(&self, n: u64, cancel: &AtomicBool) -> Result<u64> {
        let mut index = self.gbk_offsets.lock().map_err(|_| CHANGED)?;
        let step = self.len.div_ceil(BLOCK * 65536) * BLOCK;
        let slot = (n / step).min(index.len() as u64 - 1);
        let mut start = slot * step + u64::from(index[slot as usize]);
        while start < n {
            check(cancel)?;
            let checkpoint = index.len() as u64 * step;
            let end = (start + 65536).min(n).min(checkpoint);
            let bytes = self.read(start, end + 3)?;
            let mut j = 0;
            while start + (j as u64) < end {
                let lead = (0x81..=0xfe).contains(&bytes[j]);
                let tail = bytes.get(j + 1).copied().unwrap_or_default();
                j += if lead
                    && tail.is_ascii_digit()
                    && bytes.get(j + 2).is_some_and(|b| (0x81..=0xfe).contains(b))
                    && bytes.get(j + 3).is_some_and(u8::is_ascii_digit)
                {
                    4
                } else if lead && (0x40..=0xfe).contains(&tail) && tail != 0x7f {
                    2
                } else {
                    1
                };
            }
            start += j as u64;
            if start >= checkpoint {
                index.push((start - checkpoint) as u8)
            }
        }
        Ok(start)
    }

    fn decode(&self, num: u64, cancel: &AtomicBool) -> Result<(String, bool)> {
        let start = self.boundary(num * BLOCK, cancel)?;
        let end = self.boundary((num + 1) * BLOCK, cancel)?;
        let bytes = self.read(start, end)?;
        let (s, invalid) = CODECS[self.codec].decode_without_bom_handling(&bytes);
        Ok((
            s.replace("\r\n", "\n")
                .replace('\r', "\n")
                .chars()
                .map(safe_char)
                .collect(),
            invalid,
        ))
    }

    pub fn page(&self, num: u64, cancel: &AtomicBool) -> Result<Page> {
        check(cancel)?;
        let num = num.min(self.count() - 1);
        let (text, invalid) = if self.hex {
            let start = num * HEX_BLOCK;
            (
                hex_dump(&self.read(start, start + HEX_BLOCK)?, start, None).0,
                false,
            )
        } else {
            self.decode(num, cancel)?
        };
        Ok(Page {
            doc: self.clone(),
            number: num,
            text,
            hit: None,
            position: None,
            invalid,
        })
    }

    pub fn find(
        &self,
        first: u64,
        position: Option<usize>,
        query: &str,
        back: bool,
        cancel: &AtomicBool,
        progress: &std::sync::atomic::AtomicU8,
    ) -> Result<Page> {
        if query.is_empty() {
            return Err("请输入查找内容");
        }
        if query.chars().count() > 256 {
            return Err("查找内容不能超过 256 个字符");
        }
        let needle = if self.hex {
            serialtool_core::hex::try_parse(Some(query))
                .filter(|n| !n.is_empty())
                .ok_or("请输入完整的十六进制字节，如 AA 55")?
        } else {
            query.as_bytes().to_vec()
        };
        let forward = memchr::memmem::Finder::new(&needle);
        let reverse = memchr::memmem::FinderRev::new(&needle);
        let count = self.count();
        // The last iteration searches the remaining part of the starting page after wrap.
        for step in 0..=count {
            check(cancel)?;
            progress.store((step * 100 / count) as u8, Ordering::Relaxed);
            if step == count && position.is_none() {
                break;
            }
            let num = if back {
                (first + count - step) % count
            } else {
                (first + step) % count
            };
            let offset = num * self.stride();
            let (mut data, limit, mut invalid) = if self.hex {
                (
                    self.read(offset, offset + HEX_BLOCK + needle.len() as u64 - 1)?,
                    HEX_BLOCK as usize,
                    false,
                )
            } else {
                let (mut text, bad) = self.decode(num, cancel)?;
                let limit = text.len();
                let mut invalid = bad;
                if num + 1 < count && needle.len() > 1 {
                    let (next, broken) = self.decode(num + 1, cancel)?;
                    text.push_str(&next[..next.ceil_char_boundary(needle.len().min(next.len()))]);
                    invalid |= broken;
                }
                (text.into_bytes(), limit, invalid)
            };
            let mut starts = 0..limit;
            if num == first
                && let Some(pos) = position
            {
                match (step == 0, back) {
                    (true, true) => starts.end = pos,
                    (true, false) => starts.start = pos + 1,
                    (false, true) => starts.start = pos,
                    (false, false) => starts.end = pos + 1,
                }
            }
            let end = data.len().min(starts.end + needle.len() - 1);
            let Some(haystack) = data.get(starts.start..end) else {
                continue;
            };
            let Some(relative) = (if back {
                reverse.rfind(haystack)
            } else {
                forward.find(haystack)
            }) else {
                continue;
            };
            let index = starts.start + relative;
            let range = index..index + needle.len();
            let (text, hit) = if self.hex {
                invalid = false;
                data.truncate(limit.max(range.end));
                hex_dump(&data, offset, Some(range))
            } else {
                data.truncate(limit.max(range.end));
                (String::from_utf8(data).map_err(|_| CHANGED)?, Some(range))
            };
            return Ok(Page {
                doc: self.clone(),
                number: num,
                text,
                hit,
                position: Some(index),
                invalid,
            });
        }
        Err("未找到匹配内容")
    }
}

fn safe_char(c: char) -> char {
    if c.is_control() && !matches!(c, '\n' | '\t') {
        '�'
    } else {
        c
    }
}

fn hex_dump(bytes: &[u8], start: u64, hit: Option<Range<usize>>) -> (String, Option<Range<usize>>) {
    let mut s = String::new();
    let mut mark = 0..0;
    for (i, row) in bytes.chunks(16).enumerate() {
        if i != 0 {
            s.push('\n')
        }
        let _ = write!(s, "{:08X}  ", start + i as u64 * 16);
        for j in 0..16 {
            if let Some(byte) = row.get(j) {
                if let Some(h) = &hit
                    && h.start == i * 16 + j
                {
                    mark.start = s.len();
                }
                let _ = write!(s, "{byte:02X} ");
                if let Some(h) = &hit
                    && h.end == i * 16 + j + 1
                {
                    mark.end = s.len() - 1;
                }
            } else {
                s.push_str("   ")
            }
        }
        s.push(' ');
        s.extend(row.iter().map(|&b| {
            if (32..127).contains(&b) {
                char::from(b)
            } else {
                '.'
            }
        }));
    }
    (s, hit.map(|_| mark))
}
