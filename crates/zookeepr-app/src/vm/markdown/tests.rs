use super::*;

mod strange;

fn page(text: &str) -> Page {
    read(text, &|| false).expect("read")
}

/// A block in a line: what it stands in, its marker and kind, its text with its looks and links around it.
fn told(page: &Page, block: &Block) -> String {
    let mut out = String::new();
    for frame in &*block.within {
        out.push_str(match frame {
            Frame::Quote(..) => "> ",
            Frame::Item(_) => "  ",
        });
    }
    match block.marker {
        Some(Marker::Bullet(deep)) => out.push_str(&format!("-{deep} ")),
        Some(Marker::Number(number)) => out.push_str(&format!("{number}. ")),
        Some(Marker::Task(done)) => out.push_str(if done { "[x] " } else { "[ ] " }),
        None => {}
    }
    match block.kind {
        Kind::Text => {}
        Kind::Heading(level) => out.push_str(&format!("h{level} ")),
        Kind::Alert(alert) => out.push_str(&format!("{alert:?}: ")),
        Kind::Code { from, last, .. } => out.push_str(&format!("code@{from}{} ", if last { "." } else { "" })),
        Kind::Meta { .. } => out.push_str("meta "),
        Kind::Row { head, last, .. } => {
            out.push_str(if head { "head " } else { "row " });
            out.push_str(if last { "last " } else { "" });
        }
        Kind::Rule => out.push_str("rule"),
        Kind::Notes => out.push_str("notes"),
    }
    match block.align {
        Align::Left => {}
        Align::Center => out.push_str("(center) "),
        Align::Right => out.push_str("(right) "),
    }
    let mut marks: Vec<(u32, u8, String)> = Vec::new();
    for span in &block.spans {
        let Style {
            bold,
            italic,
            strike,
            code,
            key,
        } = span.style;
        let looks = [(bold, "b"), (italic, "i"), (strike, "s"), (code, "c"), (key, "k")];
        let looks: String = looks.iter().filter(|(on, _)| *on).map(|(_, look)| *look).collect();
        let link = span
            .link
            .map(|link| format!("→{}", page.links[link as usize]))
            .unwrap_or_default();
        marks.push((span.range.start, 2, format!("<{looks}{link}:")));
        marks.push((span.range.end, 0, ">".into()));
    }
    for (at, picture) in &block.pictures {
        let link = picture
            .link
            .map(|link| format!("→{}", page.links[link as usize]))
            .unwrap_or_default();
        marks.push((*at, 1, format!("![{}]({}{link})", picture.alt, picture.src)));
    }
    marks.sort();
    let mut from = 0;
    for (at, _, mark) in marks {
        out.push_str(&block.text[from..at as usize]);
        out.push_str(&mark);
        from = at as usize;
    }
    out.push_str(&block.text[from..]);
    out.replace('\n', "⏎").replace('\t', "|").replace(flow::PAD, "")
}

fn blocks(text: &str) -> Vec<String> {
    let page = page(text);
    page.blocks.iter().map(|block| told(&page, block)).collect()
}

#[test]
fn text_has_its_looks_and_links() {
    for (text, want) in [
        ("a **b *c* d** ~~e~~ `f  g`", "a <b:b ><bi:c><b: d> <s:e> <c:f  g>"),
        ("one\ntwo  \nthree\\\nfour", "one two⏎three⏎four"),
        ("[a](b.md) [c][d]\n\n[d]: http://e", "<→b.md:a> <→http://e:c>"),
        ("[**a** b](c)", "<b→c:a><→c: b>"),
        (
            "see https://a.example/x_(y)_z, or (http://b.c/d).",
            "see <→https://a.example/x_(y)_z:https://a.example/x_(y)_z>, or (<→http://b.c/d:http://b.c/d>).",
        ),
        ("xhttp://a.b http:// `http://c.d`", "xhttp://a.b http:// <c:http://c.d>"),
        ("a&nbsp;b &amp; \u{202e}c", "a b & \u{fffd}c"),
    ] {
        assert_eq!(blocks(text), [want], "{text}");
    }
}

