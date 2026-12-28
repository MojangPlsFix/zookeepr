//! Random keys of the user's, then a message: it goes in alone, or it waits. What the shell or the recorded composer
//! really holds is the truth. A failing run's message has the seed that repeats it (`ZOOKEEPR_TEST_SEED`).

use zookeepr_testkit::composer::{Case, Recording};

/// See the module's doc.
pub struct Random(u64);

impl Random {
    /// The generator of test `name`, and what to say of it when that fails.
    pub fn of(name: &str) -> (Random, String) {
        let seed = zookeepr_testkit::seed(&format!("user_line {name}"));
        (Random(seed.max(1)), format!("{name}, ZOOKEEPR_TEST_SEED={seed}"))
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    pub fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[usize::try_from(self.below(of.len() as u64)).unwrap()]
    }
}

/// Recorded cases strung together: each up to any of its steps, and the next one where nothing is left of it.
pub fn walk(recorded: &Recording, random: &mut Random) -> Case {
    let mut walk = Case {
        name: String::new(),
        ..random.one(&recorded.cases).clone()
    };
    let mut case = std::mem::take(&mut walk.steps);
    loop {
        case.truncate(1 + usize::try_from(random.below(case.len() as u64)).unwrap());
        let keys: Vec<&str> = case.iter().map(|(keys, _)| keys.as_str()).collect();
        walk.name += &format!("{keys:.12?} ");
        let empty = recorded.empty.contains(&case[case.len() - 1].1);
        walk.steps.append(&mut case);
        if !empty || random.below(3) == 0 {
            walk.text = !empty;
            return walk;
        }
        case = random.one(&recorded.cases).steps.clone();
    }
}

#[cfg(target_os = "linux")]
mod shells {
    use std::fs;
    use std::path::PathBuf;
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::json;
    use zookeepr_testkit::{PATIENCE, TestApp, wait_for};

    use super::Random;
    use crate::rig::*;
    use crate::table::old_fish;
    use crate::unix::*;

    /// Commands that only say what they were given, and a key (Ctrl+T) that writes the line down: once that was read, so was
    /// all before it.
    const BASH: &str = r#"PS1='$ '; PS2='more '; said() { echo "said:$*"; }; nap() { sleep 0.1; }; command_not_found_handle() { :; }
bind -x '"\C-t": printf "%s\0" "$READLINE_LINE" >~/line'"#;
    const ZSH: &str = r#"PS1='$ '; PS2='more '; said() { echo "said:$*" }; nap() { sleep 0.1 }; command_not_found_handler() { : }
write_line() { print -rn -- "$PREBUFFER$BUFFER"$'\0' >~/line }; zle -N write_line; bindkey '^T' write_line"#;
    const FISH: &str = r#"function fish_prompt; echo -n '$ '; end; function fish_command_not_found; end
function said; echo "said:$argv"; end; function nap; sleep 0.1; end
function write_line; printf '%s\0' (commandline | string collect) >~/line; end; bind \ct write_line"#;

    const KEYS: &[&str] = &[
        "qq",
        "echo qq ",
        "qq漢字",
        "\x01",
        "\x05",
        "\x1b[D\x1b[D\x1b[D",
        "\x1b[C",
        "\x1b[A",
        "\x1b[B",
        "\x1bb",
        "\x1bd",
        "\x17",
        "\x15",
        "\x0b",
        "\x19",
        "\x7f\x7f\x7f",
        "\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f",
        // Only words that nothing completes: a list of commands would run one of them.
        "qq\t",
        "\x12qq\r",
        "\x12qq\x05",
        "\x12qq\x07",
        "\x07",
        "\x03",
        "\x0c",
        "\r",
        "'",
        "\\\r",
        "nap\r",
        // What comes next is typed ahead of the second one's start.
        "nap\rnap\r",
        "nap\rqq",
        "\x1b[200~qq pasted\x1b[201~",
        "\x1b[200~qq 1\nqq 2\x1b[201~",
        RESIZE,
    ];
    const PASTE: &str = "\x1b[200~";
    const RESIZE: &str = "(resize)";
    const ROUNDS: usize = 40;

    /// The user at a shell.
    struct His {
        inst: Rig,
        t: String,
        app: TestApp,
        stream: u32,
        sizes: u32,
    }

    impl His {
        fn press(&mut self, keys: &str, what: &str, random: &mut Random) {
            if keys.starts_with(PASTE) {
                // Where none edits yet, the terminal takes a Ctrl+W out of the paste's end mark, and bash waits for that.
                self.line(what);
            }
            if keys == RESIZE {
                self.sizes += 1;
                let cols = 40 + u16::try_from(random.below(90)).unwrap();
                self.app.resize(self.stream, self.sizes, cols, 30);
            } else {
                self.app.input(self.stream, keys.as_bytes());
            }
            // Now and then the shell has the time to answer.
            if random.below(3) == 0 {
                screen(&self.inst, &self.t);
            }
        }

