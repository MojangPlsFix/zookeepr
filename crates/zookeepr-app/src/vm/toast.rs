//! A toast's platform encodings (M3.U9; D28a): the Windows toast XML, the freedesktop body, the `file://` URI of
//! the Huddle image, and that image itself.
//!
//! The image is the M5.B5 asset `assets/icons/zookeepr-toast.png`, embedded: the hand-drawn 16 px Huddle grid
//! (`metrics.logo.tray_16`) at 10×, white on the app's `#000` with a margin, monochrome like the tray mark and
//! legible on light and dark notification surfaces alike. The release's `icons\zookeepr-toast.png` is the same
//! file and is preferred on Windows when present.

use std::collections::VecDeque;

use crate::vm::attention::{KEPT, Route, Toast};

/// The object path of the freedesktop notification service.
pub const FDO_PATH: &str = "/org/freedesktop/Notifications";
/// The action key a click on the notification body invokes.
pub const DEFAULT_ACTION: &str = "default";
/// The capability a server lists when it renders markup in the body.
pub const BODY_MARKUP: &str = "body-markup";

/// The Huddle toast image (`assets/icons/zookeepr-toast.png`, `ci/icons.py`): the hand-drawn 16 px grid at 10×,
/// white on `#000` with a margin, 256 px square.
pub const HUDDLE_PNG: &[u8] = include_bytes!("../../../../assets/icons/zookeepr-toast.png");