#[test]
fn what_stands_in_what_goes_along_with_each_block() {
    let text = "# A\n\n- one\n- two\n  1. x\n  2. y\n\n     z\n- [x] done\n- [ ] not\n-\n\n> q\n>\n> - r\n\n> [!WARNING]\n> hot\n\n---\n";
    let want = [
        "h1 A",
        "  -0 one",
        "  -0 two",
        "    1. x",
        "    2. y",
        "    z",
        "  [x] done",
        "  [ ] not",
        "  -0 ",
        "> q",
        "> r",
        "> Warning: Warning",
        "> hot",
        "rule",
    ];
    let mut got = blocks(text);
    got[10] = got[10].replace("  -0 ", "");
    assert_eq!(got, want);
    let page = page("- a\n- b\n\n1. c\n\n2. d\n");
    let tight: Vec<bool> = page.blocks.iter().map(|block| block.tight).collect();
    assert_eq!(tight, [true, true, false, false]);
}

/// Long code and long text are several blocks, so that no one of them takes long.
#[test]
fn a_long_block_is_cut_into_pieces_that_give_the_whole() {
    let code: String = (0..60).map(|line| format!("line {line}\n")).collect();
    let page = page(&format!("text\n\n```rust,ignore\n{code}```\n"));
    let of: Vec<_> = page.blocks[1..]
        .iter()
        .map(|block| (block.kind, block.joined, block.line))
        .collect();
    let kind = |from, last| Kind::Code { code: 0, from, last };
    assert_eq!(
        of,
        [
            (kind(0, false), false, 3),
            (kind(24, false), true, 28),
            (kind(48, true), true, 52)
        ]
    );
    let whole: Vec<&str> = page.blocks[1..].iter().map(|block| &*block.text).collect();
    assert_eq!(whole.join("\n") + "\n", code);
    assert_eq!(
        page.codes,
        [Code {
            blocks: 1..4,
            language: "rust".into(),
            columns: 7
        }]
    );

    let words = "word **bold** ".repeat(2_000);
    let long = super::tests::page(&words);
    assert!(long.blocks.len() > 2 && long.blocks.iter().all(|block| block.text.len() <= PIECE_MAX));
    let joined: Vec<&str> = long.blocks.iter().map(|block| &*block.text).collect();
    assert_eq!(joined.join(" "), "word bold ".repeat(2_000).trim_end());
    for block in &long.blocks {
        for span in &block.spans {
            assert_eq!(&block.text[span.range.start as usize..span.range.end as usize], "bold");
        }
    }
    // Without a space to cut it at.
    let one = super::tests::page(&"é".repeat(PIECE_MAX));
    assert_eq!(
        one.blocks.iter().map(|block| block.text.len()).sum::<usize>(),
        2 * PIECE_MAX
    );
}

#[test]
fn code_has_the_colours_of_its_language_across_its_pieces() {
    let page = page(&format!(
        "```rust\n/*\n{}*/ let\n```\n\n```mermaid\ngraph TD\n```\n",
        "x\n".repeat(30)
    ));
    let inks = page.inks();
    assert_eq!(inks.len(), 2);
    assert_eq!(inks[0][20], [(0..1, Ink::Comment)]);
    assert_eq!(inks[0][31], [(0..2, Ink::Comment), (3..6, Ink::Keyword)]);
    assert!(inks[1].is_empty());
}

#[test]
fn a_table_knows_its_cells_and_which_of_them_are_wide() {
    let text = "| a | b |\n|:-:|--:|\n| 1 | two **words** |\n| longest | |\n\nafter";
    let page = page(text);
    let got: Vec<String> = page.blocks.iter().map(|block| told(&page, block)).collect();
    assert_eq!(got, ["head a|b", "row 1|two <b:words>", "row last longest|", "after"]);
    assert_eq!(page.blocks[1].cells, [0..1, 2..11]);
    assert_eq!(page.blocks[2].cells, [0..7, 8..8]);
    let columns = &page.tables[0].columns;
    assert_eq!((columns[0].align, columns[1].align), (Align::Center, Align::Right));
    assert!(columns[0].cells.contains(&(2, 0)) && columns[1].cells.contains(&(1, 1)));
    assert_eq!(page.blocks[2].line, 4);
}

