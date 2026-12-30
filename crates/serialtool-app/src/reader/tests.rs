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
    let mut ed = Editor::new(o, d);
    ed.enable();
    ed
}
fn search(d: &Document, q: &str, from: u64, back: bool) -> Range<u64> {
    let h = scan::analyze(
        d,
        &Default::default(),
        &scan::Query {
            text: q.into(),
            case: true,
            ..Default::default()
        },
        None,
        &AtomicBool::new(false),
        &AtomicU8::new(0),
    )
    .unwrap()
    .hits
    .unwrap();
    let i = h.lower(from);
    h.get(if back {
        (i + h.len - 1) % h.len
    } else {
        i % h.len
    })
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
    r.allow_edits();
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
    r.allow_edits();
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
    r.allow_edits();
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
    assert!(!r.editor.as_ref().unwrap().editing);
    r.allow_edits();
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

fn run_scan(d: &Document, include: &str, exclude: &str, q: scan::Query) -> scan::Output {
    scan::analyze(
        d,
        &scan::Filter {
            include: include.into(),
            exclude: exclude.into(),
        },
        &q,
        None,
        &AtomicBool::new(false),
        &AtomicU8::default(),
    )
    .unwrap()
}
fn query(s: &str) -> scan::Query {
    scan::Query {
        text: s.into(),
        scoped: true,
        ..Default::default()
    }
}

#[test]
fn readonly_all_formats_block_mutations_and_reset_on_reopen() {
    use egui::{Event, ImeEvent, Modifiers};
    let tmp = tempfile::tempdir().unwrap();
    let mut r = Reader::default();
    let ctx = Context::default();
    for ext in ["TXT", "log", "DaT", "Bin", "HEX"] {
        let path = tmp.path().join(format!("first.{ext}"));
        fs::write(&path, b"ABC123").unwrap();
        r.open(&ctx, Some(Ok(path.clone())));
        drain(&mut r, &ctx);
        let ed = r.editor.as_mut().unwrap();
        assert!(!ed.editing);
        ed.select_all();
        for event in [
            Event::Text("98".into()),
            Event::Ime(ImeEvent::Commit("中文".into())),
            Event::Paste("FF".into()),
        ] {
            ed.event(event, 8).unwrap()
        }
        for key in [
            Key::Delete,
            Key::Enter,
            Key::Backspace,
            Key::Tab,
            Key::Z,
            Key::Y,
        ] {
            let _ = ed.key(key, Modifiers::NONE, 4);
        }
        assert!(ed.edit(vec![1], true).is_err());
        assert!(ed.input("A", false).is_err());
        assert!(ed.high.is_none());
        r.paste_large(&ctx, "AA".repeat(90000));
        r.copy(&ctx, true);
        r.save(&ctx, true, Some(tmp.path().join("forbidden.log")));
        assert!(!r.busy() && !r.dirty() && !tmp.path().join("forbidden.log").exists());
        assert_eq!(raw(r.editor.as_ref().unwrap()), b"ABC123");
        r.allow_edits();
        let e = r.editor.as_mut().unwrap();
        e.input("99", true).unwrap();
        let draft = raw(e);
        r.request(&ctx, Intent::Lock);
        assert!(r.modal());
        r.decide(&ctx, 2);
        assert!(r.editor.as_ref().unwrap().editing && r.dirty());
        assert_eq!(raw(r.editor.as_ref().unwrap()), draft);
        r.request(&ctx, Intent::Lock);
        r.decide(&ctx, 1);
        assert!(!r.dirty() && !r.editor.as_ref().unwrap().editing);
        assert_eq!(raw(r.editor.as_ref().unwrap()), b"ABC123");
        r.allow_edits();
        r.editor.as_mut().unwrap().input("99", true).unwrap();
        let saved = raw(r.editor.as_ref().unwrap());
        r.request(&ctx, Intent::Lock);
        r.decide(&ctx, 0);
        drain(&mut r, &ctx);
        assert!(!r.dirty() && !r.editor.as_ref().unwrap().editing);
        assert_eq!(fs::read(&path).unwrap(), saved);
        r.editor.as_mut().unwrap().undo(false);
        assert_eq!(raw(r.editor.as_ref().unwrap()), saved);
        r.allow_edits();
        r.open(&ctx, Some(Ok(path)));
        drain(&mut r, &ctx);
        assert!(!r.editor.as_ref().unwrap().editing)
    }
}

#[test]
fn chinese_case_word_regex_crlf_and_zero_width_are_byte_aligned() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("words.log");
    let text = "RX 温度=10\r\nTX 温度=22\r\nrx 温度=32\rRX 温度上限=50\n";
    for codec in 0..4 {
        let bytes = match codec {
            0 => text.as_bytes().to_vec(),
            1 => encoding_rs::GBK.encode(text).0.into_owned(),
            2 => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            _ => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        };
        fs::write(&p, bytes).unwrap();
        let d = doc(&Origin::open(&p).unwrap(), false, codec);
        let run = |q| run_scan(&d, "", "", q).hits.unwrap();
        let insensitive = run(query("Rx"));
        assert_eq!(insensitive.len, 3);
        let mut q = query("RX");
        q.case = true;
        assert_eq!(run(q).len, 2);
        let mut q = query("温度");
        q.word = true;
        assert_eq!(run(q).len, 3);
        let mut q = query(r"温度=\d+\nTX");
        q.regex = true;
        let h = run(q.clone());
        assert_eq!(h.len, 1);
        assert_eq!(d.copy(h.get(0).unwrap()).unwrap(), "温度=10\nTX");
        q.text = "^".into();
        let starts = run(q.clone());
        assert_eq!(starts.len, 5);
        for i in 0..5 {
            assert!(starts.get(i).unwrap().is_empty());
        }
        q.text = "[".into();
        assert!(run_scan(&d, "rx", "", q).hits.is_err());
        let output = run_scan(&d, "rx", "上限", query("温度"));
        let rows = output.rows.unwrap();
        assert_eq!((rows.total, rows.matched, rows.len), (5, 2, 2));
        assert_eq!(output.hits.unwrap().len, 2);
        let mut q = query(r"10\n.*rx");
        q.regex = true;
        assert_eq!(run_scan(&d, "RX", "", q).hits.unwrap().len, 0);
        assert_eq!(run_scan(&d, "RX", "", query("10\nrx")).hits.unwrap().len, 0);
    }
}

