//! The document is a sequence of original and inserted byte ranges. Decoding is
//! a view, never a serialization step. Large originals stay on disk.
use bytes::Bytes;
use encoding_rs::{Encoding, GBK, UTF_8, UTF_16BE, UTF_16LE};
use std::{
    fs::{self, File},
    io::{Read, Write},
    ops::Range,
    os::windows::fs::{FileExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) type Result<T> = std::result::Result<T, &'static str>;
pub(super) const CODECS: [&Encoding; 4] = [UTF_8, GBK, UTF_16LE, UTF_16BE];
pub(super) const FILTER: &[(&str, &str)] = &[("日志与数据文件", "*.txt;*.log;*.dat;*.bin;*.hex")];
const IO_ERROR: &str = "读取文件失败，请检查文件和占用情况";
const CHANGED: &str = "磁盘文件已变化或被占用，未覆盖。请另存为新文件";
const WRITE_ERROR: &str = "保存失败，请检查权限、磁盘空间和占用情况";
const CHUNK: u64 = 1 << 20;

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

pub(super) fn check_path(path: &Path, create: bool) -> Result<()> {
    use serialtool_platform::windows::wndproc::local_disk_path;
    if !local_disk_path(path)
        || path.components().any(
            |c| matches!(c,std::path::Component::Normal(n) if n.to_string_lossy().contains(':')),
        )
    {
        return Err("仅支持本地磁盘上的普通文件");
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "txt" | "log" | "dat" | "bin" | "hex") {
        return Err("仅支持 TXT、LOG、DAT、BIN 和 HEX 文件");
    }
    // Inspect parents before going through any junction, symbolic link or cloud placeholder.
    for item in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = match fs::symlink_metadata(item) {
            Ok(meta) => meta,
            Err(e) if create && item == path && e.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(_) => return Err("无法访问文件，请检查路径和权限"),
        };
        if meta.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
            return Err("请先将文件复制到本地普通目录");
        }
        if item == path && !meta.is_file() {
            return Err("请选择一个文件，不能打开目录");
        }
    }
    Ok(())
}

pub(super) fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err("已取消")
    } else {
        Ok(())
    }
}

#[derive(Clone)]
enum Source {
    Disk(Arc<File>),
    Memory(Bytes),
}
#[derive(Clone)]
struct Span {
    start: u64,
    source: Source,
    offset: u64,
    len: u64,
}
#[derive(Clone, Default)]
pub(super) struct Buffer {
    spans: Arc<Vec<Span>>,
    pub len: u64,
}

impl Buffer {
    fn single(source: Source, len: u64) -> Self {
        Self {
            spans: Arc::new(vec![Span {
                start: 0,
                source,
                offset: 0,
                len,
            }]),
            len,
        }
    }
    fn slices(&self, range: Range<u64>) -> impl Iterator<Item = Span> + '_ {
        let first = self
            .spans
            .partition_point(|s| s.start + s.len <= range.start);
        self.spans[first..]
            .iter()
            .take_while(move |s| s.start < range.end)
            .map(move |s| {
                let start = s.start.max(range.start);
                Span {
                    start,
                    source: s.source.clone(),
                    offset: s.offset + start - s.start,
                    len: range.end.min(s.start + s.len) - start,
                }
            })
    }
    pub fn read(&self, range: Range<u64>) -> Result<Vec<u8>> {
        if range.end > self.len || range.start > range.end {
            return Err(IO_ERROR);
        }
        let mut result = vec![0; (range.end - range.start) as usize];
        for span in self.slices(range.clone()) {
            let i = (span.start - range.start) as usize;
            let mut dst = &mut result[i..i + span.len as usize];
            let mut pos = span.offset;
            match span.source {
                Source::Memory(b) => {
                    dst.copy_from_slice(&b[pos as usize..pos as usize + dst.len()])
                }
                Source::Disk(file) => {
                    while !dst.is_empty() {
                        let n = file.seek_read(dst, pos).map_err(|_| IO_ERROR)?;
                        if n == 0 {
                            return Err(IO_ERROR);
                        }
                        dst = &mut dst[n..];
                        pos += n as u64;
                    }
                }
            }
        }
        Ok(result)
    }
    pub fn replace(&self, range: Range<u64>, data: Vec<u8>) -> Self {
        let mut parts = Vec::<Span>::new();
        let mut len = 0;
        let mut append = |mut s: Span| {
            if s.len == 0 {
                return;
            }
            s.start = len;
            len += s.len;
            // Coalesce adjacent small inserts without copying the source file.
            if let Some(last) = parts.last_mut()
                && last.len + s.len <= 4096
                && let (Source::Memory(a), Source::Memory(b)) = (&last.source, &s.source)
            {
                let mut v = a[last.offset as usize..(last.offset + last.len) as usize].to_vec();
                v.extend_from_slice(&b[s.offset as usize..(s.offset + s.len) as usize]);
                last.source = Source::Memory(v.into());
                last.offset = 0;
                last.len += s.len;
                return;
            }
            parts.push(s);
        };
        for s in self.slices(0..range.start) {
            append(s)
        }
        append(Span {
            start: 0,
            offset: 0,
            len: data.len() as u64,
            source: Source::Memory(data.into()),
        });
        for s in self.slices(range.end..self.len) {
            append(s)
        }
        Self {
            spans: Arc::new(parts),
            len,
        }
    }
}