#[test]
fn footnotes_stand_at_the_end_and_lead_back() {
    let text = "a[^x] b[^y]\n\n[^y]: why **b**\n[^x]: ex[^z]\n\n    more\n\n[^z]: zed\n\n# End";
    let page = page(text);
    let got: Vec<String> = page.blocks.iter().map(|block| told(&page, block)).collect();
    assert_eq!(
        got,
        [
            "a<→#fn-x:¹> b<→#fn-y:²>",
            "h1 End",
            "notes",
            "  1. ex<→#fn-z:³>",
            "  more <→#fnref-x:↩>",
            "  2. why <b:b> <→#fnref-y:↩>",
            "  3. zed <→#fnref-z:↩>",
        ]
    );
    assert_eq!(
        (page.anchor("fn-y"), page.anchor("fnref-x"), page.anchor("fnref-z")),
        (Some(5), Some(0), Some(3))
    );
}

#[test]
fn headings_have_the_names_github_gives_them() {
    let page =
        page("# Hello, World!\n\n## A `b_c` d\n\n# hello world\n\n<a name=\"old\"></a>\ntext\n\n### Größe 2.0 – x");
    for (name, at) in [
        ("hello-world", Some(0)),
        ("a-b_c-d", Some(1)),
        ("hello-world-1", Some(2)),
        ("old", Some(3)),
        ("größe-20--x", Some(4)),
        ("Hello-World", Some(0)),
        ("none", None),
    ] {
        assert_eq!(page.anchor(name), at, "{name}");
    }
}

#[test]
fn front_matter_is_told_apart() {
    assert_eq!(blocks("---\ntitle: x\n---\n\ntext"), ["meta title: x", "text"]);
    assert_eq!(blocks("text\n\n---\n"), ["text", "rule"]);
}

/// A picture of the web is a link and never asked for; one beside the file is a picture.
#[test]
fn only_a_picture_beside_the_file_is_one() {
    for (text, want) in [
        ("![a](b.png)", "![a](b.png)"),
        ("x ![a *b*](<../c d.svg>) y", "x ![a b](../c d.svg) y"),
        ("[![a](b.png)](c)", "![a](b.png→c)"),
        ("![a](https://e.x/b.png)", "<→https://e.x/b.png:a>"),
        ("![](//e.x/b.png?c=d)", "<→//e.x/b.png?c=d:b.png>"),
        ("[![CI](https://e.x/b.svg)](https://ci)", "<→https://ci:CI>"),
        ("![a](data:image/png;base64,AAAA)", "a"),
        ("![a](file:///etc/x.png)", "a"),
        ("![a](C:/x.png)", "a"),
        (
            "![d](d.png#gh-dark-mode-only)![l](l.png#gh-light-mode-only)",
            "![d](d.png)",
        ),
    ] {
        assert_eq!(blocks(text), [want], "{text}");
    }
}