#[test]
fn filter_whole_wrapped_lines_byte_boundaries_and_high_density() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("huge.txt");
    let mut bytes = b"skip\r\n".to_vec();
    bytes.resize(262142, b'a');
    bytes.extend_from_slice("跨块匹配".as_bytes());
    bytes.resize(4 * 1024 * 1024, b'a');
    bytes.extend_from_slice(b" final\nskip\nfinal");
    fs::write(&path, &bytes).unwrap();
    let e = load(&path);
    let d = e.doc();
    let out = run_scan(d, "跨块匹配", "skip", query("final"));
    let rows = out.rows.unwrap();
    assert_eq!((rows.matched, rows.total), (1, 4));
    assert_eq!(rows.len, d.rows - 3);
    assert_eq!(out.hits.unwrap().len, 1);
    let hits = run_scan(d, "", "", query("跨块")).hits.unwrap();
    assert_eq!(hits.get(0), Some(262142..262148));
    let hits = run_scan(d, "", "", query("a")).hits.unwrap();
    assert_eq!(
        hits.len,
        bytes.iter().filter(|&&b| b == b'a' || b == b'A').count() as u64
    );
    assert_eq!(hits.lower(20000), 19994);
    assert_eq!(hits.visible(100..201).count(), 101);
    let mut e = load(&path);
    e.project(Some(rows.clone()));
    assert_eq!(e.visible(0, 3).unwrap()[0].number, 2);
    e.top = 100.;
    e.project(None);
    assert_eq!(e.top, 101.);
    assert_eq!(e.doc().line(d.rows - 1).unwrap().number, 4);
    assert!(
        scan::analyze(
            d,
            &Default::default(),
            &query("a"),
            None,
            &AtomicBool::new(true),
            &AtomicU8::new(0)
        )
        .is_err()
    );
}

