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
fn an_appended_entry_leaves_the_last_ones_line_as_it_was() {
    for (text, with) in [
        ("[\n  1 // one\n]", "[\n  1, // one\n  2\n]"),
        ("[\n  1, // one\n]", "[\n  1, // one\n  2,\n]"),
        ("[\n  1, /* a */ /* b */\n]", "[\n  1, /* a */ /* b */\n  2,\n]"),
        ("[\r\n  1, // one\r\n]", "[\r\n  1, // one\r\n  2,\r\n]"),
        ("[\r\n  1,\r\n]", "[\r\n  1,\r\n  2,\r\n]"),
        ("[1 /* a */]", "[1,\n  2 /* a */]"),
        ("[1 /* a\n */]", "[1,\n  2 /* a\n */]"),
        ("[1,]", "[1,\n  2,]"),
    ] {
        let out = append(text, &parse(text).unwrap(), None, &json!(2));
        assert_eq!(out, with);
        assert_eq!(remove(&out, &parse(&out).unwrap(), 1), text, "{with:?}");
    }
}

#[test]
fn appending_to_an_empty_container_keeps_its_comments() {
    let text = "{\n  \"hooks\": { /* none yet */ }\n}";
    let hooks = parse(text).unwrap().get("hooks").unwrap().value.clone();
    let out = append(text, &hooks, Some("SessionStart"), &json!([]));
    assert_eq!(
        out,
        "{\n  \"hooks\": { /* none yet */\n    \"SessionStart\": []\n  }\n}"
    );
    let text = "{\n  // later\n}\n";
    let out = append(text, &parse(text).unwrap(), Some("a"), &json!(1));
    assert_eq!(out, "{\n  // later\n  \"a\": 1\n}\n");
    assert_eq!(
        append("[ ]", &parse("[ ]").unwrap(), None, &json!("x")),
        "[\n  \"x\"\n]"
    );
}

#[test]
fn removing_keeps_the_comments_around_the_entry() {
    let only = "{\n  // later\n  \"a\": 1\n}\n";
    assert_eq!(remove(only, &parse(only).unwrap(), 0), "{\n  // later\n}\n");
    let last = "[\n  1,\n  // two\n  2\n]";
    assert_eq!(remove(last, &parse(last).unwrap(), 1), "[\n  1\n  // two\n]");
    let first = "[\n  1, // one\n  2\n]";
    assert_eq!(remove(first, &parse(first).unwrap(), 0), "[\n  // one\n  2\n]");
    let commented = "[1 /* c */, 2]";
    assert_eq!(remove(commented, &parse(commented).unwrap(), 0), "[/* c */ 2]");
    let inline = "{ // c\n \"a\": 1}";
    let out = remove(inline, &parse(inline).unwrap(), 0);
    assert_eq!(out, "{ // c\n }");
    assert!(parse(&out).is_ok());
    let shared = "[ /* c */ 1\n]";
    assert_eq!(remove(shared, &parse(shared).unwrap(), 0), "[ /* c */ \n]");
    let trailing = "[1, 2,]";
    assert_eq!(remove(trailing, &parse(trailing).unwrap(), 1), "[1, ]");
    assert_eq!(remove("[ 1, ]", &parse("[ 1, ]").unwrap(), 0), "[]");
    let noted = "[1,\n  2, /* c */]";
    assert_eq!(remove(noted, &parse(noted).unwrap(), 1), "[1,\n  /* c */]");
    let crlf = "[\r\n  // c\r\n  1\r\n]";
    assert_eq!(remove(crlf, &parse(crlf).unwrap(), 0), "[\r\n  // c\r\n]");
}

#[test]
fn a_container_holds_only_an_entry_without_comments_or_company() {
    let holds = |text: &str, index| holds_only(text, &parse(text).unwrap(), index);
    assert!(holds("[ 1, ]", 0));
    assert!(holds("{\"a\": 1}", 0));
    assert!(!holds("[1, 2]", 0));
    assert!(!holds("[1]", 1));
    assert!(!holds("[/* c */ 1]", 0));
    assert!(!holds("[1 // c\n]", 0));
    assert!(!holds("1", 0));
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
