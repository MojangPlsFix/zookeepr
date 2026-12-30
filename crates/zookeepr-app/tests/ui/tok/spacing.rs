//! AC-TOK-12, the style audit (unit, no rendering): every padding, margin and gap the chrome views set
//! (`src/ui/**`) is in `metrics.spacing` ∪ `metrics.spacing_exceptions`.
//!
//! GPUI keeps no inspectable style tree in a release build, so the audit reads the one place those values come
//! from: each `.p*/.m*/.gap*(px(…))` call and each rem shorthand (`.p_2()`) in the view code. Arguments resolve
//! through the `const NAME: f32 = …;` items of `src/ui` and `src/vm`; an argument that depends on a tree level (an
//! indent, one of `LEVELS`) is evaluated at every level up to `limits.tree_max_levels`. Any other name the audit
//! cannot resolve fails it.

use std::collections::BTreeMap;

use crate::harness::{Spec, case, repo_root};

/// GPUI's padding, margin and gap setters.
const METHODS: [&str; 17] = [
    "p", "px", "py", "pt", "pb", "pl", "pr", "m", "mx", "my", "mt", "mb", "ml", "mr", "gap", "gap_x", "gap_y",
];

/// The runtime values a spacing may depend on: tree levels.
const LEVELS: &[&str] = &["row.level"];
/// No spacing: how much wider something is laid out while a side pane is on its way, 0 at rest.
const ON_THE_WAY: &[&str] = &["hold"];

/// Every `const NAME: f32` by name, with the file that defines it.
type Consts = BTreeMap<String, Vec<(String, String)>>;

/// What one evaluation assumes: the tree level, and which definition of a name defined in several other files (the
/// audit tries every one).
#[derive(Clone, Copy)]
struct Assume {
    level: f32,
    definition: usize,
}