#[test]
fn hex_filter_byte_only_cross_rows_chunks_and_hidden_gap() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("packet.bin");
    let mut buf = vec![0u8; 262150];
    buf[15] = 0xaa;
    buf[16] = 0x55;
    buf[32..48].fill(0xbc);
    buf[31] = 0xcd;
    buf[48] = 0xef;
    buf[262143] = 0xaa;
    buf[262144] = 0x55;
    fs::write(&p, &buf).unwrap();
    let e = load(&p);
    let out = run_scan(e.doc(), "aa 55", "", query("AA55"));
    let rows = out.rows.unwrap();
    assert_eq!(rows.matched, 4);
    assert!(rows.contains(0) && rows.contains(1) && rows.contains(16383) && rows.contains(16384));
    let hits = out.hits.unwrap();
    assert_eq!(hits.len, 2);
    assert_eq!(hits.get(1), Some(262143..262145));
    assert_eq!(hits.visible(16..32).count(), 1);
    for q in ["A", "GG", "A 2 F"] {
        assert!(run_scan(e.doc(), "", "", query(q)).hits.is_err());
    }
    assert_eq!(
        run_scan(e.doc(), "", "bc", query("CD EF"))
            .hits
            .unwrap()
            .len,
        0
    );
    assert_eq!(
        run_scan(e.doc(), "", "bc", query("CD BC"))
            .hits
            .unwrap()
            .len,
        0
    );
    assert_eq!(
        run_scan(e.doc(), "", "", query("00 00 00 10"))
            .hits
            .unwrap()
            .len,
        0
    );
    assert_eq!(
        run_scan(e.doc(), "", "", query("2E 2E")).hits.unwrap().len,
        0
    );
}

#[test]
fn projected_selection_cannot_copy_or_damage_hidden_text_save_and_recount() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = Context::default();
    let p = tmp.path().join("s.txt");
    let copy = tmp.path().join("copy.txt");
    let original = "RX 123\r\nTX secret\nRX 123\rRX drop 123\r\n";
    fs::write(&p, original).unwrap();
    let mut r = Reader::default();
    r.open(&ctx, Some(Ok(p.clone())));
    drain(&mut r, &ctx);
    r.allow_edits();
    r.find = true;
    r.query = "123".into();
    r.tools.filter_open = true;
    r.tools.filter.include = "rx".into();
    r.tools.filter.exclude = "drop".into();
    let refresh = |r: &mut Reader| {
        r.sync_scan(&ctx);
        drain(r, &ctx);
    };
    refresh(&mut r);
    assert_eq!(r.tools.hits.len, 2);
    assert_eq!(r.editor.as_mut().unwrap().rows(), 2);
    let e = r.editor.as_mut().unwrap();
    e.move_to(0, false);
    e.move_to(23, true);
    assert!(!e.selection_safe());
    assert!(e.input("BAD", true).is_err());
    r.copy(&ctx, true);
    r.copy(&ctx, false);
    assert!(r.message.is_some());
    assert!(!r.dirty());
    r.original();
    assert!(r.editor.as_ref().unwrap().selection().is_empty());
    r.tools.highlight = false;
    refresh(&mut r);
    let e = r.editor.as_mut().unwrap();
    for (back, idx) in [(false, 0), (true, 1), (false, 0), (false, 1)] {
        r.tools.navigate(e, back);
        assert_eq!(r.tools.current, Some(idx));
    }
    r.tools.go(e, 0);
    r.query = "absent".into();
    refresh(&mut r);
    assert!(r.editor.as_ref().unwrap().selection().is_empty());
    assert_eq!(r.tools.hits.len, 0);
    r.query = "123".into();
    refresh(&mut r);
    r.tools.go(r.editor.as_mut().unwrap(), 0);
    r.original();
    r.editor.as_mut().unwrap().input("456", false).unwrap();
    refresh(&mut r);
    assert_eq!(r.tools.hits.len, 1);
    r.editor.as_mut().unwrap().undo(false);
    refresh(&mut r);
    assert_eq!(r.tools.hits.len, 2);
    r.editor.as_mut().unwrap().undo(true);
    refresh(&mut r);
    assert_eq!(r.tools.hits.len, 1);
    r.tools.full = true;
    refresh(&mut r);
    assert_eq!(r.tools.hits.len, 2);
    r.tools.full = false;
    r.tools.highlight = false;
    refresh(&mut r);
    r.save(&ctx, false, None);
    drain(&mut r, &ctx);
    let expected = original.replacen("123", "456", 1);
    assert_eq!(fs::read(&p).unwrap(), expected.as_bytes());
    r.save(&ctx, true, Some(copy.clone()));
    drain(&mut r, &ctx);
    assert_eq!(fs::read(&copy).unwrap(), expected.as_bytes());
    assert!(!r.editor.as_ref().unwrap().editing);
    r.close_filter();
    refresh(&mut r);
    assert_eq!(r.tools.hits.len, 2);
    assert_eq!(r.query, "123");
    assert!(!r.dirty());
}

