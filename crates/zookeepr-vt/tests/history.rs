//! Compressing the history of a quiet terminal (`Terminal::compress_step`): memory goes down, and reading gives back
//! exactly what was there.

use zookeepr_vt::{Hooks, Terminal};

fn compress(terminal: &mut Terminal) {
    while terminal.compress_step().unwrap() {}
}

#[test]
fn compressed_history_takes_a_fraction_and_reads_back_as_it_was() {
    let mut terminal = Terminal::new(120, 40, Hooks::default()).unwrap();
    // AC-VT-33
    for line in 0..5_000 {
        terminal.write(
            format!(
                "\x1b[3{}mline {line}\x1b[0m of a build log, with a path /src/{line}.rs\r\n",
                line % 7
            )
            .as_bytes(),
        );
    }
    let full = terminal.memory_usage().unwrap().resident_bytes;
    let painted = terminal.repaint_final(100_000).unwrap().bytes;

    compress(&mut terminal);
    let small = terminal.memory_usage().unwrap().resident_bytes;
    assert!(small * 3 < full, "{full} -> {small}");

    assert!(
        terminal.repaint_final(100_000).unwrap().bytes == painted,
        "reading gives back what was there"
    );
    // What reading restored is compressed again, so a tab that was only looked at goes back to being small.
    compress(&mut terminal);
    assert!(terminal.memory_usage().unwrap().resident_bytes * 3 < full);
}
