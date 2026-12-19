use serde_json::json;

use super::*;

const TEXT: &str = r#"// my settings
{
  "theme": "dark", /* keep */
  "list": [1, 2,],
  "nested": {"a": {"b": [true, null]}},
  "esc": "a\"b\\c\u00e9",
}
"#;

#[test]
fn comments_trailing_commas_and_escapes_are_read_with_their_spans() {
    let root = parse(TEXT).unwrap();
    let theme = root.get("theme").unwrap();
    assert_eq!(&TEXT[theme.span.clone()], r#""theme": "dark""#);
    assert_eq!(theme.value.as_str(), Some("dark"));
    assert_eq!(root.get("list").unwrap().value.items().len(), 2);
    assert_eq!(root.get("esc").unwrap().value.as_str(), Some("a\"b\\c\u{e9}"));
    let nested = &root.get("nested").unwrap().value;
    assert_eq!(&TEXT[nested.span()], r#"{"a": {"b": [true, null]}}"#);
    assert!(root.get("missing").is_none());
    assert_eq!(theme.value.items(), &[] as &[Node]);
    assert!(root.as_str().is_none() && theme.value.get("x").is_none());
}

#[test]
fn malformed_text_is_refused() {
    for bad in [
        "",
        "{",
        "{\"a\" 1}",
        "{\"a\": 1 \"b\": 2}",
        "[1 2]",
        "{1: 2}",
        "{\"a\": tru}",
        "/* open",
        "{} x",
        "\"open",
        "{\"a\": [1,]]}",
    ] {
        assert_eq!(parse(bad), Err(Malformed), "{bad:?}");
    }
    let nested = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    assert!(parse(&nested(65)).is_ok(), "64 levels below the root");
    assert_eq!(parse(&nested(66)), Err(Malformed));
    let objects = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
    assert!(parse(&objects(64)).is_ok());
    assert_eq!(parse(&objects(70)), Err(Malformed));
    let keys = format!("{}1{}", "{\"a\":[".repeat(40), "]}".repeat(40));
    assert_eq!(parse(&keys), Err(Malformed));
    // An object in a key's place counts as a level too: a hostile file never exhausts the stack.
    assert_eq!(parse(&"{".repeat(100_000)), Err(Malformed));
    assert!(parse("  // c\n {} // after\n").is_ok());
    assert!(parse("-1.5e3").is_ok());
}

#[test]
fn appending_keeps_everything_else_byte_for_byte() {
    let root = parse(TEXT).unwrap();
    let out = append(TEXT, &root, Some("new"), &json!({"k": 1}));
    assert_eq!(
        out,
        TEXT.replace(
            r#""esc": "a\"b\\c\u00e9","#,
            "\"esc\": \"a\\\"b\\\\c\\u00e9\",\n  \"new\": {\n    \"k\": 1\n  },"
        )
    );
    assert!(parse(&out).is_ok());
    let list = &parse(TEXT).unwrap().get("list").unwrap().value.clone();
    let out = append(TEXT, list, None, &json!(3));
    assert!(out.contains("[1, 2,\n    3,]"), "{out}");
}

#[test]
fn appending_to_an_empty_container_replaces_its_inside() {
    let text = "{\n  \"hooks\": { /* none yet */ }\n}";
    let hooks = parse(text).unwrap().get("hooks").unwrap().value.clone();
    let out = append(text, &hooks, Some("SessionStart"), &json!([]));
    assert_eq!(out, "{\n  \"hooks\": {\n    \"SessionStart\": []\n  }\n}");
    let out = append("[]", &parse("[]").unwrap(), None, &json!("x"));
    assert_eq!(out, "[\n  \"x\"\n]");
}

#[test]
fn removing_takes_the_separating_comma_along() {
    let text = "[1, 2, 3]";
    let list = parse(text).unwrap();
    assert_eq!(remove(text, &list, 0), "[2, 3]");
    assert_eq!(remove(text, &list, 1), "[1, 3]");
    assert_eq!(remove(text, &list, 2), "[1, 2]");
    assert_eq!(remove(text, &list, 3), text);
    assert_eq!(remove("[ 1 ]", &parse("[ 1 ]").unwrap(), 0), "[]");
    let object = r#"{"a": 1, "b": 2}"#;
    let root = parse(object).unwrap();
    assert_eq!(remove(object, &root, 1), r#"{"a": 1}"#);
    assert_eq!(remove(object, &root, 0), r#"{"b": 2}"#);
    assert_eq!(remove("1", &parse("1").unwrap(), 0), "1");
    assert_eq!(replace("abcd", 1..3, "X"), "aXd");
}

#[test]
fn indentation_is_the_lines_own() {
    assert_eq!(indent_at("a\n    b", 6), "    ");
    assert_eq!(indent_at("\t\tx", 2), "\t\t");
    assert_eq!(indent_at("x", 0), "");
    assert_eq!(
        indented(&json!({"a": [1]}), "  "),
        "{\n    \"a\": [\n      1\n    ]\n  }"
    );
}