#[test]
fn stale_scans_do_not_jump_between_documents_or_views() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("a.log");
    let other = tmp.path().join("b.log");
    fs::write(&p, "rx\r\n".repeat(100000) + "final marker").unwrap();
    fs::write(&other, "new").unwrap();
    let ctx = Context::default();
    let mut r = Reader::default();
    r.open(&ctx, Some(Ok(p)));
    drain(&mut r, &ctx);
    r.find = true;
    for s in ["rx", "r", "xx", "final", "marker"] {
        r.query = s.to_string();
        r.sync_scan(&ctx);
    }
    drain(&mut r, &ctx);
    assert_eq!(r.tools.hits.len, 1);
    assert_eq!(r.tools.hits.get(0), Some(400006..400012));
    r.query = "72 78".into();
    r.change_view(&ctx, true, 0);
    drain(&mut r, &ctx);
    r.sync_scan(&ctx);
    drain(&mut r, &ctx);
    assert!(!r.editor.as_ref().unwrap().editing);
    assert_eq!(r.tools.hits.len, 100000);
    r.query = "78".into();
    r.sync_scan(&ctx);
    r.open(&ctx, Some(Ok(other)));
    drain(&mut r, &ctx);
    assert!(r.query.is_empty() && !r.find && !r.tools.filter_open);
    assert_eq!(r.tools.hits.len, 0);
    assert_eq!(raw(r.editor.as_ref().unwrap()), b"new");
}

// The previous fixed lookahead discarded BEGIN before END arrived. The
// expression spans a chunk boundary, and only the long pair can match.
#[test]
fn regex_over_one_mib_keeps_original_offsets() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("long.log");
    let mut q = query(r"BEGIN.*END");
    q.regex = true;
    let start = 256 * 1024 - 12;
    let payload = (1 << 20) + (128 << 10);
    let text = format!(
        "{}BEGIN{}END\r\nnext",
        "z".repeat(start),
        "x".repeat(payload)
    );
    fs::write(&p, &text).unwrap();
    let e = load(&p);
    let hits = run_scan(e.doc(), "", "", q).hits.unwrap();
    assert!(!hits.incomplete);
    assert_eq!(
        hits.get(0),
        Some(start as u64..(start + payload + 8) as u64)
    );
    assert_eq!(hits.len, 1);
}

