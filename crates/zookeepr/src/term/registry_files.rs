//! `terminal.put_file` and the per-terminal files dirs (`term::files`): the registry's side.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::terminal::{PUT_FILE_MAX, TerminalFilePut, TerminalPutFile};

use super::{Terminals, lock, not_found};
use crate::term::files::{self, PutError};

/// Whether base64 text of `len` characters is longer than any encoding of [`PUT_FILE_MAX`] bytes, so it is refused
/// before decoding.
fn too_long(len: usize) -> bool {
    len > PUT_FILE_MAX.div_ceil(3) * 4
}

impl Terminals {
    /// `terminal.put_file`: writes the file in the terminal's files dir under a sanitized unique name and returns
    /// its path. Refused for a terminal this daemon has no record of, data that is not base64 or larger than
    /// [`PUT_FILE_MAX`], a terminal whose files would pass [`files::MAX_TOTAL`], and on a daemon that keeps no
    /// files.
    pub fn put_file(&self, params: &TerminalPutFile) -> Result<TerminalFilePut, ErrorBody> {
        self.put_file_staged(params, || ())
    }

    /// [`Terminals::put_file`], running `staged` once the file is staged and before the terminal is checked: the
    /// check and the publication are one step under the lifecycle lock, which every removal of a terminal and its
    /// files holds, so a removal lands before the check (refused) or after the publication (the file goes too).
    pub(super) fn put_file_staged(
        &self,
        params: &TerminalPutFile,
        staged: impl FnOnce(),
    ) -> Result<TerminalFilePut, ErrorBody> {
        let Some(root) = self.facts.files.as_deref() else {
            return Err(ErrorBody::new(ErrorCode::Unavailable, "this core keeps no files"));
        };
        let too_large = || ErrorBody::bad_request(format!("the file is larger than {} MiB", PUT_FILE_MAX >> 20));
        if too_long(params.data.len()) {
            return Err(too_large());
        }
        let bytes =
            zookeepr_proto::base64::decode(&params.data).ok_or_else(|| ErrorBody::bad_request("data is not base64"))?;
        if bytes.len() > PUT_FILE_MAX {
            return Err(too_large());
        }
        let write_failed =
            |err: std::io::Error| ErrorBody::new(ErrorCode::Internal, format!("cannot write the file: {err}"));
        let file = files::stage(root, &bytes).map_err(write_failed)?;
        staged();
        let _life = lock(&self.lifecycle);
        if self.find(&params.id).is_err() && self.persisted(&params.id).is_none() {
            files::unstage(&file);
            return Err(not_found(&params.id));
        }
        let path = files::publish(root, &params.id, &params.name, &file).map_err(|err| match err {
            PutError::Full => ErrorBody::bad_request(format!(
                "the terminal's pasted files would pass {} MiB",
                files::MAX_TOTAL >> 20
            )),
            PutError::Io(err) => write_failed(err),
        })?;
        Ok(TerminalFilePut {
            path: path.to_string_lossy().into_owned(),
        })
    }

    /// Removes the files dir of `id`, which was just removed.
    pub(super) fn forget_files(&self, id: &TerminalId) {
        if let Some(root) = self.facts.files.as_deref() {
            files::forget_logged(root, id);
        }
    }

    /// At start: removes the files dirs of terminals this daemon has no record of.
    pub fn sweep_files(&self) {
        if let Some(root) = self.facts.files.as_deref() {
            let keep: Vec<TerminalId> = self.list_without_foreground().into_iter().map(|t| t.id).collect();
            files::sweep(root, &keep);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_base64_is_refused_before_decoding() {
        // The base64 length of exactly 8 MiB.
        let max = 11_184_812;
        assert!(!too_long(max));
        assert!(too_long(max + 1));
    }
}
