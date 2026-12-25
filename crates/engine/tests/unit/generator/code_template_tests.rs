//! Field templates: reading a code, printing parameters back, and hostile input.

use std::collections::BTreeMap;

use serde_json::{Value as Json, json};

use super::code_template::{Decl, Declared, FieldKind, MATCH_BUDGET, Params, Template, TemplateError, match_any};

fn declared() -> Declared {
    let mut d = Declared::new();
    d.insert("size".into(), Decl { kind: FieldKind::Choice(["7", "9", "12", "15"].map(String::from).to_vec()), default: None });
    d.insert("blocks".into(), Decl { kind: FieldKind::Int { min: 1, max: 4, step: 1 }, default: Some(json!(1)) });
    d
}

const MGN: &str = "MGN{size}{block: C=standard, H=heavy}[E:long]{blocks}R{length: int 40..2000}";

fn params(v: Json) -> Params {
    v.as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect::<BTreeMap<_, _>>()).unwrap_or_default()
}

#[test]
fn a_code_reads_into_typed_parameters_and_prints_back() {
    let t = Template::parse(MGN, &declared()).unwrap();
    let p = t.match_code("MGN15C2R600").unwrap().unwrap();
    assert_eq!(p, params(json!({"size": "15", "block": "standard", "block_code": "C", "long": false, "blocks": 2, "length": 600})));
    assert_eq!(t.print(&p).unwrap(), "MGN15C2R600");
}

#[test]
fn optional_flag_and_letter_maps_round_trip() {
    let t = Template::parse(MGN, &declared()).unwrap();
    for code in ["MGN15CE1R40", "MGN7HE4R2000", "MGN12C3R1999"] {
        let p = t.match_code(code).unwrap().unwrap_or_default();
        assert!(!p.is_empty(), "{code}");
        assert_eq!(t.print(&p).unwrap(), code);
        assert_eq!(t.match_code(&t.print(&p).unwrap()).unwrap(), Some(p));
    }
    let p = t.match_code("mgn-15-h-e-2-r-600").unwrap().unwrap();
    assert_eq!(p["block"], "heavy");
    assert_eq!(p["long"], true);
    assert_eq!(t.print(&p).unwrap(), "MGN15HE2R600");
}

#[test]
fn the_longest_choice_wins_and_a_later_failure_backs_up() {
    let mut d = Declared::new();
    d.insert("a".into(), Decl { kind: FieldKind::Choice(vec!["1".into(), "12".into()]), default: None });
    let t = Template::parse("{a}{b: int 1..9}", &d).unwrap();
    // "12" would leave nothing for b, so a is "1" and b is 2.
    assert_eq!(t.match_code("12").unwrap().unwrap(), params(json!({"a": "1", "b": 2})));
    assert_eq!(t.match_code("123").unwrap().unwrap(), params(json!({"a": "12", "b": 3})));
}

#[test]
fn numbers_are_checked_for_range_step_and_leading_zeros() {
    let t = Template::parse("L{n: int 20..100 step 5}", &Declared::new()).unwrap();
    assert!(t.match_code("L25").unwrap().is_some());
    assert!(t.match_code("L26").unwrap().is_none());
    assert!(t.match_code("L15").unwrap().is_none());
    assert!(t.match_code("L0025").unwrap().is_none());
    assert!(matches!(t.print(&params(json!({"n": 26}))), Err(TemplateError::Field { .. })));
    let d = Template::parse("W{w: decimal 0.5..9 step 0.5 digits 1}", &Declared::new()).unwrap();
    assert_eq!(d.match_code("W2.5").unwrap().unwrap()["w"], json!(2.5));
    assert!(d.match_code("W2.7").unwrap().is_none());
    assert!(d.match_code("W2.55").unwrap().is_none());
    assert_eq!(d.print(&params(json!({"w": 3.0}))).unwrap(), "W3");
}

