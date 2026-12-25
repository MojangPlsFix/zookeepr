//! What the user made of an environment's name, icon and colour: `[servers.<key>]` holds it for a server,
//! `[environments."<id>"]` for this computer (`native`) and a WSL distro. What is not set is the environment's own.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zookeepr_proto::model::{Choice, EnvId, Icon, parse_color, parse_icon};

use super::config::servers::named;
use super::config::{Config, same_env};
use super::edit::{GLYPHS, glyph_named};
use super::tree::{IconDraw, icon_draw, tint};

/// The keys as the file has them, each already checked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `U+XXXX`, a glyph's name, or a picture of this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A swatch or `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl Look {
    /// The chosen icon.
    pub fn icon(&self) -> Option<Icon> {
        match parse_icon(self.icon.as_deref()?) {
            Ok(Choice::Set(icon)) => Some(icon),
            Ok(Choice::Clear) | Err(_) => None,
        }
    }

    pub fn draw(&self, swatches: &[(&str, u32)]) -> Drawn {
        Drawn {
            name: self.name.clone(),
            icon: self.icon().and_then(|icon| draw_icon(&icon)),
            tint: tint(self.color.as_deref(), swatches),
        }
    }
}

fn draw_icon(icon: &Icon) -> Option<IconDraw> {
    icon_draw(Some(icon), &[]).or_else(|| match icon {
        Icon::Nf(name) => glyph_named(GLYPHS.lines(), name).map(IconDraw::Glyph),
        Icon::Image(_) | Icon::Unknown(_) => None,
    })
}

/// A [`Look`] ready to draw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drawn {
    pub name: Option<String>,
    /// `None`: the environment's own icon.
    pub icon: Option<IconDraw>,
    /// `0xRRGGBB`.
    pub tint: Option<u32>,
}

/// A change of an environment: what is `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvEdit {
    /// `Some(None)`: called as before the user named it.
    pub name: Option<Option<String>>,
    pub icon: Option<Choice<Icon>>,
    pub color: Option<Choice<String>>,
    /// Of a server only.
    pub address: Option<String>,
}

impl EnvEdit {
    /// `look` with the change made.
    pub fn of(&self, look: &Look) -> Look {
        let set = |change: Option<Option<String>>, old: &Option<String>| change.unwrap_or_else(|| old.clone());
        Look {
            name: set(
                self.name.clone().map(|name| name.as_deref().and_then(named)),
                &look.name,
            ),
            icon: set(self.icon.as_ref().map(icon_text), &look.icon),
            color: set(self.color.as_ref().map(chosen), &look.color),
        }
    }
}

fn chosen(choice: &Choice<String>) -> Option<String> {
    match choice {
        Choice::Clear => None,
        Choice::Set(text) => Some(text.clone()),
    }
}

fn icon_text(choice: &Choice<Icon>) -> Option<String> {
    match choice {
        Choice::Set(Icon::Nf(text)) => Some(text.clone()),
        Choice::Set(Icon::Image(path)) => Some(path.as_str().to_owned()),
        Choice::Clear | Choice::Set(Icon::Unknown(_)) => None,
    }
}

/// What is wrong with `text` as the value of `key`; `None`: it can stand there.
pub(super) fn wrong(key: &str, text: &str) -> Option<&'static str> {
    match key {
        "name" => named(text).is_none().then_some("must not be empty"),
        "color" => (!matches!(parse_color(text), Ok(Choice::Set(_))))
            .then_some("must be a colour such as \"teal\" or \"#7fb4ca\""),
        _ => match parse_icon(text) {
            Ok(Choice::Set(Icon::Image(path))) if !absolute(path.as_str()) => {
                Some("must be the full path of a picture")
            }
            Ok(Choice::Set(icon)) if draw_icon(&icon).is_some() => None,
            _ => Some("must be a glyph such as \"md-owl\" or \"U+F03D2\", or a .png or .svg file"),
        },
    }
}

/// Whether `path` is a full one on Windows or Linux.
fn absolute(path: &str) -> bool {
    let drive = path.as_bytes().get(1..3).is_some_and(|b| matches!(b, b":\\" | b":/"));
    path.starts_with('/') || path.starts_with("\\\\") || drive
}

/// The key of `looks` that names the environment `id`; a distro's name may be written in another case.
pub(super) fn key_in<'a>(looks: &'a BTreeMap<String, Look>, id: &str) -> Option<&'a str> {
    looks.keys().map(String::as_str).find(|key| same_env(key, id))
}

impl Config {
    /// What `config.toml` says of environment `id`.
    pub fn look(&self, id: &str) -> Look {
        match id.parse() {
            Ok(EnvId::Ssh(key)) => self.servers.get(key.as_str()).map(super::config::servers::Entry::look),
            Ok(EnvId::Native | EnvId::Wsl(_)) | Err(_) => {
                let looks = &self.environments.looks;
                key_in(looks, id).and_then(|key| looks.get(key)).cloned()
            }
        }
        .unwrap_or_default()
    }

    /// The name of environment `id`, whose own is `own`.
    pub fn name_of(&self, id: &str, own: &str) -> String {
        self.look(id).name.unwrap_or_else(|| own.to_owned())
    }
}

#[cfg(test)]
#[path = "env_look_tests.rs"]
mod tests;
