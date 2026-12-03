// SPDX-License-Identifier: GPL-3.0-or-later
//! Clone the previous recovery archive on APFS. Unchanged members keep
//! their compressed extents. A new central directory publishes just the
//! current names. The UI still controls the final slot rename.
use super::{contents, Obj};
use pyo3::{
    prelude::*,
    types::{PyBytes, PyDict, PyList},
};
use std::{ffi::CString, os::unix::ffi::OsStrExt, path::Path};

const CHUNK: usize = 1 << 20;

fn same(data: &Obj<'_>, fragment: &Obj<'_>, archive: &Obj<'_>, info: &Obj<'_>) -> PyResult<bool> {
    let source = if data.is_instance(fragment)? {
        data.clone()
    } else {
        contents(data)?
    };
    let size = if source.is_instance(fragment)? {
        source.getattr("size")?.extract()?
    } else {
        source.len()?
    };
    if size != info.getattr("file_size")?.extract::<usize>()? {
        return Ok(false);
    }
    let old = archive.call_method1("open", (info,))?;
    let result = (|| {
        if source.is_instance(fragment)? {
            for part in source.call_method0("chunks")?.try_iter()? {
                let part = part?;
                if !old.call_method1("read", (part.len()?,))?.eq(part)? {
                    return Ok(false);
                }
            }
        } else {
            let bytes = source.cast::<PyBytes>()?;
            for chunk in bytes.as_bytes().chunks(CHUNK) {
                let got = old.call_method1("read", (chunk.len(),))?;
                if got.cast::<PyBytes>()?.as_bytes() != chunk {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    })();
    old.call_method0("close")?;
    result
}

pub(super) fn update(
    py: Python<'_>,
    base: &Path,
    path: &Path,
    entries: &[(String, bool, Obj<'_>)],
    fragment: &Obj<'_>,
    fast: bool,
) -> PyResult<bool> {
    if !base.is_file() {
        return Ok(false);
    }
    let temp = tempfile::tempdir_in(path.parent().unwrap_or(Path::new(".")))?;
    let clone = temp.path().join("archive");
    let from = CString::new(base.as_os_str().as_bytes())?;
    let to = CString::new(clone.as_os_str().as_bytes())?;
    // clonefile creates a new file, fails without changing the source on
    // unsupported filesystems, and the temp directory is ours exclusively.
    if py.detach(|| unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) }) != 0 {
        return Ok(false);
    }
    let zip = py.import("zipfile")?;
    if !zip.call_method1("is_zipfile", (&clone,))?.is_truthy()? {
        return Ok(false);
    }
    let archive = match zip.call_method1("ZipFile", (&clone, "a")) {
        Ok(archive) => archive,
        Err(e) if e.is_instance(py, &zip.getattr("BadZipFile")?) => return Ok(false),
        Err(e) => return Err(e),
    };
    let change = (|| -> PyResult<bool> {
        let old = archive
            .getattr("NameToInfo")?
            .cast_into::<PyDict>()?
            .copy()?;
        let mut live_bytes = 0u64;
        for info in old.values() {
            live_bytes += info.getattr("compress_size")?.extract::<u64>()?;
        }
        // Periodic compaction bounds the discarded historical records.
        if std::fs::metadata(&clone)?.len() > live_bytes.saturating_mul(2) + (8 << 20) {
            return Ok(false);
        }
        let keep = PyList::empty(py);
        let names = PyDict::new(py);
        let mut changes = Vec::new();
        for (name, compressed, data) in entries {
            if let Some(info) = old.get_item(name)? {
                if name != "document.json" && same(data, fragment, &archive, &info)? {
                    keep.append(&info)?;
                    names.set_item(name, info)?;
                    continue;
                }
            }
            changes.push((name, compressed, data));
        }
        archive.setattr("filelist", keep)?;
        archive.setattr("NameToInfo", names)?;
        for (name, compressed, data) in changes {
            let info = zip.call_method1("ZipInfo", (name,))?;
            info.setattr("compress_type", if *compressed { 8 } else { 0 })?;
            if fast {
                info.setattr("_compresslevel", 1)?;
            }
            if data.is_instance(fragment)? {
                info.setattr("file_size", data.getattr("size")?)?;
                let dest = archive.call_method1("open", (info, "w"))?;
                let write = (|| -> PyResult<()> {
                    for chunk in data.call_method0("chunks")?.try_iter()? {
                        dest.call_method1("write", (chunk?,))?;
                    }
                    Ok(())
                })();
                dest.call_method0("close")?;
                write?;
            } else {
                archive.call_method1("writestr", (info, contents(data)?))?;
            }
        }
        Ok(true)
    })();
    archive.call_method0("close")?;
    match change {
        Ok(true) => {
            std::fs::rename(clone, path)?;
            Ok(true)
        }
        Err(e) if e.is_instance(py, &zip.getattr("BadZipFile")?) => Ok(false),
        other => other,
    }
}
