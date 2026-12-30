use super::*;
use std::fs;

fn text(doc: &Document) -> String {
    (0..doc.count())
        .map(|n| doc.page(n, &AtomicBool::new(false)).unwrap().text)
        .collect()
}

#[test]
fn six_formats_bom_controls_and_tail() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["mD", "LOG", "txt", "dat", "hEX"] {
        let p = tmp.path().join(format!("测试 文件.{name}"));
        fs::write(&p, b"\xef\xbb\xbf:00000001FF\r\n\r\nAA 55\n").unwrap();
        let doc = Document::open(&p).unwrap();
        assert!(!doc.hex);
        assert_eq!(text(&doc), ":00000001FF\n\nAA 55\n");
    }
    for name in ["BIN", "dat", "hex"] {
        let p = tmp.path().join(format!("data.{name}"));
        fs::write(&p, b"0123456789abcdef\x00\xffZ").unwrap();
        let mut doc = Document::open(&p).unwrap();
        assert!(doc.hex);
        let dump = text(&doc);
        assert!(
            dump.starts_with("00000000  30 31")
                && dump.contains("00000010  00 FF 5A")
                && dump.ends_with("..Z")
        );
        doc.hex = false;
        assert!(!text(&doc).contains('\0'));
    }
    let p = tmp.path().join("empty.log");
    fs::write(&p, []).unwrap();
    assert_eq!(text(&Document::open(&p).unwrap()), "");
    assert!(Document::open(tmp.path()).is_err());
    let bad = tmp.path().join("test.exe");
    fs::write(&bad, []).unwrap();
    assert!(Document::open(&bad).is_err());
    assert!(Document::open(&tmp.path().join("missing.txt")).is_err());
}

#[test]
fn boundaries_crlf_utf8_gbk_surrogates_and_literal_search() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("sample.dat");
    let token = AtomicBool::new(false);
    for (enc, needle) in [
        (0, "🙂"),
        (1, "串"),
        (2, "🙂"),
        (3, "🙂"),
        (0, "\r\n"),
        (2, "\r\n"),
    ] {
        let size = if enc < 2 { 8191 } else { 4094 };
        let value = format!("{}{needle}tail\n\n后", "a".repeat(size));
        let raw: Vec<u8> = match enc {
            0 => value.as_bytes().to_vec(),
            1 => encoding_rs::GBK.encode(&value).0.into_owned(),
            2 => std::iter::once(0xfeff)
                .chain(value.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect(),
            _ => std::iter::once(0xfeff)
                .chain(value.encode_utf16())
                .flat_map(u16::to_be_bytes)
                .collect(),
        };
        fs::write(&p, raw).unwrap();
        let mut doc = Document::open(&p).unwrap();
        assert_eq!(enc, doc.codec);
        assert!(!doc.hex);
        assert_eq!(text(&doc), value.replace("\r\n", "\n"));
        let q = format!("a{}tail", needle.replace("\r\n", "\n"));
        for back in [false, true] {
            let page = doc
                .find(0, None, &q, back, &token, &Default::default())
                .unwrap();
            assert_eq!(&page.text[page.hit.unwrap()], q);
        }
        doc.hex = true;
        assert!(doc.page(0, &token).unwrap().text.starts_with("00000000"));
    }
}

#[test]
fn large_sparse_file_cancel_reopen_and_cross_page_hits() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("stream.bin");
    let mut data = vec![1; 2047];
    data.extend([0xaa, 0x55, 0xff, 0xaa, 0x55]);
    fs::write(&p, &data).unwrap();
    let file = fs::OpenOptions::new().write(true).open(&p).unwrap();
    file.set_len((1u64 << 32) + 1).unwrap();
    drop(file);
    let doc = Document::open(&p).unwrap();
    let token = AtomicBool::new(false);
    let page = doc.page(doc.count() - 1, &token).unwrap();
    assert!(page.text.starts_with("100000000  00"));
    let a = doc
        .find(0, None, "AA 55", false, &token, &Default::default())
        .unwrap();
    assert_eq!(a.position, Some(2047));
    let b = doc
        .find(0, a.position, "AA 55", false, &token, &Default::default())
        .unwrap();
    assert_eq!((b.number, b.position), (1, Some(2)));
    let previous = doc
        .find(
            b.number,
            b.position,
            "AA 55",
            true,
            &token,
            &Default::default(),
        )
        .unwrap();
    assert_eq!(previous.position, a.position);
    token.store(true, Ordering::Relaxed);
    assert!(
        doc.find(0, None, "FF FF", false, &token, &Default::default())
            .is_err()
    );
    fs::write(&p, []).unwrap();
    token.store(false, Ordering::Relaxed);
    assert!(doc.page(0, &token).is_err());
}

#[test]
fn long_unbroken_line_and_last_page_search() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("big.log");
    let mut out = fs::File::create(&p).unwrap();
    let chunk = vec![b'a'; 65536];
    for _ in 0..1024 {
        out.write_all(&chunk).unwrap();
    }
    out.write_all(b"END").unwrap();
    drop(out);
    let token = AtomicBool::new(false);
    let start = Instant::now();
    let doc = Document::open(&p).unwrap();
    assert_eq!(doc.page(0, &token).unwrap().text.len(), 8192);
    let first = start.elapsed();
    let hit = doc
        .find(0, None, "END", false, &token, &Default::default())
        .unwrap();
    assert_eq!(hit.number, 8192);
    assert_eq!(hit.text, "END");
    eprintln!(
        "64 MiB + 3 unbroken bytes, load first page {first:?}, including last-page search {:?}",
        start.elapsed()
    );
}

#[test]
fn last_request_wins_and_cancel_drops_results() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("long.txt");
    fs::write(&p, "a".repeat(1024 * 1024)).unwrap();
    let mut reader = Reader::default();
    let ctx = egui::Context::default();
    let wait = |reader: &mut Reader| {
        let start = Instant::now();
        while reader.busy() {
            reader.poll(&ctx);
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    for _ in 0..20 {
        reader.open(&ctx, Some(Ok(p.clone())));
    }
    wait(&mut reader);
    assert_eq!(reader.page.as_ref().unwrap().text.len(), 8192);
    reader.open(&ctx, Some(Err("取消")));
    wait(&mut reader);
    assert!(reader.active());
    reader.query = "missing".into();
    reader.search(&ctx, false);
    reader.close();
    reader.poll(&ctx);
    assert!(!reader.active() && !reader.busy());
}
