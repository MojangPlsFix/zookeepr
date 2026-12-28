//! A server that runs Windows (`docs/spikes/g-win-server.md` section 5): how it is told from a Linux one before the
//! sign-in, and what goes there. Pure; `ssh_deploy.rs` moves the bytes, and `vm/ssh_deploy.rs` reads the answers, which
//! are the same as those of Linux.

use zookeepr_proto::base64;

use super::ssh_deploy::NOT_WHOLE;

/// What a server runs, as far as it decides what is sent there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum System {
    /// Anything but Windows: its `sh` says when it is no Linux.
    #[default]
    Posix,
    Windows,
}

/// The system of the server, when `line` of `ssh`'s stderr is the one that names its SSH program. `ssh` writes it (at
/// `LogLevel=DEBUG1`) before it signs in and before anything else of the server can be on its stderr.
pub fn system(line: &str) -> Option<System> {
    let (_, software) = line
        .strip_prefix("debug1: Remote protocol version ")?
        .split_once(", remote software version ")?;
    Some(if software.starts_with("OpenSSH_for_Windows") {
        System::Windows
    } else {
        System::Posix
    })
}

/// Whether `line` is one of those that `ssh` writes only because of `LogLevel=DEBUG1`: it says nothing about a failure.
pub fn is_debug(line: &str) -> bool {
    [
        "debug1: ",
        "Authenticated to ",
        "Transferred: sent ",
        "Bytes per second: sent ",
    ]
    .iter()
    .any(|start| line.starts_with(start))
}

/// The files of the program, with `/`, in the order they are sent: `zookeepr.exe` and what it needs beside it (`zookeepr`,
/// `ipc/launch/copy.rs`: `SIDECARS`).
pub const FILES: [&str; 4] = [
    "zookeepr.exe",
    "ghostty-vt.dll",
    "conpty/conpty.dll",
    "conpty/x64/OpenConsole.exe",
];

/// The script (`assets/ssh-connect.ps1`); [`script`] puts its settings in front.
pub const SCRIPT: &str = include_str!("../../assets/ssh-connect.ps1");

/// One of [`FILES`] that this app has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub name: &'static str,
    pub len: u64,
    pub sha256: String,
}

/// The settings of one run of the script; the names are those of [`super::ssh_deploy::Run`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run<'a> {
    pub id: &'a str,
    pub root: &'a str,
    pub key: &'a str,
    pub parts: &'a [Part],
    pub rank: u64,
    pub isolated: bool,
    pub known: bool,
    pub flags: &'a [&'a str],
}

/// What goes to the server first: the script with its settings in front.
pub fn script(run: &Run<'_>) -> String {
    // All words are letters, digits and `-+._/`, so single quotes are enough.
    let list = |words: Vec<String>| format!("@({})", words.join(", "));
    let files = run
        .parts
        .iter()
        // The comma keeps one file a list of its own.
        .map(|part| {
            format!(
                ",@('{}', {}, '{}')\n",
                part.name.replace('/', "\\"),
                part.len,
                part.sha256
            )
        })
        .collect::<String>();
    let flags = list(run.flags.iter().map(|flag| format!("'{flag}'")).collect());
    format!(
        "$id = '{}'\n$root = '{}'\n$key = '{}'\n$rank = [long]{}\n$isolated = {}\n$flags = {flags}\n$known = {}\n\
         $files = @(\n{files})\n{SCRIPT}",
        run.id,
        run.root,
        run.key,
        run.rank,
        u8::from(run.isolated),
        u8::from(run.known),
    )
}

/// The script that takes zookeepr off (`assets/ssh-remove.ps1`).
pub const REMOVE_SCRIPT: &str = include_str!("../../assets/ssh-remove.ps1");

/// What goes to the server to take zookeepr off it, as [`super::ssh_remove::script`] for Linux.
pub fn remove_script(id: &str, root: &str, isolated: bool) -> String {
    format!(
        "$id = '{id}'\n$root = '{root}'\n$isolated = {}\n{REMOVE_SCRIPT}",
        u8::from(isolated)
    )
}

