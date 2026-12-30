use super::*;
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    path::Path,
    time::{Duration, Instant},
};

fn doc(o: &Origin, hex: bool, codec: usize) -> Document {
    Document::new(
        o.buffer(),
        codec,
        hex,
        &AtomicBool::new(false),
        &AtomicU8::new(0),
    )
    .unwrap()
}
fn load(p: &Path) -> Editor {
    let o = Origin::open(p).unwrap();
    let (codec, hex) = o.detect().unwrap();
    let d = doc(&o, hex, codec);
    Editor::new(o, d)
}
fn search(d: &Document, q: &str, from: u64, back: bool) -> Range<u64> {
    d.find(q, from, back, &AtomicBool::new(false), &AtomicU8::new(0))
        .unwrap()
}
fn raw(e: &Editor) -> Vec<u8> {
    e.doc().bytes.read(0..e.doc().bytes.len).unwrap()
}
fn drain(r: &mut Reader, ctx: &Context) {
    let now = Instant::now();
    while r.busy() {
        r.poll(ctx);
        assert!(now.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1))
    }
}
#[test]
fn five_formats_raw_bytes_only_and_markdown_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["file.TxT", "测试.LOG", "file.dat", "test.HEX"] {
        let p = tmp.path().join(name);
        fs::write(&p, b"\xef\xbb\xbf:00000001FF\r\n\r\nAA 55\n").unwrap();
        let mut e = load(&p);
        assert!(!e.doc().hex);
        e.select_all();
        assert_eq!(
            e.doc().copy(e.selection()).unwrap(),
            ":00000001FF\n\nAA 55\n"
        );
        e.input("abc\n", false).unwrap();
        assert_eq!(raw(&e), b"\xef\xbb\xbfabc\r\n");
    }
    for ext in ["md", "mARkdown", "pdf", "exe"] {
        let p = tmp.path().join(format!("blocked.{ext}"));
        fs::write(&p, "# no").unwrap();
        assert!(Origin::open(&p).is_err());
    }
    for ext in ["bin", "DaT", "hex"] {
        let p = tmp.path().join(format!("binary.{ext}"));
        fs::write(&p, b"0123456789abcdef\0\xffZ").unwrap();
        let mut e = load(&p);
        assert!(e.doc().hex);
        let line = e.doc().line(1).unwrap();
        assert_eq!(line.start, 16);
        assert!(line.text.starts_with("00 FF 5A "));
        assert!(line.text.ends_with("..Z"));
        e.move_to(16, false);
        e.input("A", false).unwrap();
        assert!(e.high.is_some());
        e.input("5", false).unwrap();
        assert_eq!(raw(&e)[16], 0xa5);
        assert!(e.input("Gg", true).is_err());
        assert!(e.input("1", true).is_err());
        assert_eq!(raw(&e)[17], 255);
    }
}