#[derive(Clone)]
pub(super) struct Origin {
    pub path: PathBuf,
    stamp: (u64, u64, u64),
    original: Buffer,
    pub readonly: bool,
}
fn stamp(info: &fs::Metadata) -> (u64, u64, u64) {
    (info.len(), info.creation_time(), info.last_write_time())
}
fn stable(path: &Path) -> Result<File> {
    // Large sources must not change beneath an edited range. Allow renames
    // (including our own atomic save), but deny in-place writes while pinned.
    File::options()
        .read(true)
        .share_mode(1 | 4)
        .open(path)
        .map_err(|_| "文件正被写入或不可读，请关闭占用程序后重试")
}
impl Origin {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_control() { '�' } else { c })
            .collect()
    }
    pub fn open(path: &Path) -> Result<Self> {
        check_path(path, false)?;
        let mut file = stable(path)?;
        let info = file.metadata().map_err(|_| IO_ERROR)?;
        if !info.is_file() {
            return Err(IO_ERROR);
        }
        let source = if info.len() <= 4 * CHUNK {
            let mut buf = vec![0; info.len() as usize];
            file.read_exact(&mut buf).map_err(|_| IO_ERROR)?;
            Source::Memory(buf.into())
        } else {
            Source::Disk(Arc::new(file))
        };
        Ok(Self {
            path: path.to_owned(),
            stamp: stamp(&info),
            original: Buffer::single(source, info.len()),
            readonly: info.permissions().readonly(),
        })
    }
    pub fn buffer(&self) -> Buffer {
        self.original.clone()
    }
    pub fn detect(&self) -> Result<(usize, bool)> {
        let sample = self.original.read(0..self.original.len.min(65536))?;
        let (codec, _, binary) = detect(&sample, sample.len() as u64 == self.original.len);
        let ext = self
            .path
            .extension()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        Ok((
            codec,
            ext == "bin" || (binary && matches!(ext.as_str(), "dat" | "hex")),
        ))
    }
    fn verify(&self) -> Result<File> {
        let current = stable(&self.path).map_err(|_| CHANGED)?;
        let meta = current.metadata().map_err(|_| CHANGED)?;
        if stamp(&meta) != self.stamp {
            return Err(CHANGED);
        }
        if meta.permissions().readonly() {
            return Err("文件为只读，请另存为");
        }
        Ok(current)
    }
    pub fn save(&self, bytes: &Buffer, path: &Path) -> Result<Self> {
        check_path(path, true)?;
        let same = self.path.as_os_str().eq_ignore_ascii_case(path.as_os_str())
            || fs::canonicalize(&self.path)
                .ok()
                .is_some_and(|a| fs::canonicalize(path).ok().as_ref() == Some(&a));
        let existing = if same {
            Some(self.clone())
        } else if path.try_exists().map_err(|_| WRITE_ERROR)? {
            Some(Self::open(path)?)
        } else {
            None
        };
        let guard = existing.as_ref().map(Self::verify).transpose()?;
        let mut temp = tempfile::Builder::new()
            .prefix(".serialtool-")
            .tempfile_in(path.parent().ok_or(WRITE_ERROR)?)
            .map_err(|_| WRITE_ERROR)?;
        let mut start = 0;
        while start < bytes.len {
            let end = (start + CHUNK).min(bytes.len);
            temp.write_all(&bytes.read(start..end)?)
                .map_err(|_| WRITE_ERROR)?;
            start = end;
        }
        temp.as_file().sync_all().map_err(|_| WRITE_ERROR)?;
        if let Some(previous) = existing {
            // Re-open by path after writing, then compare all original bytes even
            // if another application has preserved timestamps and length.
            let mut disk = previous.verify()?;
            let mut pos = 0;
            let mut chunk = vec![0; CHUNK as usize];
            while pos < previous.original.len {
                let end = (pos + CHUNK).min(previous.original.len);
                let actual = &mut chunk[..(end - pos) as usize];
                disk.read_exact(actual).map_err(|_| CHANGED)?;
                if actual != &previous.original.read(pos..end)?[..] {
                    return Err(CHANGED);
                }
                pos = end;
            }
            let _guard = guard;
            let staged = temp.into_temp_path();
            serialtool_platform::windows::replace_document(path, &staged)
                .map_err(|_| WRITE_ERROR)?;
        } else {
            temp.persist_noclobber(path).map_err(|_| WRITE_ERROR)?;
        }
        Self::open(path).map_err(|_| "已写入，但无法重新读取。请检查文件后另存为")
    }
}
