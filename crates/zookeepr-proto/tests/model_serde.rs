//! Icon and colour choices in their `workspace.json` forms (D31, R4; M2.P8): AC-PROJ-15, AC-PROJ-16.

use serde_json::json;
use zookeepr_proto::model::{Choice, EnvPath, Group, Icon, SWATCHES, parse_color, parse_icon};

#[test]
fn color_swatch_and_hex_rules() {
    assert_eq!(
        SWATCHES,
        ["clay", "sand", "olive", "sage", "teal", "slate", "iris", "rose"]
    );
    for swatch in SWATCHES {
        let Ok(Choice::Set(stored)) = parse_color(swatch) else {
            panic!("{swatch} is a swatch");
        };
        let group = Group {
            name: "G".into(),
            icon: None,
            color: Some(stored),
        };
        assert_eq!(
            serde_json::to_value(&group).unwrap(),
            json!({"name": "G", "color": swatch})
        );
    }
    assert_eq!(parse_color("#A1B2C3"), Ok(Choice::Set("#a1b2c3".to_owned())));
    assert_eq!(parse_color("none"), Ok(Choice::Clear));
    for bad in ["#abc", "red", "#12345g", "a1b2c3"] {
        assert!(parse_color(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn icon_syntax_validation() {
    let stored = |raw: &str| match parse_icon(raw) {
        Ok(Choice::Set(icon)) => serde_json::to_value(icon).unwrap(),
        other => panic!("{raw}: {other:?}"),
    };
    assert_eq!(stored("md-owl"), json!({"nf": "md-owl"}));
    assert_eq!(stored("cod-squirrel"), json!({"nf": "cod-squirrel"}));
    assert_eq!(stored("u+f03d2"), json!({"nf": "U+F03D2"}));
    assert_eq!(stored("img/zebra.svg"), json!({"image": "img/zebra.svg"}));
    assert_eq!(
        parse_icon("/i/zebra.png"),
        Ok(Choice::Set(Icon::Image(EnvPath("/i/zebra.png".into()))))
    );
    assert_eq!(parse_icon("none"), Ok(Choice::Clear));
    for bad in [
        "U+110000",
        "U+D800",
        "U+ZZZZ",
        "U+12",
        "md owl",
        "MD-OWL",
        "-owl",
        "zebra.gif",
    ] {
        assert!(parse_icon(bad).is_err(), "{bad:?}");
    }
}