#[test]
fn lossless_text_edit_across_old_boundaries_all_encodings() {
    let tmp = tempfile::tempdir().unwrap();
    for codec in 0..4 {
        let p = tmp.path().join(format!("sample{codec}.dat"));
        let encode = |s: &str| match codec {
            0 => s.as_bytes().to_vec(),
            1 => encoding_rs::GBK.encode(s).0.into_owned(),
            2 => s.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            _ => s.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        };
        let lead = match codec {
            0 => "\u{feff}".to_owned() + &"a".repeat(8188),
            1 => "a".repeat(8191),
            _ => "\u{feff}".to_owned() + &"a".repeat(4094),
        };
        let special = if codec == 1 { "温度" } else { "🙂温度" };
        let tail = "\r\nB\nC\rD\r\n\r\n结束";
        let original = format!("{lead}{special}{tail}");
        fs::write(&p, encode(&original)).unwrap();
        let mut e = load(&p);
        assert_eq!(e.doc().codec, codec);
        assert!(!e.doc().hex);
        let range = search(e.doc(), special, 0, false);
        assert!(range.start < 8192 && range.end > 8192);
        assert_eq!(search(e.doc(), special, e.doc().bytes.len, true), range);
        e.select_hit(range);
        assert_eq!(e.doc().copy(e.selection()).unwrap(), special);
        e.input("改变\n", false).unwrap();
        let expected = encode(&format!("{lead}改变\r\n{tail}"));
        assert_eq!(raw(&e), expected);
        e.undo(false);
        assert_eq!(raw(&e), encode(&original));
        assert!(!e.dirty());
        e.undo(true);
        assert!(e.dirty());
        let new = Document::new(
            e.doc().bytes.clone(),
            codec,
            true,
            &AtomicBool::new(false),
            &AtomicU8::default(),
        )
        .unwrap();
        e.set_view(new).unwrap();
        assert_eq!(raw(&e), expected);
        let restored = Document::new(
            e.doc().bytes.clone(),
            codec,
            false,
            &AtomicBool::new(false),
            &AtomicU8::default(),
        )
        .unwrap();
        e.set_view(restored).unwrap();
        assert_eq!(raw(&e), expected);
        let other = tmp.path().join(format!("copy-{codec}.txt"));
        e.origin.save(&e.doc().bytes, &other).unwrap();
        assert_eq!(fs::read(&p).unwrap(), encode(&original));
        assert_eq!(fs::read(&other).unwrap(), expected);
        e.origin.save(&e.doc().bytes, &p).unwrap();
        assert_eq!(raw(&load(&p)), expected);
    }
}
#[test]
fn cross_old_hex_boundary_edit_search_undo_save_and_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("test.bin");
    let mut data = vec![1; 2047];
    data.extend([0xaa, 0x55, 0xff, 0xaa, 0x55]);
    data.extend(0..=255);
    fs::write(&p, &data).unwrap();
    let mut e = load(&p);
    let first = search(e.doc(), "AA 55", 0, false);
    assert_eq!(first, 2047..2049);
    let second = search(e.doc(), "AA55", first.start + 1, false);
    assert_eq!(second, 2050..2052);
    assert_eq!(search(e.doc(), "AA55", second.start, true), first);
    e.select_hit(first);
    assert_eq!(e.doc().copy(e.selection()).unwrap(), "AA 55");
    e.input("F0 0D CD", true).unwrap();
    data.splice(2047..2049, [0xf0, 0x0d, 0xcd]);
    assert_eq!(raw(&e), data);
    e.origin.save(&e.doc().bytes, &p).unwrap();
    assert_eq!(raw(&load(&p)), data);
}
#[test]
fn external_change_readonly_sharing_violation_and_invalid_encoding_preserve_work() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("source.txt");
    fs::write(&p, encoding_rs::GBK.encode("串口").0).unwrap();
    let mut e = load(&p);
    assert!(e.input("🙂", false).is_err());
    assert!(!e.dirty());
    e.input("草稿", false).unwrap();
    let expected = raw(&e);
    let lock = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&p)
        .unwrap();
    assert!(e.origin.save(&e.doc().bytes, &p).is_err());
    drop(lock);
    let perm = fs::metadata(&p).unwrap().permissions();
    let mut ro = perm.clone();
    ro.set_readonly(true);
    fs::set_permissions(&p, ro).unwrap();
    assert!(e.origin.save(&e.doc().bytes, &p).is_err());
    fs::set_permissions(&p, perm).unwrap();
    fs::write(&p, b"1234").unwrap();
    assert!(e.origin.save(&e.doc().bytes, &p).is_err());
    assert_eq!(fs::read(&p).unwrap(), b"1234");
    assert!(
        e.origin
            .save(&e.doc().bytes, &tmp.path().join("a.md"))
            .is_err()
    );
    assert_eq!(raw(&e), expected);
    assert!(e.dirty());
    let bad = tmp.path().join("bad.txt");
    fs::write(&bad, [0xff, 0xff, 0, 1]).unwrap();
    let mut b = load(&bad);
    b.input("A", false).unwrap();
    b.origin.save(&b.doc().bytes, &bad).unwrap();
    assert_eq!(fs::read(&bad).unwrap(), [65, 0xff, 0xff, 0, 1]);
}
#[test]
fn empty_file_mixed_line_endings_and_repeated_splices() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("file.log");
    fs::write(&p, []).unwrap();
    let mut e = load(&p);
    assert_eq!(e.doc().rows, 1);
    assert_eq!(e.doc().line(0).unwrap().text, "");
    let input = "a".repeat(32767) + "\r\n" + &"读🙂\r\n".repeat(12966) + "end\n";
    fs::write(&p, &input).unwrap();
    e = load(&p);
    for (i, v) in [(32767, "尾"), (0, "首"), (32767, "中间"), (64, "插入\n")] {
        e.move_to(i, false);
        e.input(v, false).unwrap();
    }
    let mut offset = 0;
    for line in e.doc().lines(0, e.doc().rows as usize).unwrap() {
        assert_eq!(line.start, offset);
        assert_eq!(
            String::from_utf8(e.doc().bytes.read(line.start..line.end).unwrap()).unwrap(),
            line.text
        );
        offset = line.next;
    }
    assert_eq!(offset, e.doc().bytes.len);
    e.select_all();
    e.input("仅一行", false).unwrap();
    assert_eq!(e.doc().rows, 1);
}
#[test]
fn large_offsets_and_long_unbroken_text_are_indexed_and_editable() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("huge.bin");
    let f = fs::File::create(&p).unwrap();
    f.set_len((1u64 << 32) + 1).unwrap();
    drop(f);
    let mut e = load(&p);
    let n = e.doc().rows - 1;
    assert_eq!(e.doc().line(n).unwrap().start, 1 << 32);
    e.move_to(1 << 32, false);
    e.input("5A", true).unwrap();
    assert!(e.doc().line(n).unwrap().text.starts_with("5A "));
    let p = tmp.path().join("long.log");
    let mut file = fs::File::create(&p).unwrap();
    let chunk = vec![b'a'; 1 << 20];
    for _ in 0..64 {
        file.write_all(&chunk).unwrap()
    }
    file.write_all(b"END").unwrap();
    file.seek(SeekFrom::Start(262143)).unwrap();
    file.write_all("标记".as_bytes()).unwrap();
    drop(file);
    let start = Instant::now();
    let mut e = load(&p);
    let load = start.elapsed();
    assert!(e.doc().rows > 500000);
    let first = search(e.doc(), "标记", 0, false);
    assert_eq!(first.start, 262143);
    e.select_hit(first);
    e.input("改", false).unwrap();
    let last = search(e.doc(), "END", 0, false);
    e.select_hit(last);
    e.input("DONE", false).unwrap();
    assert!(
        e.doc()
            .line(e.doc().rows - 1)
            .unwrap()
            .text
            .ends_with("DONE")
    );
    let saved = tmp.path().join("out.log");
    e.origin.save(&e.doc().bytes, &saved).unwrap();
    let result = fs::read(saved).unwrap();
    assert!(result.ends_with(b"DONE"));
    assert!(result[262143..].starts_with("改".as_bytes()));
    e.origin.save(&e.doc().bytes, &p).unwrap();
    assert_eq!(result, fs::read(&p).unwrap());
    println!(
        "64 MiB long line: indexed {load:?}, including edits, two saves, re-read/verification {:?}",
        start.elapsed()
    );
}
#[test]
fn replacing_close_cancel_and_exit_never_silently_discard() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("one.txt");
    let other = tmp.path().join("two.log");
    fs::write(&p, b"ONE").unwrap();
    fs::write(&other, b"TWO").unwrap();
    let ctx = Context::default();
    let mut r = Reader::default();
    r.open(&ctx, Some(Ok(p.clone())));
    drain(&mut r, &ctx);
    r.editor.as_mut().unwrap().input("X", false).unwrap();
    r.open(&ctx, Some(Ok(tmp.path().join("a.md"))));
    drain(&mut r, &ctx);
    assert!(r.dirty() && !r.modal());
    r.open(&ctx, Some(Ok(other.clone())));
    drain(&mut r, &ctx);
    assert!(r.modal());
    r.decide(&ctx, 2);
    assert!(r.dirty());
    assert_eq!(raw(r.editor.as_ref().unwrap()), b"XONE");
    r.request(&ctx, Intent::Close);
    r.escape(&ctx);
    assert!(r.dirty());
    assert!(r.guard_close(&ctx, false));
    r.decide(&ctx, 0);
    drain(&mut r, &ctx);
    assert_eq!(fs::read(&p).unwrap(), b"XONE");
    assert_eq!(r.take_action(), Some(Action::Exit));
    r.open(&ctx, Some(Ok(other)));
    r.open(&ctx, Some(Ok(p)));
    drain(&mut r, &ctx);
    assert_eq!(raw(r.editor.as_ref().unwrap()), b"XONE");
    r.editor.as_mut().unwrap().input("Y", false).unwrap();
    r.request(&ctx, Intent::Close);
    r.decide(&ctx, 1);
    assert!(r.editor.is_none());
}

