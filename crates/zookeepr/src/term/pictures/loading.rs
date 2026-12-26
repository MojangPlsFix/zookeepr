//! A picture on its way from the program.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use zookeepr_proto::base64;
use zookeepr_proto::picture::PICTURE_MAX_BYTES;

use super::command;

/// A picture that comes in parts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Loading {
    /// The first part's keys as they were written.
    pub keys: String,
    pub quiet: u32,
    #[serde(skip)]
    pub data: Vec<u8>,
    /// Why nothing comes of it; the rest of its parts is read past.
    pub refused: Option<Cow<'static, str>>,
}

impl Loading {
    /// Takes the next part; one that is refused keeps nothing.
    pub fn take(&mut self, part: &[u8], room: usize) {
        if self.refused.is_none() {
            if !base64::decode_onto(part, &mut self.data) {
                self.refused = Some(command::BAD_DATA.into());
            } else if self.data.len() > room.min(PICTURE_MAX_BYTES) {
                self.refused = Some(command::TOO_LARGE.into());
            }
        }
        if self.refused.is_some() {
            self.data = Vec::new();
        }
    }
}