#[test]
fn unbounded_regex_reports_uncertainty_without_affecting_short_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("large.log");
    let payload = "x".repeat(3 << 20);
    fs::write(&p, format!("BEGIN{payload}END\nsafe BUY12\n")).unwrap();
    let e = load(&p);
    let scan = |s: &str, filter: &str| {
        let mut q = query(s);
        q.regex = true;
        run_scan(e.doc(), filter, "", q).hits.unwrap()
    };
    let missing = scan("BEGIN.*END", "");
    assert_eq!(missing.len, 0);
    assert!(missing.incomplete);
    let partial = scan("BEGIN.*END|BUY", "");
    assert_eq!(partial.len, 1);
    assert!(partial.incomplete);
    // The large hidden band cannot contaminate an exact filtered result.
    let scoped = scan("BEGIN.*END|BUY", "safe");
    assert_eq!(scoped.len, 1);
    assert!(!scoped.incomplete);
    for s in [r"BUY\d+", r"(?s)BUY.{2}", r"^BEGIN", r"(?-u:[0-9]+)"] {
        let short = scan(s, "");
        assert_eq!(short.len, 1, "{s}");
        assert!(!short.incomplete, "{s}");
    }
    let normal = run_scan(e.doc(), "", "", query("BUY")).hits.unwrap();
    assert!(!normal.incomplete);
    assert_eq!(normal.len, 1);
    let bytes = doc(&Origin::open(&p).unwrap(), true, 0);
    let raw = run_scan(&bytes, "", "", query("42 55 59")).hits.unwrap();
    assert_eq!(raw.get(0), normal.get(0));
    assert!(!raw.incomplete);
}

#[test]
fn regex_boundaries_respect_line_breaks_multibyte_and_true_eof() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("marks.log");
    let line = format!("{}跨界\r\n", "a".repeat(262141));
    fs::write(&p, line.repeat(11) + "最后").unwrap();
    let e = load(&p);
    let scan = |s: &str| {
        let mut q = query(s);
        q.regex = true;
        run_scan(e.doc(), "", "", q).hits.unwrap()
    };
    for s in [r"^a.*跨界$", r"跨界\n", r"跨.{1,2}$", r"^a"] {
        let h = scan(s);
        assert!(!h.incomplete, "{s}");
        assert_eq!(h.len, 11, "{s}");
    }
    let end = scan(r"最后\z");
    assert_eq!(
        end.get(0),
        Some((11 * line.len()) as u64..(11 * line.len() + 6) as u64)
    );
    assert!(!end.incomplete);
}

#[test]
fn filter_and_find_combo_frames_share_one_column_at_each_scale() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("frames.log");
    fs::write(&p, b"12 34").unwrap();
    let palette = Palette52::default();
    let ctx = Context::default();
    let mut reader = Reader::default();
    reader.editor = Some(load(&p));
    reader.find = true;
    reader.tools.filter_open = true;
    reader.tools.filter.include = "12".into();
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        for width in [904., 1001., 1304.] {
            let mut expected = None;
            for hex in [false, true] {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 620.))),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&input.viewport_id)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let mut draw = |ui: &mut egui::Ui| {
                    reader.filter_ui(ui, &palette, hex);
                    reader.area = ui.available_rect_before_wrap();
                    reader.floating_find(ui.ctx(), &palette, hex, None);
                };
                ctx.run_ui(input.clone(), &mut draw).textures_delta.clear();
                let mut output = ctx.run_ui(input, &mut draw);
                output.textures_delta.clear();
                let frames: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| {
                        if let egui::Shape::Rect(r) = &s.shape
                            && r.stroke.width > 0.
                            && (r.rect.width() - 106.).abs() < 0.1
                            && (r.rect.height() - 28.).abs() < 0.1
                        {
                            Some((r.rect.left(), r.rect.right()))
                        } else {
                            None
                        }
                    })
                    .collect();
                assert_eq!(frames.len(), 2, "{width} at {scale}x, hex={hex}");
                assert_eq!(frames[0], frames[1]);
                assert_eq!(*expected.get_or_insert(frames[0]), frames[0]);
            }
        }
    }
}

