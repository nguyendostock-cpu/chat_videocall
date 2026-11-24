//! Phase 4 Pure-Rust Encrypting `SQLite` VFS Shim (`ChaCha20` + `HKDF-SHA256` + `.keymeta` AEAD).
//!
//! Authorized second C-FFI `unsafe_code` exception alongside `fts_vi.rs` (`ADR-010`, `WP-33`).
//! Delegates all locking and WAL `xShm*` methods to the default OS `sqlite3_vfs`.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::mem::{size_of, zeroed};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::{ptr, slice, sync::OnceLock};

use rusqlite::ffi;

use crate::storage::StorageError;
use crate::storage::vfs_crypto::{
    FileCipherKey, FileRole, decrypt_short_read_buf, encrypt_with_scratch, lookup_file_cipher,
};

pub use crate::storage::vfs_crypto::{
    ENCRYPTED_VFS_NAME, ENCRYPTED_VFS_PAGE_SIZE, KEYMETA_EXTENSION, KEYMETA_MAGIC, KEYMETA_VERSION,
};

/// `#[repr(C)]` wrapper laid out immediately before the OS `sqlite3_file` (pointer-aligned).
#[repr(C)]
struct EncryptedFile {
    base: ffi::sqlite3_file,
    cipher: *mut FileCipherKey,
}

static VFS_INIT: OnceLock<Result<(), String>> = OnceLock::new();

static IO_METHODS_V2: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 2,
    xClose: Some(enc_x_close),
    xRead: Some(enc_x_read),
    xWrite: Some(enc_x_write),
    xTruncate: Some(enc_x_truncate),
    xSync: Some(enc_x_sync),
    xFileSize: Some(enc_x_file_size),
    xLock: Some(enc_x_lock),
    xUnlock: Some(enc_x_unlock),
    xCheckReservedLock: Some(enc_x_check_reserved_lock),
    xFileControl: Some(enc_x_file_control),
    xSectorSize: Some(enc_x_sector_size),
    xDeviceCharacteristics: Some(enc_x_device_characteristics),
    xShmMap: Some(enc_x_shm_map),
    xShmLock: Some(enc_x_shm_lock),
    xShmBarrier: Some(enc_x_shm_barrier),
    xShmUnmap: Some(enc_x_shm_unmap),
    xFetch: None,
    xUnfetch: None,
};

static IO_METHODS_V1: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 1,
    xShmMap: None,
    xShmLock: None,
    xShmBarrier: None,
    xShmUnmap: None,
    ..IO_METHODS_V2
};

/// Registers `chat_chacha20_vfs` once per process, delegating OS I/O & WAL SHM to the default VFS.
#[allow(unsafe_code)]
pub fn ensure_encrypted_vfs_registered() -> Result<(), StorageError> {
    VFS_INIT
        .get_or_init(|| {
            // SAFETY: Runs once via `OnceLock`; registers a leaked `'static` `sqlite3_vfs`.
            unsafe { register_vfs_once() }
        })
        .clone()
        .map_err(StorageError::Encryption)
}

