//! Pure display-name rules: validation and per-environment uniqueness.

use zookeepr_proto::model::is_none_word;

/// A trimmed, non-empty name without control characters.
pub fn validate_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("name is empty".to_owned());
    }
    if name.chars().any(char::is_control) {
        return Err("name contains control characters".to_owned());
    }
    Ok(name.to_owned())
}

/// An alias (R3): empty clears it (`None`); otherwise a valid name.
pub fn validate_alias(raw: &str) -> Result<Option<String>, String> {
    if raw.is_empty() {
        return Ok(None);
    }
    validate_name(raw).map(Some)
}

/// A group name: a valid name other than `none` in any case, which means "no group" (R2).
pub fn validate_group_name(raw: &str) -> Result<String, String> {
    let name = validate_name(raw)?;
    if is_none_word(&name) {
        return Err(format!("{name:?} is reserved: it means no group"));
    }
    Ok(name)
}

/// `base`, or `base-N` with `N` one more than the highest suffix in use (`base` counts as 1). Names are never
/// reused while a sibling with a higher suffix exists, so removing `app` leaves `app-2` and the next is `app-4`
/// after `app-3`.
pub fn unique_name<'a>(base: &str, existing: impl IntoIterator<Item = &'a str>) -> String {
    let highest = existing
        .into_iter()
        .filter_map(|name| {
            if name == base {
                return Some(1);
            }
            let n: u32 = name.strip_prefix(base)?.strip_prefix('-')?.parse().ok()?;
            (n >= 2).then_some(n)
        })
        .max();
    match highest {
        None => base.to_owned(),
        Some(n) => format!("{base}-{}", n.saturating_add(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_trims_and_rejects_blank_and_control() {
        assert_eq!(validate_name("  my app \t").as_deref(), Ok("my app"));
        for bad in ["", "   ", "a\nb", "a\u{7}b", "x\u{7f}"] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn rejects_blank_control_and_reserved_names() {
        assert_eq!(validate_alias(""), Ok(None));
        assert_eq!(validate_alias("  My app "), Ok(Some("My app".to_owned())));
        assert_eq!(validate_group_name(" Features "), Ok("Features".to_owned()));
        assert_eq!(validate_group_name("nones"), Ok("nones".to_owned()));
        for bad in ["   ", "a\nb", "a\u{7}b", "x\u{7f}"] {
            assert!(validate_alias(bad).is_err(), "{bad:?}");
            assert!(validate_group_name(bad).is_err(), "{bad:?}");
        }
        for bad in ["", "none", "None", " NONE "] {
            assert!(validate_group_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_group_name("none").unwrap_err().contains("reserved"));
    }

    #[test]
    fn suffixes_grow_and_are_not_reused() {
        assert_eq!(unique_name("app", []), "app");
        assert_eq!(unique_name("app", ["app"]), "app-2");
        assert_eq!(unique_name("app", ["app", "app-2"]), "app-3");
        assert_eq!(unique_name("app", ["app-2", "app-3"]), "app-4");
        assert_eq!(unique_name("app", ["app-2"]), "app-3");
    }

    #[test]
    fn unrelated_names_do_not_count() {
        assert_eq!(
            unique_name("app", ["apple", "app-x", "app-1", "app-", "other-9", "xapp"]),
            "app"
        );
        assert_eq!(unique_name("app", ["app-0", "app-1", "app"]), "app-2");
    }
}