#[test]
fn html_gives_its_text_and_pictures_and_no_tags() {
    for (text, want) in [
        (
            "<h1 align=\"center\">\n  <img src='logo.svg' width=\"120\"><br>\n  The &lt;Name&gt;\n</h1>",
            vec!["h1 (center) ![](logo.svg)⏎The <Name>"],
        ),
        (
            "<p align=center>\n<a href=\"x\">a</a> &middot;\n<a href=y>b</a>\n</p>\n\nleft",
            vec!["(center) <→x:a> · <→y:b>", "left"],
        ),
        (
            "<div align=\"right\">\n\n**md**\n\n</div>\n\nleft",
            vec!["(right) <b:md>", "left"],
        ),
        (
            "press <kbd>Ctrl</kbd>+<kbd>C</kbd>, H<sub>2</sub>O, x<sup>10</sup>, a<br/>b <b>c</b>",
            vec!["press <k:Ctrl>+<k:C>, H₂O, x¹⁰, a⏎b <b:c>"],
        ),
        (
            "<details>\n<summary>More</summary>\n\n- in\n\n</details>",
            vec!["<b:More>", "  -0 in"],
        ),
        ("a <!-- no --> b\n\n<!-- no\n\nnot either -->\n\nc", vec!["a  b", "c"]),
        (
            "<script>alert(1)</script>\n\n<style>p { }</style>\n\n<svg><text>x</text></svg>\n\nend",
            vec!["end"],
        ),
        (
            "<picture>\n<source media=\"(prefers-color-scheme: dark)\" srcset=\"dark.svg 2x\">\n<img alt=\"L\" src=\"light.svg\">\n</picture>",
            vec!["![L](dark.svg)"],
        ),
        (
            "<ul>\n<li>a</li>\n<li>b <i>c</i></li>\n</ul>\n\nz",
            vec!["  -0 a", "  -0 b <i:c>", "z"],
        ),
        (
            "<table><tr><th>h</th><td align=center><img src=a.png><br>b</td></tr>\n<tr><td>c</td></tr></table>",
            vec!["head h|![](a.png)⏎b", "row last c"],
        ),
        ("<pre>\na &lt; b\n  c\n</pre>", vec!["code@0. a < b⏎  c"]),
        ("<custom-tag onclick=\"x()\">t</custom-tag> 1 < 2", vec!["t 1 < 2"]),
        ("- <b>open\n- next", vec!["  -0 <b:open>", "  -0 next"]),
    ] {
        assert_eq!(blocks(text), want, "{text}");
    }
    let page = page("<img src=a.png width=\"50%\" height=\"20px\">");
    let (_, picture) = &page.blocks[0].pictures[0];
    assert_eq!(
        (picture.width, picture.height),
        (Some(Length::Percent(50)), Some(Length::Px(20)))
    );
}

/// GitHub reads each cell for itself where empty lines stand between them. What is in no cell stands before its row.
#[test]
fn the_cells_of_an_html_table_may_stand_apart() {
    let table = |inside: &str| format!("<table>\n<tr>\n{inside}\n</tr>\n</table>\n\nend");
    for (inside, want) in [
        ("<td>Before</td>\n\n<td>After</td>", vec!["row last Before|After"]),
        ("<th>Before</th>\n\n<th>After</th>", vec!["head last Before|After"]),
        (
            "<td>A long first cell</td>\n\n<td>After</td>",
            vec!["row last A long first cell|After"],
        ),
        ("<td>a</td>\n\n<td>After</td>", vec!["row last a|After"]),
        (
            "<td>\n\n**a** b\n\n</td>\n\n<td>\n\n`c`\n\n</td>",
            vec!["row last <b:a> b|<c:c>"],
        ),
        ("<td>a</td></p><td>b</td><div><td>c</td>", vec!["row last a|b|c"]),
        ("<td><img src=x.png></td>\n\n<td>b</td>", vec!["row last ![](x.png)|b"]),
        ("<td>a</td>no cell<td>b</td>", vec!["no cell", "row last a|b"]),
        (
            "<td>a</td><h2>no cell</h2><td>b</td>",
            vec!["h2 no cell", "row last a|b"],
        ),
        ("<td>a</td><td>b</td>no cell", vec!["no cell", "row last a|b"]),
        (
            "<td>a</td><img src=x.png><td>b</td>",
            vec!["![](x.png)", "row last a|b"],
        ),
        ("no cell<td>b</td>", vec!["no cell", "row last b"]),
        // Blanks between them, however they are written.
        ("<td>a</td> &nbsp; <td><p>Hello</p></td>", vec!["row last a|Hello"]),
        (
            "<td>a</td>&nbsp;&nbsp;<td><p>Second</p></td>",
            vec!["row last a|Second"],
        ),
        ("<td>a</td>\t<br>&nbsp;<td><p>b</p></td>&nbsp;", vec!["row last a|b"]),
        ("&nbsp;<td>\n\n<p>b</p></td>", vec!["row last b"]),
    ] {
        let want: Vec<&str> = want.into_iter().chain(["end"]).collect();
        assert_eq!(blocks(&table(inside)), want, "{inside}");
    }
}