/// `text` with the five XML specials escaped, for element text and attribute values alike.
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// The `ToastGeneric` XML of `toast`: title, body, attribution, and on the `appLogoOverride` route the image at
/// `logo` (a `file://` URI).
pub fn toast_xml(toast: &Toast, logo: &str) -> String {
    let mut xml = String::from(r#"<toast><visual><binding template="ToastGeneric">"#);
    for text in [&toast.title, &toast.body] {
        xml.push_str(&format!("<text>{}</text>", xml_escape(text)));
    }
    if let Some(attribution) = &toast.attribution {
        xml.push_str(&format!(
            r#"<text placement="attribution">{}</text>"#,
            xml_escape(attribution)
        ));
    }
    if toast.route == Route::AppLogoOverride {
        xml.push_str(&format!(
            r#"<image placement="appLogoOverride" src="{}"/>"#,
            xml_escape(logo)
        ));
    }
    xml.push_str("</binding></visual>");
    if toast.silent {
        xml.push_str(r#"<audio silent="true"/>"#);
    }
    xml.push_str("</toast>");
    xml
}

/// `text` with `&`, `<` and `>` escaped: the body markup of freedesktop notifications, which a server that lists
/// [`BODY_MARKUP`] renders, so agent and terminal text shows literally and cannot add links or images.
fn markup_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// The freedesktop body: freedesktop notifications have no attribution line, so it follows the body on its own line.
/// `markup` (the server lists [`BODY_MARKUP`]) escapes both lines.
pub fn fdo_body(toast: &Toast, markup: bool) -> String {
    let line = |text: &str| if markup { markup_escape(text) } else { text.to_owned() };
    match &toast.attribution {
        Some(attribution) => format!("{}\n{}", line(&toast.body), line(attribution)),
        None => line(&toast.body),
    }
}

/// The last [`KEPT`] notifications a freedesktop server accepted, to resolve its `ActionInvoked` signals.
#[derive(Default)]
pub struct Sent {
    /// `(server's bus name, notification id, our toast id)`.
    kept: VecDeque<(String, u32, u64)>,
}

impl Sent {
    /// Notification `server_id` was accepted by the service owned by `owner` for toast `toast`.
    pub fn record(&mut self, owner: &str, server_id: u32, toast: u64) {
        if self.kept.len() == KEPT {
            self.kept.pop_front();
        }
        self.kept.push_back((owner.to_owned(), server_id, toast));
    }

    /// The notification toast `toast` became, `(server's bus name, notification id)`: forgotten with this, as nobody can
    /// click it once it is closed.
    pub fn take(&mut self, toast: u64) -> Option<(String, u32)> {
        let at = self.kept.iter().position(|&(_, _, of)| of == toast)?;
        self.kept.remove(at).map(|(owner, id, _)| (owner, id))
    }

    /// Every toast still kept, oldest first.
    pub fn toasts(&self) -> Vec<u64> {
        self.kept.iter().map(|&(_, _, toast)| toast).collect()
    }

    /// The toast a signal `ActionInvoked(server_id, action)` clicks: only a `default` action, sent by the service
    /// owner that accepted the notification, from the service's object path.
    pub fn click(&self, sender: Option<&str>, path: Option<&str>, server_id: u32, action: &str) -> Option<u64> {
        if action != DEFAULT_ACTION || path != Some(FDO_PATH) {
            return None;
        }
        self.kept
            .iter()
            .rev()
            .find(|(owner, id, _)| *id == server_id && Some(owner.as_str()) == sender)
            .map(|&(_, _, toast)| toast)
    }
}

/// The group of the toasts an instance with the state directory `state_dir` raises on Windows. All instances of a user share
/// one AppUserModelID, and one that starts clears only what it left itself.
pub fn group(state_dir: &str) -> String {
    let fnv = |hash: u32, byte: u8| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    format!("zk-{:08x}", state_dir.bytes().fold(0x811c_9dc5, fnv))
}

/// The `file://` URI of an absolute `path` (`/home/a/x.png`, `C:\Users\a b\x.png`): forward slashes, and every
/// byte other than an unreserved character, `/` or `:` percent-encoded.
pub fn file_uri(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut uri = String::from(if path.starts_with('/') { "file://" } else { "file:///" });
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::attention::Kind;

    fn toast(route: Route, attribution: Option<&str>) -> Toast {
        Toast {
            id: 1,
            kind: Kind::Blocked,
            env: "wsl:Ubuntu".into(),
            terminal: Some("t1".into()),
            title: "ui-mockups waits for you".into(),
            body: "Allow <edit> to \"docs/PLAN.md\" & 'more'?".into(),
            attribution: attribution.map(str::to_owned),
            route,
            silent: false,
            card: crate::vm::notices::tests::toast(1).card,
        }
    }

    #[test]
    fn toast_xml_escapes_and_follows_the_route() {
        let attribution = Some("Claude Code · zookeepr · WSL · Ubuntu");
        let logo = "file:///C:/zk/zookeepr-toast.png";
        assert_eq!(
            toast_xml(&toast(Route::AumidIconUri, attribution), logo),
            "<toast><visual><binding template=\"ToastGeneric\"><text>ui-mockups waits for you</text>\
             <text>Allow &lt;edit&gt; to &quot;docs/PLAN.md&quot; &amp; &apos;more&apos;?</text>\
             <text placement=\"attribution\">Claude Code · zookeepr · WSL · Ubuntu</text></binding></visual></toast>"
        );
        let xml = toast_xml(&toast(Route::AppLogoOverride, None), "file:///a&b.png");
        assert!(!xml.contains("attribution"), "{xml}");
        assert!(
            xml.ends_with(
                "<image placement=\"appLogoOverride\" src=\"file:///a&amp;b.png\"/></binding></visual></toast>"
            ),
            "{xml}"
        );
        assert!(!toast_xml(&toast(Route::FdoAppIcon, None), logo).contains("image"));
        let mut silent = toast(Route::AumidIconUri, None);
        assert!(!toast_xml(&silent, logo).contains("audio"));
        silent.silent = true;
        assert!(toast_xml(&silent, logo).ends_with("</visual><audio silent=\"true\"/></toast>"));
    }

    #[test]
    fn fdo_body_puts_the_attribution_on_its_own_line() {
        let with = toast(Route::FdoAppIcon, Some("Codex · zookeepr · Linux"));
        assert_eq!(
            fdo_body(&with, false),
            format!("{}\nCodex · zookeepr · Linux", with.body)
        );
        let without = toast(Route::FdoAppIcon, None);
        assert_eq!(fdo_body(&without, false), without.body);
    }

    /// A server with `body-markup` renders the body, so `& < >` of the body and of the attribution are escaped.
    #[test]
    fn fdo_body_escapes_markup_for_markup_servers() {
        let mut t = toast(Route::FdoAppIcon, Some("a<b & c>d"));
        t.body = "<a href=\"x\">&amp;</a> <img src=y>".into();
        assert_eq!(
            fdo_body(&t, true),
            "&lt;a href=\"x\"&gt;&amp;amp;&lt;/a&gt; &lt;img src=y&gt;\na&lt;b &amp; c&gt;d"
        );
        t.attribution = None;
        assert_eq!(
            fdo_body(&t, true),
            "&lt;a href=\"x\"&gt;&amp;amp;&lt;/a&gt; &lt;img src=y&gt;"
        );
        assert_eq!(fdo_body(&t, false), t.body);
    }

    #[test]
    fn clicks_resolve_only_from_the_accepting_owner_on_the_service_path() {
        let mut sent = Sent::default();
        sent.record(":1.5", 3, 70);
        sent.record(":1.9", 3, 71);
        let click = |sender, path, id, action| sent.click(sender, path, id, action);
        assert_eq!(click(Some(":1.5"), Some(FDO_PATH), 3, "default"), Some(70));
        assert_eq!(click(Some(":1.9"), Some(FDO_PATH), 3, "default"), Some(71));
        assert_eq!(click(Some(":1.5"), Some(FDO_PATH), 3, "other"), None);
        assert_eq!(click(Some(":1.5"), Some(FDO_PATH), 4, "default"), None);
        assert_eq!(click(Some(":1.7"), Some(FDO_PATH), 3, "default"), None, "another peer");
        assert_eq!(click(None, Some(FDO_PATH), 3, "default"), None, "no sender");
        assert_eq!(click(Some(":1.5"), Some("/other"), 3, "default"), None, "another path");
        assert_eq!(click(Some(":1.5"), None, 3, "default"), None, "no path");
        sent.record(":1.5", 3, 72);
        assert_eq!(
            sent.click(Some(":1.5"), Some(FDO_PATH), 3, "default"),
            Some(72),
            "a reused id is the newest"
        );
    }

    #[test]
    fn sent_keeps_the_last_kept_notifications() {
        let mut sent = Sent::default();
        for id in 0..=KEPT as u32 {
            sent.record(":1.1", id, u64::from(id) + 100);
        }
        assert_eq!(
            sent.click(Some(":1.1"), Some(FDO_PATH), 0, "default"),
            None,
            "the oldest is gone"
        );
        assert_eq!(sent.click(Some(":1.1"), Some(FDO_PATH), 1, "default"), Some(101));
        assert_eq!(
            sent.click(Some(":1.1"), Some(FDO_PATH), KEPT as u32, "default"),
            Some(KEPT as u64 + 100)
        );
    }

    /// A toast that is taken back leads to its own notification alone, once; those of the others stay.
    #[test]
    fn a_taken_toast_names_its_notification_once() {
        let mut sent = Sent::default();
        sent.record(":1.5", 3, 70);
        sent.record(":1.5", 4, 71);
        assert_eq!(sent.take(71), Some((":1.5".to_owned(), 4)));
        assert_eq!(sent.take(71), None);
        assert_eq!(sent.take(9), None);
        assert_eq!(sent.toasts(), [70]);
    }

    /// Two instances (an installed app and a dev build) clear only their own, and Windows takes the name (16 characters
    /// on its oldest builds).
    #[test]
    fn every_state_dir_has_a_group_of_its_own() {
        let installed = group(r"C:\Users\zk\AppData\Local\zookeepr\state");
        assert_eq!(installed, group(r"C:\Users\zk\AppData\Local\zookeepr\state"));
        assert_ne!(installed, group(r"C:\dev\zk\.dev-home\state"));
        assert!(installed.len() <= 16, "{installed}");
    }

    #[test]
    fn file_uris_for_both_platforms() {
        assert_eq!(
            file_uri("/home/zk/.local/state/zookeepr-toast.png"),
            "file:///home/zk/.local/state/zookeepr-toast.png"
        );
        assert_eq!(
            file_uri(r"C:\Users\Ana María\AppData\Local\zookeepr\zookeepr-toast.png"),
            "file:///C:/Users/Ana%20Mar%C3%ADa/AppData/Local/zookeepr/zookeepr-toast.png"
        );
        assert_eq!(file_uri("/tmp/a#b%c?d~e_f-g"), "file:///tmp/a%23b%25c%3Fd~e_f-g");
    }
}
