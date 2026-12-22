//! What a state file's bytes are to a build: older, the same, newer by its version, newer at the same version, or
//! damaged.

use serde::Deserialize;
use serde_json::json;

use super::*;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Colour {
    Red,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Shape {
    Dot,
    Line { length: u32 },
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Item {
    #[serde(default)]
    colour: Option<Colour>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    hidden: bool,
    shape: Shape,
    #[serde(default)]
    ratio: f32,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Doc {
    version: u32,
    items: Vec<Item>,
}

const V2: Schema = Schema {
    current: 2,
    ladder: &[Migration {
        from: 1,
        apply: |mut doc| {
            let old = doc.as_object_mut().and_then(|o| o.remove("things"));
            doc["items"] = old.ok_or("no `things`")?;
            Ok(doc)
        },
    }],
};

fn kind(doc: &Value) -> Kind {
    parse::<Doc>(&serde_json::to_vec(doc).unwrap(), &V2).kind()
}

fn doc(item: Value) -> Value {
    json!({"version": 2, "items": [item]})
}

fn dot() -> Value {
    json!({"colour": "red", "shape": {"type": "dot"}, "ratio": 0.1})
}

#[test]
fn an_older_file_is_migrated_and_a_current_one_read_as_it_is() {
    let old = br#"{"version":1,"things":[{"shape":{"type":"line","length":3}}]}"#;
    let Parsed::Ok { value, from, migrated } = parse::<Doc>(old, &V2) else {
        panic!("not migrated");
    };
    assert_eq!(
        (from, value.version, value.items[0].shape == Shape::Line { length: 3 }),
        (1, 2, true)
    );
    let migrated: Value = serde_json::from_slice(&migrated.expect("to publish")).unwrap();
    assert_eq!(
        migrated,
        json!({"version": 2, "items": [{"shape": {"type": "line", "length": 3}}]})
    );

    let Parsed::Ok { from, migrated, .. } = parse::<Doc>(&serde_json::to_vec(&doc(dot())).unwrap(), &V2) else {
        panic!("current");
    };
    assert_eq!((from, migrated), (2, None));
}

/// An older file's key the ladder leaves and this build cannot write back is never published away.
#[test]
fn a_migration_that_would_drop_a_key_is_refused() {
    for old in [
        json!({"version": 1, "things": [dot()], "pins": ["t_1"]}),
        json!({"version": 1, "things": [{"shape": {"type": "dot"}, "pinned": true}]}),
    ] {
        assert_eq!(kind(&old), Kind::TooNew(1), "{old}");
    }
}

#[test]
fn a_higher_version_is_newer_however_large() {
    assert_eq!(kind(&json!({"version": 3})), Kind::TooNew(3));
    assert_eq!(kind(&json!({"version": 99_999_999_999_u64})), Kind::TooNew(u32::MAX));
}

#[test]
fn a_value_this_build_does_not_have_is_newer_not_damaged() {
    let mut unit = dot();
    unit["colour"] = json!("mauve");
    let mut tagged = dot();
    tagged["shape"] = json!({"type": "cube"});
    let mut widened = dot();
    widened["colour"] = json!({"rgb": [1, 2, 3]});
    for item in [unit, tagged, widened] {
        assert_eq!(kind(&doc(item.clone())), Kind::TooNew(2), "{item}");
    }
}

#[test]
fn a_key_that_writing_back_would_drop_is_newer() {
    let with = |key: &str, value: Value| {
        let mut item = dot();
        item[key] = value;
        doc(item)
    };
    for value in [json!(true), json!(1), json!("x"), json!([0]), json!({"a": null})] {
        assert_eq!(kind(&with("pinned", value.clone())), Kind::TooNew(2), "{value}");
    }
    let mut nested = dot();
    nested["shape"]["width"] = json!(4);
    assert_eq!(kind(&doc(nested)), Kind::TooNew(2));
    // What a missing key reads as loses nothing.
    for value in [
        json!(null),
        json!(false),
        json!(0),
        json!(0.0),
        json!(""),
        json!([]),
        json!({}),
    ] {
        assert_eq!(kind(&with("pinned", value.clone())), Kind::Ok, "{value}");
    }
    // Keys the type skips when they are empty, and a whole number in a float field.
    assert_eq!(kind(&with("hidden", json!(false))), Kind::Ok);
    assert_eq!(kind(&with("note", json!(null))), Kind::Ok);
    assert_eq!(kind(&with("ratio", json!(12))), Kind::Ok);
    // A number the field cannot hold exactly would be rewritten.
    assert_eq!(kind(&with("ratio", json!(0.123_456_789_012))), Kind::TooNew(2));
}

#[test]
fn what_no_build_wrote_is_unusable() {
    for bytes in [
        &b"nope"[..],
        b"[]",
        br#"{"items":[]}"#,
        br#"{"version":0,"items":[]}"#,
        br#"{"version":"2","items":[]}"#,
        br#"{"version":2,"items":5}"#,
        br#"{"version":2}"#,
        br#"{"version":1}"#,
    ] {
        assert_eq!(
            parse::<Doc>(bytes, &V2).kind(),
            Kind::Unusable,
            "{}",
            String::from_utf8_lossy(bytes)
        );
    }
}

#[test]
fn a_file_from_before_it_had_a_version_is_at_version_one() {
    let bare = br#"{"things":[{"shape":{"type":"dot"}}]}"#;
    assert_eq!(parse::<Doc>(bare, &V2).kind(), Kind::Unusable);
    let Parsed::Ok { from, value, .. } = parse_unversioned::<Doc>(bare, &V2) else {
        panic!("not read");
    };
    assert_eq!((from, value.version), (1, 2));
    assert_eq!(
        parse_unversioned::<Doc>(br#"{"version":3}"#, &V2).kind(),
        Kind::TooNew(3)
    );
    for junk in [&b"nope"[..], b"[]", br#"{"version":"x"}"#] {
        assert_eq!(parse_unversioned::<Doc>(junk, &V2).kind(), Kind::Unusable);
    }
}

#[test]
fn the_names_beside_a_file_and_its_envelope() {
    let file = Path::new("/s/ui.json");
    assert_eq!(bak_path(file), Path::new("/s/ui.json.bak"));
    assert_eq!(tmp_path(file, 7), Path::new("/s/ui.json.tmp.7"));
    assert!(has_envelope(br#"{"version":1}"#));
    assert!(!has_envelope(br#"{"items":[]}"#));
}

#[test]
fn quarantine_names_count_up() {
    let file = Path::new("/s/ui.json");
    assert_eq!(quarantine_name(file, 7, 0), Path::new("/s/ui.json.corrupt-7"));
    assert_eq!(quarantine_name(file, 7, 2), Path::new("/s/ui.json.corrupt-7-2"));
}
