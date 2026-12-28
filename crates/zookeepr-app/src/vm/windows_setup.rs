//! What prepares a Windows PC as a server (DECISIONS "Windows PCs as servers"): one text for an administrator's PowerShell, which
//! the user takes to the other PC himself or runs on this one. Pure; `windows_setup.rs` reads the key and starts it.

use zookeepr_proto::base64;

/// The script (`assets/windows-ssh-setup.ps1`); [`text`] puts the key in.
const SCRIPT: &str = include_str!("../../assets/windows-ssh-setup.ps1");

/// The kinds of keys `ssh` makes, as their files start.
const KINDS: [&str; 7] = [
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ssh-ed25519@openssh.com",
    "sk-ecdsa-sha2-nistp256@openssh.com",
    "ssh-rsa",
];

/// The key in `file`, the text of a `.pub` file, without the comment behind it: that one may hold anything, and an
/// administrator runs what this goes into.
pub fn public_key(file: &str) -> Option<String> {
    let mut words = file.lines().next()?.split_whitespace();
    let (kind, key) = (words.next()?, words.next()?);
    // A key names its kind once more, behind four bytes with the length.
    let names_kind = |key: Vec<u8>| key.get(4..).is_some_and(|rest| rest.starts_with(kind.as_bytes()));
    let known = KINDS.contains(&kind) && base64::decode(key).is_some_and(names_kind);
    known.then(|| format!("{kind} {key}"))
}

/// The text to paste. `key`: a [`public_key`] that may sign in as an administrator there; without one the password is asked.
pub fn text(key: Option<&str>) -> String {
    SCRIPT.replace("{key}", key.unwrap_or_default())
}

/// The arguments with which PowerShell has Windows ask for administrator rights and, if the user agrees, runs `text` in a
/// window that stays until he has read it.
pub fn elevated(text: &str) -> [String; 4] {
    let encode = |text: &str| base64::encode(&text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    let start = format!(
        "Start-Process \"$PSHOME\\powershell.exe\" -Verb RunAs -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass',\
         '-EncodedCommand','{}'",
        encode(&format!(
            "try {{\n{text}}} catch {{ Write-Host $_ }}\nRead-Host 'Press Enter to close'"
        ))
    );
    ["-NoProfile", "-NonInteractive", "-EncodedCommand", &encode(&start)].map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::server_dialog::SETUP_TOLD;

    const BEGINS: &str = "# Lets your other computers connect";
    const KEY: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIJ5PZfkgkVhcSJtYqNmDGFYH5PbLNZvBrNkEmSdnmMCk";

    /// AC-SSH-101: nothing but a key gets into what an administrator runs.
    #[test]
    fn only_a_key_goes_into_the_text() {
        let want = format!("ssh-ed25519 {KEY}");
        for file in [
            format!("ssh-ed25519 {KEY} me@pc\r\n"),
            format!("ssh-ed25519 {KEY}"),
            format!("ssh-ed25519 {KEY} '; Remove-Item C:\\ -Recurse #\nmore"),
        ] {
            assert_eq!(public_key(&file).as_deref(), Some(want.as_str()), "{file}");
        }
        for file in [
            "",
            "ssh-ed25519",
            "ssh-ed25519 ';calc;'",
            "ssh-ed25519 AAAA",
            &format!("ssh-dss {KEY}"),
            &format!("ssh-rsa {KEY}"),
            &format!("';calc;' {KEY}"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\nabc",
        ] {
            assert_eq!(public_key(file), None, "{file}");
        }
        assert!(text(Some(&want)).contains(&format!("$key = '{want}'\n")));
        assert!(text(None).contains("$key = ''\n"));
        // What the user is told to look for before he runs it.
        assert!(text(None).starts_with(BEGINS));
        assert!(SETUP_TOLD[..2].iter().all(|told| told.contains(BEGINS)));
    }

    #[test]
    fn windows_asks_before_anything_runs() {
        let decode = |text: &str| {
            let units = base64::decode(text).expect("base64");
            let units: Vec<u16> = units
                .chunks(2)
                .map(|two| u16::from_le_bytes([two[0], two[1]]))
                .collect();
            String::from_utf16(&units).expect("UTF-16")
        };
        let args = elevated(&text(None));
        let start = decode(&args[3]);
        let inner = start
            .strip_prefix("Start-Process \"$PSHOME\\powershell.exe\" -Verb RunAs ")
            .expect("asks for the rights");
        let encoded = inner.rsplit('\'').nth(1).expect("the last argument");
        assert!(decode(encoded).contains(&text(None)));
        // `CreateProcess` takes 32767 characters.
        assert!(args.iter().map(String::len).sum::<usize>() < 30_000);
    }
}