#[allow(unsafe_code)]
unsafe fn register_vfs_once() -> Result<(), String> {
    // SAFETY: `sqlite3_initialize` and `sqlite3_vfs_find(NULL)` are thread-safe SQLite C APIs.
    let init_rc = unsafe { ffi::sqlite3_initialize() };
    if init_rc != ffi::SQLITE_OK {
        return Err(format!("sqlite3_initialize failed: rc={init_rc}"));
    }
    let parent = unsafe { ffi::sqlite3_vfs_find(ptr::null()) };
    if parent.is_null() {
        return Err("sqlite3_vfs_find(NULL) returned null default VFS".to_owned());
    }
    // SAFETY: `parent` is non-null; zeroed `sqlite3_vfs` sets unused optional callbacks to None.
    let mut vfs: ffi::sqlite3_vfs = unsafe { zeroed() };
    let (p_sz, p_mx, p_ver) =
        unsafe { ((*parent).szOsFile, (*parent).mxPathname, (*parent).iVersion) };
    vfs.iVersion = p_ver.min(2);
    vfs.szOsFile = c_int::try_from(size_of::<EncryptedFile>())
        .ok()
        .and_then(|hdr| hdr.checked_add(p_sz))
        .ok_or_else(|| "szOsFile overflow".to_owned())?;
    vfs.mxPathname = p_mx;
    vfs.zName = c"chat_chacha20_vfs".as_ptr();
    vfs.pAppData = parent.cast();
    vfs.xOpen = Some(vfs_x_open);
    vfs.xDelete = Some(vfs_x_delete);
    vfs.xAccess = Some(vfs_x_access);
    vfs.xFullPathname = Some(vfs_x_full_pathname);
    vfs.xRandomness = Some(vfs_x_randomness);
    vfs.xSleep = Some(vfs_x_sleep);
    vfs.xCurrentTime = Some(vfs_x_current_time);
    vfs.xGetLastError = Some(vfs_x_get_last_error);
    vfs.xCurrentTimeInt64 = Some(vfs_x_current_time_int64);
    let raw_vfs = Box::into_raw(Box::new(vfs));
    // SAFETY: `raw_vfs` is `'static`; reclaimed via `Box::from_raw` if registration fails.
    let rc = unsafe { ffi::sqlite3_vfs_register(raw_vfs, 0) };
    if rc != ffi::SQLITE_OK {
        drop(unsafe { Box::from_raw(raw_vfs) });
        return Err(format!("sqlite3_vfs_register failed: rc={rc}"));
    }
    Ok(())
}

#[allow(unsafe_code)]
#[inline]
unsafe fn sub_file(p_file: *mut ffi::sqlite3_file) -> *mut ffi::sqlite3_file {
    // SAFETY: `EncryptedFile` matches `sqlite3_file` pointer alignment; OS subfile follows at +1.
    unsafe { p_file.cast::<EncryptedFile>().add(1).cast() }
}

#[allow(unsafe_code)]
unsafe extern "C" fn vfs_x_open(
    p_vfs: *mut ffi::sqlite3_vfs,
    z_name: ffi::sqlite3_filename,
    p_file: *mut ffi::sqlite3_file,
    flags: c_int,
    p_out_flags: *mut c_int,
) -> c_int {
    // SAFETY: Validates pointers, resolves cipher key before delegating `xOpen`, and catches panics.
    catch_unwind(AssertUnwindSafe(|| unsafe {
        if p_vfs.is_null() || p_file.is_null() {
            return ffi::SQLITE_CANTOPEN;
        }
        let ef = p_file.cast::<EncryptedFile>();
        ((*ef).base.pMethods, (*ef).cipher) = (ptr::null(), ptr::null_mut());
        let cipher_opt = if let Some(role) = FileRole::from_open_flags(flags) {
            if z_name.is_null() {
                return ffi::SQLITE_CANTOPEN;
            }
            let Ok(name) = CStr::from_ptr(z_name).to_str() else {
                return ffi::SQLITE_CANTOPEN;
            };
            let Some(key) = lookup_file_cipher(name, role) else {
                return ffi::SQLITE_CANTOPEN;
            };
            Some(key)
        } else {
            None
        };
        let parent = (*p_vfs).pAppData.cast::<ffi::sqlite3_vfs>();
        let Some(open_fn) = (*parent).xOpen else {
            return ffi::SQLITE_CANTOPEN;
        };
        let sub = sub_file(p_file);
        let rc = open_fn(parent, z_name, sub, flags, p_out_flags);
        if rc != ffi::SQLITE_OK || (*sub).pMethods.is_null() {
            return rc;
        }
        (*ef).base.pMethods = if (*(*sub).pMethods).iVersion >= 2 {
            &raw const IO_METHODS_V2
        } else {
            &raw const IO_METHODS_V1
        };
        if let Some(key) = cipher_opt {
            (*ef).cipher = Box::into_raw(Box::new(key));
        }
        ffi::SQLITE_OK
    }))
    .unwrap_or(ffi::SQLITE_CANTOPEN)
}