#[test]
fn an_optional_part_gives_its_declared_default_when_left_out() {
    let t = Template::parse("X{size}[-{blocks}]", &declared()).unwrap();
    assert_eq!(t.match_code("X9").unwrap().unwrap(), params(json!({"size": "9", "blocks": 1})));
    assert_eq!(t.match_code("X9-3").unwrap().unwrap()["blocks"], json!(3));
    assert_eq!(t.print(&params(json!({"size": "9", "blocks": 1}))).unwrap(), "X9");
    assert_eq!(t.print(&params(json!({"size": "9", "blocks": 3}))).unwrap(), "X9-3");
}

#[test]
fn several_templates_are_tried_in_order() {
    let a = Template::parse("A{n: int 1..9}", &Declared::new()).unwrap();
    let b = Template::parse("B{n: int 1..9}", &Declared::new()).unwrap();
    let (i, p) = match_any(&[a.clone(), b.clone()], "b7").unwrap().unwrap();
    assert_eq!((i, p["n"].clone()), (1, json!(7)));
    assert!(match_any(&[a, b], "C7").unwrap().is_none());
}

#[test]
fn a_text_field_takes_its_escape_characters() {
    let mut d = Declared::new();
    let extra = super::code_template::CharSet::parse("[A-Za-z0-9/]").unwrap();
    d.insert("id".into(), Decl { kind: FieldKind::Text { min: 1, max: 8, extra }, default: None });
    let t = Template::parse("P{id}", &d).unwrap();
    assert_eq!(t.match_code("PAB/12").unwrap().unwrap()["id"], json!("AB/12"));
    assert!(super::code_template::CharSet::parse("A-Z").is_err());
}

#[test]
fn a_malformed_template_is_refused_in_words() {
    for src in [
        "",
        "A{",
        "A}",
        "A[",
        "A]",
        "A[]",
        "{x: int 5..1}",
        "{x: nope 1..2}",
        "{1x: int 1..2}",
        "{size}",
        "{x: int 1..2}{x: text 0..3}",
        "[[[[[[A]]]]]]",
        "{a: A=}",
    ] {
        assert!(Template::parse(src, &Declared::new()).is_err(), "{src:?}");
    }
}

#[test]
fn hostile_input_is_refused_not_run_away_with() {
    let t = Template::parse(MGN, &declared()).unwrap();
    assert!(matches!(t.match_code(&"9".repeat(129)), Err(TemplateError::Limit { .. })));
    assert!(matches!(Template::parse(&"A".repeat(257), &Declared::new()), Err(TemplateError::Limit { .. })));
    let many = (0..40).map(|i| format!("{{f{i}: int 0..9}}")).collect::<String>();
    assert!(matches!(Template::parse(&many, &Declared::new()), Err(TemplateError::Limit { .. })));
    for code in ["", " ", "\u{0}", "MGN\u{202e}15", "ＭＧＮ15", "MGN15C2R", "MGN15C2R99999999999999999999", "-----", "🦀🦀🦀"] {
        let _ = t.match_code(code);
    }
    // Many ways to split the same digits: the step budget ends the search.
    let src = (0..10).map(|i| format!("{{n{i}: int 0..99999}}")).collect::<String>();
    let greedy = Template::parse(&src, &Declared::new()).unwrap();
    let r = greedy.match_code(&format!("{}x", "1".repeat(100)));
    assert!(matches!(r, Err(TemplateError::Limit { what: "matching steps", limit }) if limit == MATCH_BUDGET as usize));
}

#[test]
fn an_option_set_reads_in_any_order_and_prints_in_the_declared_one() {
    let t = Template::parse("HFS5-{w: int 20..100}{o: set(-LTP, -RTP, -SC:int 0..99)}", &Declared::new()).unwrap();
    let a = t.match_code("HFS5-30-RTP-LTP-SC12").unwrap().unwrap();
    let b = t.match_code("hfs5 30 sc12 ltp rtp").unwrap().unwrap();
    assert_eq!(a, b);
    assert_eq!(a["o"], json!({"LTP": true, "RTP": true, "SC": 12}));
    assert_eq!(t.print(&a).unwrap(), "HFS5-30-LTP-RTP-SC12");
    assert_eq!(t.match_code("HFS5-30").unwrap().unwrap()["o"], json!({}));
    assert!(t.match_code("HFS5-30-LTP-LTP").unwrap().is_none());
    assert!(matches!(t.print(&params(json!({"w": 30, "o": {"NOPE": true}}))), Err(TemplateError::Field { .. })));
}