/// Whatever stands between the cells of a table and around their text, each cell has its text whole.
#[test]
fn no_cell_of_a_strange_table_loses_a_letter() {
    // No raw tab: behind an empty line it makes code of what follows.
    let blanks = [
        "", " ", "\n", "&nbsp;", "\u{a0}", "&#9;", "<br>", "<b> </b>", "<!-- -->",
    ];
    let around = [
        ("", ""),
        ("<p>", "</p>"),
        ("\n\n", "\n\n"),
        ("<b>", "</b>"),
        ("<div><p>", "</p></div>"),
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 33) as usize % below
    };
    for _ in 0..20_000 {
        let mut text = "<table><tr>".to_owned();
        let cells: Vec<String> = (0..1 + next(4)).map(|n| format!("Cell{n} \u{e9}nd")).collect();
        for cell in &cells {
            (0..next(4)).for_each(|_| text.push_str(blanks[next(blanks.len())]));
            let (open, close) = around[next(around.len())];
            text.push_str(&format!("<td>{open}{cell}{close}</td>"));
        }
        (0..next(4)).for_each(|_| text.push_str(blanks[next(blanks.len())]));
        text.push_str("</tr></table>");
        let page = read(&text, &|| false).unwrap_or_else(|why| panic!("{text:?}: {why:?}"));
        let row = page.blocks.iter().find(|block| !block.cells.is_empty());
        let row = row.unwrap_or_else(|| panic!("{text:?}: no row"));
        let read = row
            .cells
            .iter()
            .map(|cell| row.text[cell.start as usize..cell.end as usize].trim());
        assert_eq!(read.collect::<Vec<_>>(), cells, "{text:?}");
    }
}

/// Whatever a file is made of, its page hangs together: each part of a block is in its text, one after the other.
#[test]
fn the_parts_of_a_strange_page_are_in_its_text() {
    for seed in 0..20_000 {
        let text = strange::page(seed);
        let Ok(page) = read(&text, &|| false) else { continue };
        for block in &page.blocks {
            let mut at = 0;
            let spans = block.spans.iter().map(|span| &span.range);
            for (parts, all) in [
                ("cells", block.cells.iter().collect::<Vec<_>>()),
                ("spans", spans.collect()),
            ] {
                for range in all {
                    let part = block.text.get(range.start as usize..range.end as usize);
                    assert!(part.is_some() && range.start >= at, "seed {seed}: {parts} of {block:?}");
                    at = range.end;
                }
                at = 0;
            }
            for (before, _) in &block.pictures {
                assert!(
                    block.text.is_char_boundary(*before as usize) && *before >= at,
                    "seed {seed}: {block:?}"
                );
                at = *before;
            }
            assert!(
                block
                    .spans
                    .iter()
                    .all(|span| span.link.is_none_or(|link| (link as usize) < page.links.len()))
            );
        }
    }
}

/// Visual Studio and Windows PowerShell begin a file with a mark.
#[test]
fn a_mark_at_the_start_is_none_of_the_text() {
    assert_eq!(blocks("\u{feff}# Title\n"), ["h1 Title"]);
    assert_eq!(blocks("\u{feff}---\na: b\n---\n"), ["meta a: b"]);
    let page = diagram("\u{feff}pie\n").expect("a page");
    assert_eq!(&*page.blocks[0].text, "pie");
}