#[allow(unsafe_code)]
unsafe extern "C" fn enc_x_close(p_file: *mut ffi::sqlite3_file) -> c_int {
    // SAFETY: Closes OS subfile first, then drops and zeroizes owned `FileCipherKey`.
    catch_unwind(AssertUnwindSafe(|| unsafe {
        let (ef, sub) = (p_file.cast::<EncryptedFile>(), sub_file(p_file));
        let rc = if (*sub).pMethods.is_null() {
            ffi::SQLITE_OK
        } else {
            (*(*sub).pMethods).xClose.map_or(ffi::SQLITE_OK, |f| f(sub))
        };
        if !(*ef).cipher.is_null() {
            drop(Box::from_raw((*ef).cipher));
            (*ef).cipher = ptr::null_mut();
        }
        rc
    }))
    .unwrap_or(ffi::SQLITE_IOERR_CLOSE)
}

#[allow(unsafe_code)]
unsafe extern "C" fn enc_x_read(
    p_file: *mut ffi::sqlite3_file,
    z_buf: *mut c_void,
    i_amt: c_int,
    i_ofst: ffi::sqlite3_int64,
) -> c_int {
    // SAFETY: Delegates read to OS VFS; decrypts valid bytes (leaving zero tail on short read).
    catch_unwind(AssertUnwindSafe(|| unsafe {
        let (ef, sub) = (p_file.cast::<EncryptedFile>(), sub_file(p_file));
        let Some(read_fn) = (*(*sub).pMethods).xRead else {
            return ffi::SQLITE_IOERR_READ;
        };
        let rc = read_fn(sub, z_buf, i_amt, i_ofst);
        let (Ok(amt), Ok(ofst)) = (usize::try_from(i_amt), u64::try_from(i_ofst)) else {
            return rc;
        };
        if (*ef).cipher.is_null() || z_buf.is_null() || amt == 0 {
            return rc;
        }
        let buf = slice::from_raw_parts_mut(z_buf.cast::<u8>(), amt);
        if rc == ffi::SQLITE_OK {
            (*(*ef).cipher).apply_xor(ofst, buf);
        } else if rc == ffi::SQLITE_IOERR_SHORT_READ {
            let mut fsize: ffi::sqlite3_int64 = 0;
            let ok = enc_x_file_size(p_file, &raw mut fsize) == ffi::SQLITE_OK;
            decrypt_short_read_buf(&*(*ef).cipher, ofst, ok.then_some(fsize), buf);
        }
        rc
    }))
    .unwrap_or(ffi::SQLITE_IOERR_READ)
}

#[allow(unsafe_code)]
unsafe extern "C" fn enc_x_write(
    p_file: *mut ffi::sqlite3_file,
    z_buf: *const c_void,
    i_amt: c_int,
    i_ofst: ffi::sqlite3_int64,
) -> c_int {
    // SAFETY: Never mutates caller-owned `z_buf`; encrypts into zeroized scratch before OS write.
    catch_unwind(AssertUnwindSafe(|| unsafe {
        let (ef, sub) = (p_file.cast::<EncryptedFile>(), sub_file(p_file));
        let Some(write_fn) = (*(*sub).pMethods).xWrite else {
            return ffi::SQLITE_IOERR_WRITE;
        };
        let (Ok(amt), Ok(ofst)) = (usize::try_from(i_amt), u64::try_from(i_ofst)) else {
            return write_fn(sub, z_buf, i_amt, i_ofst);
        };
        if (*ef).cipher.is_null() || z_buf.is_null() || amt == 0 {
            return write_fn(sub, z_buf, i_amt, i_ofst);
        }
        let src = slice::from_raw_parts(z_buf.cast::<u8>(), amt);
        encrypt_with_scratch(&*(*ef).cipher, ofst, src, |enc| {
            write_fn(sub, enc.as_ptr().cast(), i_amt, i_ofst)
        })
    }))
    .unwrap_or(ffi::SQLITE_IOERR_WRITE)
}

#[allow(unsafe_code)]
unsafe extern "C" fn enc_x_file_control(
    p: *mut ffi::sqlite3_file,
    op: c_int,
    a: *mut c_void,
) -> c_int {
    // SAFETY: Clamps `SQLITE_FCNTL_MMAP_SIZE` to 0 so mmap never bypasses encryption; delegates rest.
    unsafe {
        if op == ffi::SQLITE_FCNTL_MMAP_SIZE && !a.is_null() && *a.cast::<i64>() > 0 {
            *a.cast::<i64>() = 0;
        }
        let s = sub_file(p);
        (*(*s).pMethods)
            .xFileControl
            .map_or(ffi::SQLITE_NOTFOUND, |f| f(s, op, a))
    }
}