#[test]
fn a_free_tail_keeps_what_is_typed() {
    let t = Template::parse("MGN{n: int 1..9}[+{tail: rest}]", &Declared::new()).unwrap();
    assert_eq!(t.match_code("MGN5+SPECIAL-X").unwrap().unwrap()["tail"], json!("SPECIAL-X"));
    assert!(t.match_code("MGN5").unwrap().is_some());
    assert_eq!(t.print(&params(json!({"n": 5, "tail": "A-1"}))).unwrap(), "MGN5+A-1");
}

#[test]
fn a_required_separator_must_be_there() {
    let t = Template::parse(r"E-SFJ{d: int 1..99}\-{l: int 1..99}", &Declared::new()).unwrap();
    assert_eq!(t.match_code("e sfj 12-5").unwrap().unwrap(), params(json!({"d": 12, "l": 5})));
    assert!(t.match_code("E-SFJ125").unwrap().is_none());
    assert_eq!(t.print(&params(json!({"d": 12, "l": 5}))).unwrap(), "E-SFJ12-5");
}

#[test]
fn a_template_names_its_literal_prefixes_for_an_index() {
    let t = Template::parse(MGN, &declared()).unwrap();
    assert_eq!(t.prefixes(), ["MGN7", "MGN9", "MGN12", "MGN15"].map(String::from).to_vec());
}

#[test]
fn signed_numeric_fields_round_trip_and_keep_separator_fallback() {
    for (source, value, code) in [("N{n: int -5..5}", json!(-3), "N-3"), ("N{n: decimal -5..5 digits 1}", json!(-2.5), "N-2.5")] {
        let t = Template::parse(source, &Declared::new()).unwrap();
        let p = params(json!({"n": value}));
        assert_eq!(t.print(&p).unwrap(), code);
        assert_eq!(t.match_code(code).unwrap().unwrap()["n"], p["n"]);
        assert_eq!(t.match_code(&code.replacen('N', "N _ ", 1)).unwrap(), None);
    }
    let t = Template::parse("N{n: int 1..5}", &Declared::new()).unwrap();
    assert_eq!(t.match_code("N-3").unwrap().unwrap()["n"], 3);
}

#[test]
fn option_sets_backtrack_to_shorter_and_empty_readings() {
    let t = Template::parse("P{o: set(-A, -AB)}B", &Declared::new()).unwrap();
    let p = params(json!({"o": {"A": true}}));
    assert_eq!(t.print(&p).unwrap(), "P-AB");
    assert_eq!(t.match_code("P-AB").unwrap(), Some(p));
    assert_eq!(t.match_code("PB").unwrap().unwrap()["o"], json!({}));
}

#[test]
fn minimum_signed_integer_bound_is_rejected_without_overflow() {
    assert!(Template::parse("N{n: int -9223372036854775808..5}", &Declared::new()).is_err());
}

#[test]
fn decimal_printing_rejects_lost_precision() {
    let t = Template::parse("N{n: decimal 0..1 digits 1}", &Declared::new()).unwrap();
    assert!(t.print(&params(json!({"n": 0.24}))).is_err());
    assert_eq!(t.print(&params(json!({"n": 0.2}))).unwrap(), "N0.2");
}

