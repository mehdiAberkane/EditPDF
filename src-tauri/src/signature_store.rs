use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSignature {
    pub id: String,
    pub name: String,
    pub png_data_url: String,
}

#[cfg(windows)]
mod dpapi {
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut input_buf = plain.to_vec();
        let data_in = DataBlob {
            cb_data: u32::try_from(input_buf.len()).map_err(|_| "Données trop volumineuses.")?,
            pb_data: input_buf.as_mut_ptr(),
        };
        let mut data_out = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &data_in,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut data_out,
            )
        };
        if ok == 0 {
            return Err("Échec du chiffrement DPAPI Windows.".to_string());
        }
        let out = unsafe {
            let slice = std::slice::from_raw_parts(data_out.pb_data, data_out.cb_data as usize);
            let vec = slice.to_vec();
            LocalFree(data_out.pb_data as *mut c_void);
            vec
        };
        Ok(out)
    }

    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
        let mut input_buf = cipher.to_vec();
        let data_in = DataBlob {
            cb_data: u32::try_from(input_buf.len()).map_err(|_| "Données invalides.")?,
            pb_data: input_buf.as_mut_ptr(),
        };
        let mut data_out = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &data_in,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut data_out,
            )
        };
        if ok == 0 {
            return Err(
                "Impossible de déchiffrer la bibliothèque de signatures (DPAPI).".to_string(),
            );
        }
        let out = unsafe {
            let slice = std::slice::from_raw_parts(data_out.pb_data, data_out.cb_data as usize);
            let vec = slice.to_vec();
            LocalFree(data_out.pb_data as *mut c_void);
            vec
        };
        Ok(out)
    }
}

#[cfg(not(windows))]
mod dpapi {
    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        Ok(plain.to_vec())
    }
    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
        Ok(cipher.to_vec())
    }
}

pub fn load_signatures(store_path: &Path) -> Result<Vec<SavedSignature>, String> {
    if !store_path.exists() {
        return Ok(Vec::new());
    }
    let cipher = fs::read(store_path).map_err(|e| format!("Lecture impossible: {e}"))?;
    if cipher.is_empty() {
        return Ok(Vec::new());
    }
    let plain = dpapi::unprotect(&cipher)?;
    serde_json::from_slice(&plain).map_err(|e| format!("Bibliothèque corrompue: {e}"))
}

pub fn save_signatures(store_path: &Path, list: &[SavedSignature]) -> Result<(), String> {
    let plain = serde_json::to_vec(list).map_err(|e| format!("Sérialisation impossible: {e}"))?;
    let cipher = dpapi::protect(&plain)?;
    if let Some(parent) = store_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(store_path, cipher).map_err(|e| format!("Écriture impossible: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dpapi_signature_store_roundtrip() {
        let dir = std::env::temp_dir().join("editpdf_dpapi_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("signatures.dpapi");

        let items = vec![SavedSignature {
            id: "sig_1".to_string(),
            name: "Signature principale".to_string(),
            png_data_url: "data:image/png;base64,SECRET_SIGNATURE_MARKER".to_string(),
        }];
        save_signatures(&file, &items).expect("Chiffrement DPAPI");

        let raw = fs::read(&file).unwrap();
        #[cfg(windows)]
        assert!(
            !raw.windows(b"SECRET_SIGNATURE_MARKER".len())
                .any(|w| w == b"SECRET_SIGNATURE_MARKER"),
            "Les données stockées sur disque ne doivent jamais être en clair"
        );

        let loaded = load_signatures(&file).expect("Déchiffrement DPAPI");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Signature principale");
        assert_eq!(loaded[0].png_data_url, items[0].png_data_url);

        let _ = fs::remove_dir_all(&dir);
    }
}
