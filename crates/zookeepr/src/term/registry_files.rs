//! `terminal.put_file`, `terminal.put_part` and the per-terminal files dirs (`term::files`, `term::uploads`): the
//! registry's side.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::terminal::{
    LOCATE_MAX, Located, LocatedFile, PUT_FILE_MAX, PUT_PART_MAX, TerminalFilePut, TerminalFilesPut, TerminalLocate,
    TerminalPutFile, TerminalPutPart,
};

use super::{PROC, Terminals, lock, not_found};
use crate::files::locate;
use crate::term::files::{self, PutError};
use crate::term::uploads::{SharedUpload, Upload, UploadError};

/// Whether base64 text of `len` characters is longer than any encoding of `max` bytes, so it is refused before decoding.
fn too_long(len: usize, max: usize) -> bool {
    len > max.div_ceil(3) * 4
}

/// The bytes of base64 `data`, at most `max`.
fn decode(data: &str, max: usize) -> Result<Vec<u8>, ErrorBody> {
    let too_large = || ErrorBody::bad_request(format!("the file is larger than {} MiB", max >> 20));
    if too_long(data.len(), max) {
        return Err(too_large());
    }
    let bytes = zookeepr_proto::base64::decode(data).ok_or_else(|| ErrorBody::bad_request("data is not base64"))?;
    if bytes.len() > max { Err(too_large()) } else { Ok(bytes) }
}

fn write_failed(err: std::io::Error) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, format!("cannot write the file: {err}"))
}

fn not_published(err: PutError) -> ErrorBody {
    match err {
        PutError::Full => ErrorBody::bad_request(format!(
            "the terminal's pasted files would pass {} GiB",
            files::MAX_TOTAL >> 30
        )),
        PutError::Io(err) => write_failed(err),
    }
}

fn no_files() -> ErrorBody {
    ErrorBody::new(ErrorCode::Unavailable, "this core keeps no files")
}