/// Every `.rs` file under `dir`.
fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display())) {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The text inside the parentheses that open at `open` (the index of `(`), and the index after the close.
fn balanced(text: &str, open: usize) -> Option<(&str, usize)> {
    enclosed(text, open, '(', ')')
}

/// The text between the `l` at `open` and its matching `r`, and the index after `r`.
fn enclosed(text: &str, open: usize, l: char, r: char) -> Option<(&str, usize)> {
    let mut depth = 0;
    for (i, c) in text[open..].char_indices() {
        match c {
            c if c == l => depth += 1,
            c if c == r => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[open + 1..open + i], open + i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_') && !s.starts_with(|c: char| c.is_ascii_digit())
}

/// The body of `fn name(…) … { body }` or the value of `let name = value;` in `file`.
fn definition(file: &str, name: &str) -> Option<String> {
    if let Some(at) = file.find(&format!("fn {name}(")) {
        let open = at + file[at..].find('{')?;
        return enclosed(file, open, '{', '}').map(|(body, _)| body.trim().to_owned());
    }
    let at = file.find(&format!("let {name} = "))? + format!("let {name} = ").len();
    let mut depth = 0;
    for (i, c) in file[at..].char_indices() {
        match c {
            '{' | '(' => depth += 1,
            '}' | ')' => depth -= 1,
            ';' if depth == 0 => return Some(file[at..at + i].trim().to_owned()),
            _ => {}
        }
    }
    None
}

/// The arithmetic expressions `expr` can stand for in `file`: the chrome at UI zoom 100 % (`zoom.scaled(x)` is
/// `x`), a `self.f()` or `let x` of the file replaced by its body or value, and every arm of an `if`.
fn candidates(expr: &str, file: &str, consts: &Consts) -> Vec<String> {
    let mut e = expr.trim().to_owned();
    while let Some(i) = e.find("zoom.scaled(") {
        let Some((inner, end)) = balanced(&e, i + "zoom.scaled".len()) else {
            break;
        };
        e = format!("{}{}{}", &e[..i], inner, &e[end..]);
    }
    if e.starts_with("if ") {
        let mut arms = Vec::new();
        let mut from = 0;
        while let Some(open) = e[from..].find('{').map(|i| from + i) {
            let Some((arm, end)) = enclosed(&e, open, '{', '}') else {
                break;
            };
            arms.extend(candidates(arm, file, consts));
            from = end;
        }
        return arms;
    }
    let name = e.strip_prefix("self.").and_then(|s| s.strip_suffix("()")).unwrap_or(&e);
    if is_ident(name)
        && !consts.contains_key(name)
        && let Some(body) = definition(file, name)
    {
        return candidates(&body, file, consts);
    }
    vec![e]
}

/// `const NAME: f32 = expr;` items, by name.
fn consts(files: &[(String, String)]) -> Consts {
    let mut out = Consts::new();
    for (file, text) in files {
        for line in text.lines() {
            let line = line
                .trim_start()
                .trim_start_matches("pub ")
                .trim_start_matches("pub(crate) ");
            let Some(rest) = line.strip_prefix("const ") else {
                continue;
            };
            let Some((name, rest)) = rest.split_once(':') else {
                continue;
            };
            let Some((ty, expr)) = rest.split_once('=') else {
                continue;
            };
            if ty.trim() == "f32" {
                out.entry(name.trim().to_owned())
                    .or_default()
                    .push((file.clone(), expr.trim().trim_end_matches(';').trim().to_owned()));
            }
        }
    }
    out
}

/// `expr` without the module paths of its names (`theme::X` is `X`).
fn unqualified(expr: &str) -> String {
    let mut out = String::new();
    let mut rest = expr;
    while let Some(at) = rest.find("::") {
        let head = rest[..at].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_');
        out.push_str(head);
        rest = &rest[at + 2..];
    }
    out + rest
}

/// Evaluates `expr` of `file` (numbers, consts, `+ - * /`, parentheses, `as f32`); a name of `LEVELS` is `var`.
fn eval(expr: &str, file: &str, consts: &Consts, assume: Assume) -> Result<f32, String> {
    let expr = unqualified(&expr.replace(" as f32", ""));
    let tokens: Vec<String> = {
        let mut tokens = Vec::new();
        let mut cur = String::new();
        for c in expr.chars() {
            if c.is_alphanumeric() || c == '_' || c == '.' {
                cur.push(c);
            } else {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
                if !c.is_whitespace() {
                    tokens.push(c.to_string());
                }
            }
        }
        if !cur.is_empty() {
            tokens.push(cur);
        }
        tokens
    };
    let mut pos = 0;
    let value = sum(&tokens, &mut pos, file, consts, assume)?;
    if pos != tokens.len() {
        return Err(format!("cannot read {expr:?}"));
    }
    Ok(value)
}

fn sum(t: &[String], pos: &mut usize, file: &str, c: &Consts, assume: Assume) -> Result<f32, String> {
    let mut value = product(t, pos, file, c, assume)?;
    while *pos < t.len() && (t[*pos] == "+" || t[*pos] == "-") {
        let plus = t[*pos] == "+";
        *pos += 1;
        let rhs = product(t, pos, file, c, assume)?;
        value = if plus { value + rhs } else { value - rhs };
    }
    Ok(value)
}

fn product(t: &[String], pos: &mut usize, file: &str, c: &Consts, assume: Assume) -> Result<f32, String> {
    let mut value = atom(t, pos, file, c, assume)?;
    while *pos < t.len() && (t[*pos] == "*" || t[*pos] == "/") {
        let times = t[*pos] == "*";
        *pos += 1;
        let rhs = atom(t, pos, file, c, assume)?;
        value = if times { value * rhs } else { value / rhs };
    }
    Ok(value)
}

fn atom(t: &[String], pos: &mut usize, file: &str, c: &Consts, assume: Assume) -> Result<f32, String> {
    let token = t.get(*pos).ok_or("unexpected end")?.clone();
    *pos += 1;
    match token.as_str() {
        "-" => Ok(-atom(t, pos, file, c, assume)?),
        "(" => {
            let value = sum(t, pos, file, c, assume)?;
            *pos += 1;
            Ok(value)
        }
        _ => {
            if let Ok(n) = token.trim_end_matches("_f32").parse::<f32>() {
                Ok(n)
            } else if let Some(defs) = c.get(&token) {
                // The file's own const, else one of the others of that name.
                let own = defs.iter().find(|(f, _)| f == file);
                let (at, expr) = own.unwrap_or_else(|| &defs[assume.definition.min(defs.len() - 1)]);
                eval(expr, at, c, assume)
            } else if LEVELS.contains(&token.as_str()) {
                Ok(assume.level)
            } else if ON_THE_WAY.contains(&token.as_str()) {
                Ok(0.0)
            } else {
                Err(format!("unresolved name {token:?}"))
            }
        }
    }
}

/// GPUI's rem shorthand (`p_2`, `gap_0p5`) in px at the default 16 px rem.
fn shorthand(suffix: &str) -> Option<f32> {
    let quarter_rems: f32 = suffix.replace('p', ".").parse().ok()?;
    Some(quarter_rems * 4.0)
}

#[test]
fn ac_tok_12_paddings_margins_and_gaps_are_spacing_tokens() {
    case(
        "ac_tok_12_paddings_margins_and_gaps_are_spacing_tokens",
        Some("AC-TOK-12"),
        "c3-main",
        "unit",
        || {
            let spec = Spec::get();
            let list = |key: &str| -> Vec<f32> {
                spec.raw["metrics"][key]
                    .as_array()
                    .unwrap_or_else(|| panic!("metrics.{key}"))
                    .iter()
                    .filter_map(|v| v.as_integer().map(|n| n as f32).or(v.as_float().map(|f| f as f32)))
                    .collect()
            };
            let mut allowed = list("spacing");
            allowed.extend(list("spacing_exceptions"));
            let levels = spec.raw["limits"]["tree_max_levels"]
                .as_integer()
                .expect("tree_max_levels") as usize;
            let mut paths = Vec::new();
            for dir in ["ui", "vm"] {
                sources(&repo_root().join("crates/zookeepr-app/src").join(dir), &mut paths);
            }
            paths.sort();
            let files: Vec<(String, String)> = paths
                .iter()
                .map(|p| {
                    let rel = p.strip_prefix(repo_root()).unwrap_or(p).display().to_string();
                    (
                        rel,
                        std::fs::read_to_string(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display())),
                    )
                })
                .collect();
            let consts = consts(&files);
            let definitions = consts.values().map(Vec::len).max().unwrap_or(1);
            let (mut seen, mut bad) = (0, Vec::new());
            for (file, text) in &files {
                for (at, _) in text.match_indices('.') {
                    let rest = &text[at + 1..];
                    let name_len = rest
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .unwrap_or(0);
                    let name = &rest[..name_len];
                    let open = at + 1 + name_len;
                    if !text[open..].starts_with('(') {
                        continue;
                    }
                    let line = text[..at].lines().count();
                    if let Some((method, suffix)) = METHODS
                        .iter()
                        .filter_map(|m| Some((*m, name.strip_prefix(m)?.strip_prefix('_')?)))
                        .find(|(_, s)| s.chars().next().is_some_and(|c| c.is_ascii_digit()))
                    {
                        seen += 1;
                        match shorthand(suffix) {
                            Some(v) if allowed.contains(&v) => {}
                            v => bad.push(format!("{file}:{line}: .{method}_{suffix}() = {v:?} px")),
                        }
                        continue;
                    }
                    if !METHODS.contains(&name) {
                        continue;
                    }
                    let Some((arg, _)) = balanced(text, open) else { continue };
                    let Some(inner) = arg.trim().strip_prefix("px(").and_then(|a| a.strip_suffix(')')) else {
                        continue;
                    };
                    seen += 1;
                    let values: Result<Vec<f32>, String> = candidates(inner, text, &consts)
                        .iter()
                        .flat_map(|e| (0..levels * definitions).map(move |i| (e.clone(), i)))
                        .map(|(e, i)| {
                            let assume = Assume {
                                level: (i % levels) as f32,
                                definition: i / levels,
                            };
                            eval(&e, file, &consts, assume)
                        })
                        .collect();
                    match values {
                        Ok(values) => {
                            for v in values {
                                if !allowed.contains(&v.abs()) {
                                    bad.push(format!("{file}:{line}: .{name}(px({inner})) = {v} px"));
                                }
                            }
                        }
                        Err(why) => bad.push(format!("{file}:{line}: .{name}(px({inner})): {why}")),
                    }
                }
            }
            assert!(seen > 20, "the audit found only {seen} spacing calls in src/ui");
            bad.dedup();
            assert!(
                bad.is_empty(),
                "spacings outside metrics.spacing ∪ spacing_exceptions {allowed:?}:\n{}",
                bad.join("\n")
            );
        },
    );
}