/// The command `ssh` gives the default shell there, whichever that is: Windows PowerShell reads `script` from the connection
/// and runs it when it arrived whole. The encoded form has nothing in it that any shell reads differently.
pub fn command(script: &str) -> String {
    let len = script.len();
    // PowerShell's own stream hangs on the overlapped pipe that Windows' `sshd` gives it; an asynchronous `FileStream` on
    // the same handle does not. It holds nothing back: what follows the script is for the next reader.
    let starter = format!(
        "$ProgressPreference='SilentlyContinue'\n\
         $q=[Console]::OpenStandardInput()\n\
         $h=$q.GetType().GetField('_handle',[Reflection.BindingFlags]'NonPublic,Instance').GetValue($q)\n\
         $in=New-Object IO.FileStream($h,[IO.FileAccess]::Read,1,$true)\n\
         $b=New-Object byte[] {len};$o=0\n\
         while($o -lt {len}){{$r=$in.Read($b,$o,{len}-$o);if($r -le 0){{[Console]::Error.WriteLine('{NOT_WHOLE}');exit 1}};$o+=$r}}\n\
         iex([Text.Encoding]::UTF8.GetString($b))"
    );
    let units: Vec<u8> = starter.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!(
        "powershell -NoProfile -NonInteractive -InputFormat None -OutputFormat Text -ExecutionPolicy Bypass \
         -EncodedCommand {}",
        base64::encode(&units)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-SSH-92: the lines of OpenSSH 9.5 on Windows and 10.6 on Linux.
    #[test]
    fn the_first_words_of_a_server_say_whether_it_is_windows() {
        let line = |software: &str| format!("debug1: Remote protocol version 2.0, remote software version {software}");
        for windows in ["OpenSSH_for_Windows_9.5", "OpenSSH_for_Windows_7.7"] {
            assert_eq!(system(&line(windows)), Some(System::Windows));
        }
        for other in [
            "OpenSSH_9.6p1 Ubuntu-3ubuntu13.5",
            "dropbear_2022.83",
            "x OpenSSH_for_Windows",
        ] {
            assert_eq!(system(&line(other)), Some(System::Posix), "{other}");
        }
        for none in [
            "debug1: Local version string SSH-2.0-OpenSSH_for_Windows_9.5",
            "debug1: kex_exchange_identification: banner line 0: debug1: Remote protocol version 2.0, remote software version OpenSSH_for_Windows_9.5",
            "Welcome to OpenSSH_for_Windows",
            "",
        ] {
            assert_eq!(system(none), None, "{none}");
        }
    }

    /// A test installation is removed as one, and the user's never.
    #[test]
    fn the_removal_knows_which_installation_goes() {
        for (isolated, said) in [(true, "$isolated = 1\n"), (false, "$isolated = 0\n")] {
            let script = remove_script("a1", ".zk/x", isolated);
            let settings = script.strip_suffix(REMOVE_SCRIPT).expect("the script itself");
            assert_eq!(settings, format!("$id = 'a1'\n$root = '.zk/x'\n{said}"));
        }
    }

    #[test]
    fn what_ssh_says_of_a_failure_is_no_debug_line() {
        for debug in [
            "debug1: Exit status 1",
            "Authenticated to box ([192.0.2.1]:22) using \"publickey\".",
            "Transferred: sent 3036, received 3224 bytes, in 0.1 seconds",
            "Bytes per second: sent 30360.0, received 32240.0",
        ] {
            assert!(is_debug(debug), "{debug}");
        }
        for said in [
            "ssh: connect to host box port 22: Connection refused",
            "dev@box: Permission denied (publickey).",
            "Warning: Permanently added 'box' (ED25519) to the list of known hosts.",
            "",
        ] {
            assert!(!is_debug(said), "{said}");
        }
    }

    #[test]
    fn the_settings_stand_in_front_of_the_script() {
        let part = |name, len| Part {
            name,
            len,
            sha256: "ab".repeat(32),
        };
        let mut run = Run {
            id: "n1",
            root: ".zookeepr-home/01234567",
            key: "0.1.0-af6482d3",
            parts: &[part(FILES[0], 11), part(FILES[3], 7)],
            rank: 9,
            isolated: true,
            known: false,
            flags: &["ZOOKEEPR_ALLOW_REAL_HOME", "ZOOKEEPR_ALLOW_NETWORK"],
        };
        let sha = "ab".repeat(32);
        let expected = format!(
            "$id = 'n1'\n$root = '.zookeepr-home/01234567'\n$key = '0.1.0-af6482d3'\n$rank = [long]9\n$isolated = 1\n\
             $flags = @('ZOOKEEPR_ALLOW_REAL_HOME', 'ZOOKEEPR_ALLOW_NETWORK')\n$known = 0\n$files = @(\n\
             ,@('zookeepr.exe', 11, '{sha}')\n,@('conpty\\x64\\OpenConsole.exe', 7, '{sha}')\n)\n"
        );
        assert_eq!(script(&run).strip_suffix(SCRIPT), Some(expected.as_str()));
        (run.isolated, run.known, run.flags) = (false, true, &[]);
        let text = script(&run);
        assert!(text.contains("$isolated = 0\n$flags = @()\n$known = 1\n"), "{text}");
    }

    #[test]
    fn the_command_has_nothing_to_quote_and_fits_every_shell() {
        let command = command(&"é".repeat(5000));
        let (options, encoded) = command.rsplit_once(' ').expect("the encoded part");
        assert!(
            options.bytes().all(|b| b.is_ascii_alphanumeric() || b" -".contains(&b)),
            "{options}"
        );
        let units = base64::decode(encoded).expect("base64");
        let starter: Vec<u16> = units
            .chunks(2)
            .map(|two| u16::from_le_bytes([two[0], two[1]]))
            .collect();
        let starter = String::from_utf16(&starter).expect("UTF-16");
        assert!(starter.contains("byte[] 10000;"), "bytes, not letters: {starter}");
        // `cmd` takes no more than 8191 characters.
        assert!(command.len() < 4096, "{}", command.len());
    }
}