macro_rules! delegate_ffi {
    (io; $($f:ident => $m:ident($($a:ident: $t:ty),*) -> $r:ty | $fb:expr;)*) => {$(
        #[allow(unsafe_code)]
        unsafe extern "C" fn $f(p: *mut ffi::sqlite3_file, $($a: $t),*) -> $r {
            // SAFETY: Delegates directly to wrapped OS `sqlite3_file` method table.
            unsafe { let s = sub_file(p); (*(*s).pMethods).$m.map_or($fb, |cb| cb(s, $($a),*)) }
        }
    )*};
    (vfs; $($f:ident => $m:ident($($a:ident: $t:ty),*) -> $r:ty | $fb:expr;)*) => {$(
        #[allow(unsafe_code)]
        unsafe extern "C" fn $f(v: *mut ffi::sqlite3_vfs, $($a: $t),*) -> $r {
            // SAFETY: Delegates directly to default OS `sqlite3_vfs` stored in `pAppData`.
            unsafe { let p = (*v).pAppData.cast::<ffi::sqlite3_vfs>(); (*p).$m.map_or($fb, |cb| cb(p, $($a),*)) }
        }
    )*};
}

delegate_ffi! { io;
    enc_x_truncate => xTruncate(sz: ffi::sqlite3_int64) -> c_int | ffi::SQLITE_IOERR_TRUNCATE;
    enc_x_sync => xSync(fl: c_int) -> c_int | ffi::SQLITE_IOERR_FSYNC;
    enc_x_file_size => xFileSize(ps: *mut ffi::sqlite3_int64) -> c_int | ffi::SQLITE_IOERR_FSTAT;
    enc_x_lock => xLock(lv: c_int) -> c_int | ffi::SQLITE_IOERR_LOCK;
    enc_x_unlock => xUnlock(lv: c_int) -> c_int | ffi::SQLITE_IOERR_UNLOCK;
    enc_x_check_reserved_lock => xCheckReservedLock(pr: *mut c_int) -> c_int | ffi::SQLITE_IOERR_CHECKRESERVEDLOCK;
    enc_x_sector_size => xSectorSize() -> c_int | 4096;
    enc_x_device_characteristics => xDeviceCharacteristics() -> c_int | 0;
    enc_x_shm_map => xShmMap(pg: c_int, sz: c_int, wr: c_int, pp: *mut *mut c_void) -> c_int | ffi::SQLITE_IOERR_SHMMAP;
    enc_x_shm_lock => xShmLock(of: c_int, n: c_int, fl: c_int) -> c_int | ffi::SQLITE_IOERR_SHMLOCK;
    enc_x_shm_barrier => xShmBarrier() -> () | ();
    enc_x_shm_unmap => xShmUnmap(del: c_int) -> c_int | ffi::SQLITE_IOERR;
}

delegate_ffi! { vfs;
    vfs_x_delete => xDelete(z: *const c_char, sd: c_int) -> c_int | ffi::SQLITE_IOERR_DELETE;
    vfs_x_access => xAccess(z: *const c_char, fl: c_int, pr: *mut c_int) -> c_int | ffi::SQLITE_IOERR_ACCESS;
    vfs_x_full_pathname => xFullPathname(z: *const c_char, n: c_int, o: *mut c_char) -> c_int | ffi::SQLITE_CANTOPEN;
    vfs_x_randomness => xRandomness(n: c_int, z: *mut c_char) -> c_int | 0;
    vfs_x_sleep => xSleep(us: c_int) -> c_int | 0;
    vfs_x_current_time => xCurrentTime(pt: *mut f64) -> c_int | ffi::SQLITE_ERROR;
    vfs_x_get_last_error => xGetLastError(n: c_int, z: *mut c_char) -> c_int | 0;
    vfs_x_current_time_int64 => xCurrentTimeInt64(pt: *mut ffi::sqlite3_int64) -> c_int | ffi::SQLITE_ERROR;
}

#[cfg(test)]
#[path = "encrypted_vfs_tests.rs"]
mod tests;