/// Tags that are cut off, never closed or wrongly nested are read to the end, and no line is lost behind them.
#[test]
fn broken_html_loses_nothing_behind_it() {
    for text in [
        "<div",
        "<a href=\"x",
        "<img src=",
        "</",
        "<",
        "<!--",
        "<b a='",
        "<table><td>x\n\n# y",
        "<ul><li><ul>\n\n- a\n",
        "> <table><tr><td>a\n\nb",
        "- <ul><li>a\n\n  b\n\nc",
        "<td>a</td></table></ul></div>",
        "<é>",
        "<a é=1 b>x</a>",
        "&#0; &#xffffffff; &#x41; &bogus; &",
    ] {
        let _ = page(text);
        let after = format!("{text}\n\n\n```\nlast\n```\n");
        let page = page(&after);
        let last = page
            .blocks
            .last()
            .map(|block| block.text.to_string())
            .unwrap_or_default();
        let swallowed = text.contains("<!--") || text.contains('"') || text.contains('\'');
        assert!(last.contains("last") || swallowed, "{text}: {last}");
    }
}

/// What a stranger's file could be made of to stall or crash the app: it is shown in time or refused, and nothing here is
/// on the stack for each level of it.
#[test]
fn a_hostile_text_is_read_in_time_or_refused() {
    let cells = |rows: usize| {
        format!(
            "|{}\n|{}\n{}",
            "a|".repeat(100),
            "-|".repeat(100),
            format!("|{}\n", "a|".repeat(100)).repeat(rows)
        )
    };
    for (name, text, refused) in [
        ("quotes", ">".repeat(10_000), true),
        (
            "lists",
            (0..1_000).map(|deep| format!("{}- a\n", "  ".repeat(deep))).collect(),
            true,
        ),
        ("a million cells", cells(10_000), true),
        ("many cells", cells(900), false),
        ("wide", format!("|{}\n|{}\n", "a|".repeat(500), "-|".repeat(500)), true),
        (
            "rows filled up",
            format!(
                "|{}\n|{}\n{}",
                "a|".repeat(120),
                "-|".repeat(120),
                "|a\n".repeat(100_000)
            ),
            true,
        ),
        ("brackets", "[".repeat(200_000), false),
        ("links", "[a](".repeat(50_000), false),
        ("pictures", "![](a)".repeat(50_000), true),
        ("stars", "*a **b ".repeat(50_000), false),
        (
            "ticks",
            (1..600).map(|n| format!("{} a ", "`".repeat(n))).collect(),
            false,
        ),
        ("divs", "<div>".repeat(50_000), true),
        ("uls", "<ul>".repeat(50_000), true),
        ("tags", "<a href='".repeat(50_000), false),
        ("comments", "<!-".repeat(100_000), false),
        ("addresses", "http://a) ".repeat(50_000), false),
        ("parentheses", format!("http://a{}", ")".repeat(500_000)), false),
        ("one heading again and again", "# a\n".repeat(50_000), false),
        (
            "notes",
            (0..20_000).map(|n| format!("[^{n}]\n\n[^{n}]: a\n\n")).collect(),
            false,
        ),
        ("rules", "---\n\n".repeat(250_000), true),
        ("ampersands", format!("<p>{}</p>", "&".repeat(1_500_000)), false),
        (
            "cells of one row",
            format!("<table><tr>{}", "<td>a".repeat(200_000)),
            true,
        ),
    ] {
        let started = std::time::Instant::now();
        let read = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || read(&text, &|| false).map(|page| page.blocks.len()))
            .expect("a thread")
            .join()
            .expect("no panic");
        assert_eq!(read.is_err(), refused, "{name}: {read:?}");
        assert!(started.elapsed().as_secs() < 5, "{name}: {:?}", started.elapsed());
    }
}

#[test]
fn a_text_that_takes_too_long_is_given_up() {
    assert!(read(&"a\n\n".repeat(20_000), &|| true).is_err());
    assert!(read("a", &|| true).is_ok(), "a short one is never late");
}