fn part_refused(err: UploadError) -> ErrorBody {
    match err {
        UploadError::Order(why) => ErrorBody::bad_request(why),
        // Not a fault of the core: the user makes room, or sends less.
        UploadError::Io(err) if matches!(err.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => {
            ErrorBody::new(ErrorCode::Unavailable, "the disk is full")
        }
        UploadError::Io(err) => write_failed(err),
    }
}

impl Terminals {
    /// `terminal.locate`: which file of the worktree terminal `id` belongs to a text it shows names. That of a program that
    /// ended is looked for from the root.
    pub fn locate(&self, params: &TerminalLocate) -> Result<Located, ErrorBody> {
        let entry = self.find(&params.id)?;
        let root = lock(&entry.info).worktree.clone();
        let cwd = entry.session.cwd(Path::new(PROC));
        let home = crate::env::sys::home().and_then(|home| home.into_os_string().into_string().ok());
        let names = &params.names[..params.names.len().min(LOCATE_MAX)];
        let found = locate::locate(&root, cwd.as_deref(), home.as_deref(), names);
        Ok(Located {
            file: found.map(|(name, path)| LocatedFile { name, path }),
        })
    }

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
            return Err(no_files());
        };
        let bytes = decode(&params.data, PUT_FILE_MAX)?;
        let file = files::stage(root, &bytes).map_err(write_failed)?;
        staged();
        let _life = lock(&self.lifecycle);
        if let Err(gone) = self.known(&params.id) {
            files::unstage(&file);
            return Err(gone);
        }
        let path = files::publish(root, &params.id, &params.name, &file).map_err(not_published)?;
        Ok(TerminalFilePut {
            path: path.to_string_lossy().into_owned(),
        })
    }

    /// The upload that a part of connection `conn` belongs to. One that starts an upload makes room for it, in place of
    /// one left unfinished. Asked in the order the parts come: they are written elsewhere and later, and one of an upload
    /// that was given up must neither get into the next nor end it.
    pub fn upload_of(&self, conn: u64, params: &TerminalPutPart) -> Option<SharedUpload> {
        let key = (conn, params.id.clone());
        let Some(total) = params.total else {
            return lock(&self.uploads).get(&key).cloned();
        };
        let upload = Arc::new(Mutex::new(Upload::new(total)));
        lock(&self.uploads).insert(key, Arc::clone(&upload));
        Some(upload)
    }

    /// `terminal.put_part` of connection `conn` for its `upload` ([`Terminals::upload_of`]), refused once that has ended.
    /// Every refusal ends the upload and removes what came of it.
    pub fn put_part(
        &self,
        conn: u64,
        upload: Option<SharedUpload>,
        params: &TerminalPutPart,
    ) -> Result<TerminalFilesPut, ErrorBody> {
        let key = (conn, params.id.clone());
        let lasts = |upload: &SharedUpload| {
            let uploads = lock(&self.uploads);
            uploads.get(&key).is_some_and(|now| Arc::ptr_eq(now, upload))
        };
        let upload = upload
            .filter(lasts)
            .ok_or_else(|| ErrorBody::bad_request("no files are being sent to this terminal"))?;
        let put = self.add_part(&mut lock(&upload), params);
        if put.is_err() || params.last {
            let mut uploads = lock(&self.uploads);
            // A newer one may have taken its place.
            if uploads.get(&key).is_some_and(|now| Arc::ptr_eq(now, &upload)) {
                uploads.remove(&key);
            }
        }
        put
    }

    fn add_part(&self, upload: &mut Upload, params: &TerminalPutPart) -> Result<TerminalFilesPut, ErrorBody> {
        let root = self.facts.files.as_deref().ok_or_else(no_files)?;
        let bytes = decode(&params.data, PUT_PART_MAX)?;
        // Before the first byte, not after minutes on a slow connection.
        if let Some(total) = params.total
            && !files::fits(root, &params.id, total).map_err(write_failed)?
        {
            return Err(not_published(PutError::Full));
        }
        self.known(&params.id)?;
        upload.add(root, params.name.as_deref(), &bytes).map_err(part_refused)?;
        if !params.last {
            return Ok(TerminalFilesPut::default());
        }
        upload.complete().map_err(part_refused)?;
        // As one step with every removal of a terminal and its files ([`Terminals::put_file_staged`]).
        let _life = lock(&self.lifecycle);
        self.known(&params.id)?;
        let paths = upload.publish(root, &params.id).map_err(not_published)?;
        Ok(TerminalFilesPut {
            paths: paths.iter().map(|path| path.to_string_lossy().into_owned()).collect(),
        })
    }

    /// Refuses a terminal this daemon has no record of.
    fn known(&self, id: &TerminalId) -> Result<(), ErrorBody> {
        if self.find(id).is_err() && self.persisted(id).is_none() {
            return Err(not_found(id));
        }
        Ok(())
    }

    /// Drops the unfinished uploads that `gone` names by connection and terminal, with what came of them.
    pub(super) fn drop_uploads(&self, gone: impl Fn(u64, &TerminalId) -> bool) {
        lock(&self.uploads).retain(|(conn, id), _| !gone(*conn, id));
    }

    /// Removes the files dir of `id`, which was just removed, and what is on its way there.
    pub(super) fn forget_files(&self, id: &TerminalId) {
        self.drop_uploads(|_, of| of == id);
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
        assert!(!too_long(max, PUT_FILE_MAX));
        assert!(too_long(max + 1, PUT_FILE_MAX));
    }

    #[test]
    fn a_full_disk_is_said_plainly() {
        for kind in [ErrorKind::StorageFull, ErrorKind::QuotaExceeded] {
            let refused = part_refused(UploadError::Io(kind.into()));
            assert_eq!(
                (refused.code, refused.message.as_str()),
                (ErrorCode::Unavailable, "the disk is full")
            );
        }
        assert_eq!(
            part_refused(UploadError::Io(ErrorKind::NotFound.into())).code,
            ErrorCode::Internal
        );
    }
}