#[test]
fn a_decimal_zero_after_a_dash_reads_and_prints_as_zero() {
    // The dash can be a separator or a sign: "-0" is the number 0, not a negative zero that prints
    // as `N--0` and cannot be read back. Every check runs, so a failure lists all that are wrong.
    let t = Template::parse("N-{n: decimal 0..9 digits 1}", &Declared::new()).unwrap();
    let mut wrong = Vec::new();
    for code in ["N-0", "N-0.0"] {
        let read = t.match_code(code).unwrap().unwrap();
        if !read["n"].as_f64().is_some_and(|n| n == 0.0 && n.is_sign_positive()) {
            wrong.push(format!("{code} reads as {read:?}"));
        }
    }
    for (given, code) in [(json!(0), "N-0"), (json!(-0.0), "N-0"), (json!(2.5), "N-2.5")] {
        let printed = t.print(&params(json!({"n": given}))).map_err(|e| e.to_string());
        if printed != Ok(code.to_string()) {
            wrong.push(format!("{given} prints as {printed:?}, not {code}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_whole_number_past_every_range_is_out_of_range_not_fractional() {
    let t = Template::parse("L{n: int 20..100}", &Declared::new()).unwrap();
    let mut wrong = Vec::new();
    for (given, words) in [
        (json!(1e13), "is outside 20..100"),
        (json!(1e300), "is outside 20..100"),
        (json!(u64::MAX), "is outside 20..100"),
        (json!(-1e13), "is outside 20..100"),
        (json!(50.5), "must be a whole number"),
        (json!("50"), "must be a whole number"),
        (json!(null), "must be a whole number"),
    ] {
        let message = t.print(&params(json!({"n": given}))).unwrap_err().to_string();
        if !message.contains(words) {
            wrong.push(format!("{given}: `{message}` lacks `{words}`"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn letter_map_alias_keeps_the_matched_token() {
    let t = Template::parse("{v: C=standard, D=standard}", &Declared::new()).unwrap();
    let p = t.match_code("d").unwrap().unwrap();
    assert_eq!(p["v_code"], "D");
    assert_eq!(t.print(&p).unwrap(), "D");
    assert!(t.print(&params(json!({"v": "standard", "v_code": "E"}))).is_err());
}

#[test]
fn adjacent_fields_cannot_print_a_different_split() {
    let p = params(json!({"a": 1, "b": 23}));
    let t = Template::parse("X{a: int 1..99}{b: int 1..99}", &Declared::new()).unwrap();
    assert!(t.print(&p).is_err());
    let t = Template::parse("X{a: int 1..99}-{b: int 1..99}", &Declared::new()).unwrap();
    assert_eq!(t.print(&p).unwrap(), "X1-23");
    assert_eq!(t.print(&params(json!({"a": 12, "b": 3}))).unwrap(), "X12-3");
}

#[test]
fn match_count_detects_case_insensitive_overlap() {
    let templates = ["ABC", "abc"].map(|s| Template::parse(s, &Declared::new()).unwrap());
    assert_eq!(super::code_template::match_count(&templates, "ABC").unwrap(), 2);
}

#[test]
fn catalogue_codes_require_separators_to_be_single_and_between_parts() {
    let sources = [
        "HBLTS{n: int 1..99}[-{m: int 1..99}][-{suffix: C}]",
        "HNTT{n: int 1..99}[-{m: int 1..99}]",
        "HNTTSN{n: int 1..99}-{m: int 1..99}",
        r"C\-SCSAW{n: int 1..99}-{m: int 1..99}",
        r"E\-SCD{n: int 1..99}",
        r"E\-SCSPD{n: int 1..99}",
        r"E\-SCDJ{n: int 1..99}-{m: int 1..99}",
        r"E\-SHSTM{n: int 1..99}-{m: int 1..99}",
        r"E\-SHSTB{n: int 1..99}-{m: int 1..99}",
        r"E\-STHWRBK{n: int 1..99}",
        r"E\-STHRB{n: int 1..99}",
        r"E\-STHWIRB{n: int 1..99}",
        r"E\-LBF{n: int 1..99}UU",
        r"E\-LB{n: int 1..99}{suffix: TUU|DUU}",
        r"E\-PSFJ{n: int 1..99}-{m: int 1..999}",
        r"E\-PSFJT{n: int 1..99}-{m: int 1..999}[-M{k: int 1..9}]",
        r"E\-PSFG{n: int 1..99}-{m: int 1..999}[-FC{f: int 1..99}][-A{a: int 1..99}]",
        r"E\-PSSFJ{n: int 1..99}-{m: int 1..999}[-WFC{f: int 1..99}][-A{a: int 1..99}][-E{e: int 1..99}][-{end: LKC}]",
    ];
    let templates: Vec<_> = sources.iter().map(|s| Template::parse(s, &Declared::new()).unwrap()).collect();
    for code in [
        "HBLTS5-",
        "HNTT5-",
        "HNTT5-4-",
        "E-SCD12-",
        "E-SCSPD6-",
        "E-SCDJ12-10-",
        "E-SHSTM8-25-",
        "E-STHWRBK12-",
        "E-STHRB8-",
        "E-STHWIRB8-",
        "E-LBF20UU-",
        "E-LB10TUU_",
        "HBLTS5--C",
        "HNTT5--4",
        "E-SHSTM8--25",
        "-HNTT5-4",
        "_E-STHRB8",
        "-HBLTS5",
        "HBLTS5 - C",
        "HBLTS5-_C",
        "HNTT5-_4",
        "E-SHSTM8-_25",
        "HBLTS5_",
        "HBLTS5/",
        "HBLTS5.",
        "ELB20TUU",
    ] {
        assert_eq!(match_any(&templates, code).unwrap(), None, "{code:?}");
    }
    for code in [
        "HBLTS5-4",
        // Whitespace around a pasted code is trimmed, so these still read.
        " HBLTS5-C",
        "HBLTS5-C \n",
        "HBLTS5-C",
        "HBLTS5-4-C",
        "HBLTS5C",
        "HBLTS5 C",
        "hblts5-c",
        "HNTT5-4",
        "HNTTSN5-3",
        "hntt5-4",
        "C-SCSAW12-10",
        "E-SCDJ12-10",
        "E-SHSTM8-25",
        "E-SHSTB12-15",
        "E-STHWRBK12",
        "E-STHRB12",
        "E-STHWIRB8",
        "E-LB20TUU",
        "E-LB12DUU",
        "E-PSFJ6-20",
        "E-PSFJT6-30-M3",
        "E-PSFG16-250-FC20-A10",
        "E-PSSFJ30-500-WFC40-A10-E20-LKC",
    ] {
        assert!(match_any(&templates, code).unwrap().is_some(), "{code}");
    }
}

#[test]
fn separator_no_match_allows_a_raw_fallback_including_the_script_reader() {
    let first = Template::parse("HBLTS{n: int 1..9}", &Declared::new()).unwrap();
    let raw = Template::parse("{raw: rest}", &Declared::new()).unwrap();
    let templates = [first.clone(), raw];
    for code in ["HBLTS5-", "-HBLTS5", "HBLTS5--"] {
        assert_eq!(first.match_code(code).unwrap(), None);
        let expected = Some((1, params(json!({"raw": code}))));
        assert_eq!(match_any(&templates, code).unwrap(), expected);
        assert_eq!(super::script::read_code(&templates, code).unwrap(), expected);
    }
}

#[test]
fn required_edge_separators_are_consumed_only_as_written() {
    for (source, code) in [(r"\-X{n: int 1..9}", "-X5"), (r"X{n: int 1..9}\-", "X5-"), (r"X{n: int 1..9}\-\-", "X5--")] {
        let t = Template::parse(source, &Declared::new()).unwrap();
        let p = t.match_code(code).unwrap().unwrap();
        assert_eq!(t.print(&p).unwrap(), code);
        assert_eq!(t.match_code(&format!("{code}-")).unwrap(), None);
    }
    let t = Template::parse(r"X{n: int 1..9}\-{m: int 1..9}", &Declared::new()).unwrap();
    assert!(t.match_code("X5-4").unwrap().is_some());
    assert_eq!(t.match_code("X5--4").unwrap(), None);
}
