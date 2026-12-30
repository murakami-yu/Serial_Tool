use serialtool_core::{
    config::{load_frame_templates_from_str, save_frame_templates_to_string},
    framing::{FieldPlotConfig, FieldPlotEvaluator, FrameParser, FrameTester},
};

#[test]
fn payload_named_cmd_and_frame_command_have_distinct_offsets_and_scopes() {
    let json = r#"[
        {"name":"inside","header":"AA","checksum":"sum8","checksumScope":"payload",
         "fields":[{"kind":"length","size":1},{"kind":"data","subFields":[
             {"name":"cmd","dataType":"u8","offset":0,"kind":"cmd","matchHex":"FF"}]}]},
        {"name":"outside","header":"AA","checksum":"sum8","checksumScope":"payload",
         "fields":[{"kind":"length","size":1,"lengthScope":"cmdAndPayload"},
                   {"kind":"cmd","size":1,"matchHex":"03"},{"kind":"data"}]}
    ]"#;
    let loaded = load_frame_templates_from_str(json).unwrap();
    assert!(!loaded.fell_back_to_defaults);
    assert_eq!(loaded.skipped_corrupt_items, 0);
    let saved = save_frame_templates_to_string(&loaded.templates).unwrap();
    let templates = load_frame_templates_from_str(&saved).unwrap().templates;
    assert_eq!(templates, loaded.templates);
    let inside = &templates[0];
    // Unknown subfield keys survive a round trip but do not impose matching or command semantics.
    assert_eq!(inside.fields[1].sub_fields[0].extra["kind"], "cmd");
    let raw = FrameTester::build_sample_hex(inside, Some(&[3, 0x10]), Some(&[0x99]));
    assert_eq!(raw, "AA 02 03 10 13");
    let test = FrameTester::test(inside, &raw);
    assert!(test.ok, "{test:?}");
    assert_eq!(test.sub_fields[0].name, "cmd");
    assert_eq!(test.sub_fields[0].numeric_value, Some(3.0));
    let mut parser = FrameParser::new(inside.clone()).unwrap();
    let frames = parser.feed(&test.raw_bytes);
    assert_eq!(frames.len(), 1);
    let f = &frames[0];
    assert!(f.ok);
    assert_eq!(
        (f.command_offset, f.payload_offset, f.payload_length),
        (-1, 2, 2)
    );
    let plot = FieldPlotConfig {
        width: 1,
        command_hex: "03".into(),
        ..Default::default()
    };
    assert_eq!(FieldPlotEvaluator::evaluate(&plot, f), None);

    let outside = &templates[1];
    let raw = FrameTester::build_sample_hex(outside, Some(&[0x10]), None);
    assert_eq!(raw, "AA 02 03 10 10");
    let test = FrameTester::test(outside, &raw);
    assert!(test.ok, "{test:?}");
    let mut parser = FrameParser::new(outside.clone()).unwrap();
    assert!(parser.feed(&[0xAA, 2, 4, 0x10, 0x10]).is_empty());
    let frames = parser.feed(&test.raw_bytes);
    assert_eq!(frames.len(), 1);
    let f = &frames[0];
    assert!(f.ok);
    assert_eq!(
        (f.command_offset, f.payload_offset, f.payload_length),
        (2, 3, 1)
    );
    assert_eq!(FieldPlotEvaluator::evaluate(&plot, f), Some(16.0));

    let mut invalid = inside.clone();
    invalid.fields[1].sub_fields[0].data_type = "cmd".into();
    assert!(invalid.validate().is_err());
}