#[test]
fn reader_async_paste_save_as_cancel_and_disk_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("in.txt");
    let new = tmp.path().join("new.LOG");
    fs::write(&p, b"original").unwrap();
    let mut r = Reader::default();
    let ctx = Context::default();
    r.open(&ctx, Some(Ok(p.clone())));
    drain(&mut r, &ctx);
    r.paste_large(&ctx, "cancel".repeat(128 * 1024));
    r.escape(&ctx);
    assert!(!r.busy());
    assert!(!r.dirty());
    let draft = "中文".repeat(64 * 1024);
    r.paste_large(&ctx, draft.clone());
    drain(&mut r, &ctx);
    assert!(r.dirty());
    assert_eq!(
        raw(r.editor.as_ref().unwrap()),
        format!("{draft}original").as_bytes()
    );
    r.save(&ctx, true, Some(new.clone()));
    drain(&mut r, &ctx);
    assert!(!r.dirty(), "{:?}", r.message);
    assert_eq!(fs::read(&p).unwrap(), b"original");
    assert_eq!(
        fs::read(&new).unwrap(),
        format!("{draft}original").as_bytes()
    );
    r.editor.as_mut().unwrap().input("修改", false).unwrap();
    fs::write(&new, b"other application").unwrap();
    assert!(r.guard_close(&ctx, false));
    r.decide(&ctx, 0);
    drain(&mut r, &ctx);
    assert_eq!(fs::read(&new).unwrap(), b"other application");
    assert!(r.dirty());
    assert!(r.message.is_some());
    assert_ne!(r.take_action(), Some(Action::Exit));
    assert_eq!(
        raw(r.editor.as_ref().unwrap()),
        format!("{draft}修改original").as_bytes()
    );
}