        /// What stands in the line, once the shell has read every key.
        fn line(&mut self, what: &str) -> String {
            let file: PathBuf = self.inst.path("home/line");
            let _ = fs::remove_file(&file);
            let start = Instant::now();
            let mut pressed = 0;
            let line = wait_for(what, PATIENCE, || {
                // In its search bash only ends that, with an error.
                if start.elapsed().as_secs() >= pressed {
                    // Not one of his, which would begin a line anew.
                    ok(&self.inst, &["terminal", "send-key", &self.t, "ctrl+t"]);
                    pressed += 1;
                }
                Some(fs::read_to_string(&file).ok()?.strip_suffix('\0')?.to_owned())
            });
            // Bash says nothing of the rows above; the prompt there does.
            let shown = screen(&self.inst, &self.t);
            let last = shown.lines().rfind(|row| !row.trim().is_empty()).unwrap_or_default();
            let more = if last.starts_with("more") { "(more)" } else { "" };
            format!("{}{more}", line.trim())
        }
    }

    fn random_keys(name: &str, rc: &str) {
        let Some(shell) = shells().into_iter().find(|path| path.ends_with(name)) else {
            return zookeepr_testkit::skip_without("fish", "only it may be missing");
        };
        let (mut random, test) = Random::of(&format!("random keys in {name}"));
        let fish = name == "fish";
        // On an empty line fish lists folders for Alt+D, and behind a Ctrl+C then leaves text on the screen (4.9.3).
        let left_out = |keys: &str| fish && (keys == "\x1bd" || (keys == RESIZE && old_fish(&shell)));
        let keys: Vec<&str> = KEYS.iter().copied().filter(|keys| !left_out(keys)).collect();
        let inst = instance_with(&shell, rc);
        let t = new_terminal(&inst);
        let (app, stream) = user(&inst, &t);
        at_prompt(&inst, &t);
        let mut his = His {
            inst,
            t,
            app,
            stream,
            sizes: 0,
        };
        let (mut went, mut waited) = (0, 0);
        for round in 0..ROUNDS {
            let mut pressed: Vec<&str> = (0..=random.below(6)).map(|_| *random.one(&keys)).collect();
            if random.below(8) == 0 {
                // A paste into its search hangs bash.
                pressed.push("\x12qq");
            }
            let what = format!("{test}, round {round}, {pressed:?}");
            for keys in &pressed {
                his.press(keys, &what, &mut random);
            }
            let line = his.line(&what);
            leave_alone(&his.inst);
            let send = ["terminal", "send", &his.t.clone(), &format!("said {round}")];
            let before = screen(&his.inst, &his.t);
            let cli = his.inst.cli().args(send);
            let call = thread::spawn(move || cli.run().envelope.unwrap());
            // One that was let in is typed a moment later: no key may come between.
            let let_in = || {
                let tries = (0..40).take_while(|_| !call.is_finished());
                tries.for_each(|_| thread::sleep(Duration::from_millis(25)));
                call.is_finished()
            };
            if line.is_empty() {
                went += usize::from(let_in());
            }
            let start = Instant::now();
            while !call.is_finished() {
                let late = start.elapsed() > PATIENCE / 2;
                assert!(
                    !late,
                    "{what}, {line:?}: still held\n{before}\n---\n{}",
                    screen(&his.inst, &his.t)
                );
                waited += 1;
                while {
                    his.press("\x03", &what, &mut random);
                    !his.line(&what).is_empty()
                } {}
                if start.elapsed().as_secs() > 2 {
                    // fish (4.9.3) may leave text of an earlier line on the screen: a new prompt has none.
                    his.press("\r", &what, &mut random);
                    his.line(&what);
                }
                leave_alone(&his.inst);
                let_in();
            }
            let sent = call.join().unwrap();
            assert_eq!(sent["ok"], true, "{what}, {line:?}: {sent}\n{before}");
            // Alone in its line, it says just that.
            let said = format!("said:{round}");
            let alone = || {
                let shown = screen(&his.inst, &his.t);
                shown.lines().any(|row| row.trim_end() == said)
            };
            let start = Instant::now();
            while !alone() {
                let late = start.elapsed() > PATIENCE;
                assert!(!late, "{what}, {line:?}:\n{before}\n---\n{}", screen(&his.inst, &his.t));
            }
            at_prompt(&his.inst, &his.t);
        }
        assert!(went > 0 && waited > 0, "{test}: {went} went in, {waited} waited");
        his.app.ok("terminal.close", json!({"id": his.t, "force": true}));
    }

    #[test]
    fn random_keys_in_bash() {
        random_keys("bash", BASH);
    }

    #[test]
    fn random_keys_in_zsh() {
        random_keys("zsh", ZSH);
    }

    #[test]
    fn random_keys_in_fish() {
        random_keys("fish", FISH);
    }
}