#[test]
fn line_jump_counts_original_lines_across_anchors_encodings_empty_and_tail() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("line.txt");
    for codec in 0..4 {
        let encode = |s: &str| -> Vec<u8> {
            match codec {
                0 => s.as_bytes().to_vec(),
                1 => encoding_rs::GBK.encode(s).0.to_vec(),
                2 => s.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                _ => s.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            }
        };
        let mut bytes = match codec {
            0 => vec![239, 187, 191],
            2 => vec![255, 254],
            3 => vec![254, 255],
            _ => vec![],
        };
        let wide = "中".repeat(250_001);
        let mut expected = vec![bytes.len() as u64];
        for s in ["第一行\r\n", &wide, "\n", "\r", "末行\r\n"] {
            bytes.extend(encode(s));
            if s.ends_with(['\n', '\r']) {
                expected.push(bytes.len() as u64);
            }
        }
        fs::write(&p, &bytes).unwrap();
        let d = doc(&Origin::open(&p).unwrap(), false, codec);
        assert_eq!(d.line_count, expected.len() as u64);
        for (idx, at) in expected.into_iter().enumerate() {
            let n = idx as u64 + 1;
            let (row, byte) = d.line_start(n).unwrap();
            assert_eq!(
                (byte, d.line(row).unwrap().number, d.row_of(byte).unwrap()),
                (at, n, row)
            );
        }
        assert!(d.line_start(0).is_err());
        assert!(d.line_start(d.line_count + 1).is_err());
    }
    for len in [0, 1, 15, 16, 17, 32, 255] {
        fs::write(&p, vec![65u8; len]).unwrap();
        let o = Origin::open(&p).unwrap();
        for hex in [false, true] {
            let d = doc(&o, hex, 0);
            let n = if hex {
                (len as u64).div_ceil(16).max(1)
            } else {
                1
            };
            assert_eq!(d.line_count, n);
            assert_eq!(d.line_start(n).unwrap(), (n - 1, 16 * (n - 1)));
            assert!(d.line_start(n + 1).is_err());
        }
    }
}

#[test]
fn line_jump_updates_after_edit_undo_redo_and_reveals_hidden_target() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("line.log");
    let original = "RX 123\r\nTX 隐藏\nRX 123\r".repeat(12000);
    fs::write(&p, &original).unwrap();
    let ctx = Context::default();
    let mut r = Reader::default();
    r.open(&ctx, Some(Ok(p.clone())));
    drain(&mut r, &ctx);
    r.find = true;
    r.query = "123".into();
    r.tools.filter_open = true;
    r.tools.filter.include = "RX".into();
    r.sync_scan(&ctx);
    drain(&mut r, &ctx);
    r.jump_to(3).unwrap();
    assert!(r.tools.only());
    r.jump_to(2).unwrap();
    assert!(!r.tools.only());
    assert_eq!(
        r.message,
        Some("已切到高亮全部以显示目标行，过滤条件已保留")
    );
    assert_eq!(r.tools.filter.include, "RX");
    assert_eq!(r.query, "123");
    assert_eq!(r.current().unwrap().0, 8);
    r.close_filter();
    assert!(r.message.is_none());
    assert!(!r.dirty());
    r.allow_edits();
    let e = r.editor.as_mut().unwrap();
    e.input("新增\n", true).unwrap();
    let extra = raw(e).len() - original.len();
    for (redo, delta) in [(None, 1), (Some(false), 0), (Some(true), 1)] {
        if let Some(redo) = redo {
            e.undo(redo);
        }
        assert_eq!(e.doc().line_count, 36001 + delta);
        let (row, offset) = e.doc().line_start(30001 + delta).unwrap();
        assert_eq!(e.doc().line(row).unwrap().number, 30001 + delta);
        assert_eq!(
            offset,
            original.len() as u64 / 12 * 10 + delta * extra as u64
        );
    }
    assert!(r.dirty());
    assert_eq!(fs::read(p).unwrap(), original.as_bytes());
}
