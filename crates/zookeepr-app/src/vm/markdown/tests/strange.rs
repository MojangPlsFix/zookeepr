//! Markdown that nobody would write, the same for the same seed: what a page has to bear. The UI suite has this file too.

/// Pieces of files, whole and broken, of which most say something about a table or a line.
const PIECES: [&str; 72] = [
    "<table>",
    "</table>",
    "<tr>",
    "</tr>",
    "<td>",
    "</td>",
    "<th>",
    "</th>",
    "<td align=right>",
    "<table><tr><td>",
    "</td><td>",
    "</td></p><td>",
    "</td><div><td>",
    "\n\n",
    "\n\n",
    "\n",
    "\n",
    " ",
    " ",
    "| a | b |\n|---|:-:|\n| c | `d` |\n",
    "| a |\n|--|\n| ![x](x.png) y |\n",
    "|",
    "Before",
    "After",
    "A long first cell",
    "one two three four five six seven",
    "word",
    "a",
    "\u{e9}t\u{e9}",
    "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd} ",
    "\u{627}\u{644}\u{639}\u{631}\u{628}\u{64a}\u{629} ",
    "\u{4e2d}\u{6587}\u{5b57}",
    "\u{1f468}\u{200d}\u{1f469}",
    "e\u{301}\u{302}",
    "\u{202e}",
    "\u{a0}",
    "\t",
    "`code`",
    "`a` `a` `a` ",
    "**",
    "*",
    "~~",
    "``",
    "```\n",
    "```rust\nlet a = 1;\n```\n",
    "    code\n",
    "- ",
    "1. ",
    "- [x] ",
    "> ",
    "> [!NOTE]\n",
    "# ",
    "### ",
    "---\n",
    "[a](b.md)",
    "[a](",
    "https://a.example/b ",
    "![x](x.png)",
    "<img src=x.png width=50%>",
    "<b>",
    "</b>",
    "<a href=x>",
    "</a>",
    "<kbd>",
    "</kbd>",
    "<br>",
    "<sup>2</sup>",
    "<pre>",
    "</pre>",
    "<ul><li>",
    "</ul>",
    "[^1]\n\n[^1]: note\n",
];

/// The file of `seed`.
pub fn page(seed: u64) -> String {
    // Never 0, which would stay 0.
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 33) as usize % below
    };
    let pieces = 3 + next(60);
    // Half of them are of tables alone, for the most.
    let some = if next(2) == 0 { 28 } else { PIECES.len() };
    let mut text = String::new();
    for _ in 0..pieces {
        let piece = PIECES[next(some)];
        let often = if next(24) == 0 { 40 } else { 1 };
        (0..often).for_each(|_| text.push_str(piece));
    }
    text
}
