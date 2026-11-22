// Copyright 2026 Ken An. All Rights Reserved.

//! Decode mixed UAT UTF-8 and Windows compiler/linker output one complete line at a time.

pub fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        // Native MSVC output inherited by UAT can still use the OEM/ANSI code
        // page even when AutomationTool itself is configured for UTF-8.
        if let Some(text) = windows_text(bytes) {
            return text;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "GetOEMCP"]
    fn get_oem_cp() -> u32;
    #[link_name = "GetACP"]
    fn get_ansi_cp() -> u32;
    #[link_name = "MultiByteToWideChar"]
    fn multi_byte_to_wide_char(
        code_page: u32,
        flags: u32,
        source: *const u8,
        source_len: i32,
        destination: *mut u16,
        destination_len: i32,
    ) -> i32;
}

#[cfg(windows)]
fn windows_text(bytes: &[u8]) -> Option<String> {
    // SAFETY: GetOEMCP/GetACP take no pointers and have no preconditions.
    let pages = unsafe { [get_oem_cp(), get_ansi_cp()] };
    for code_page in pages {
        if code_page == 65001 {
            continue;
        }
        if let Some(text) = decode_code_page(bytes, code_page) {
            return Some(text);
        }
    }
    None
}

#[cfg(windows)]
fn decode_code_page(bytes: &[u8], code_page: u32) -> Option<String> {
    let length = i32::try_from(bytes.len()).ok()?;
    // SAFETY: source points to length bytes; null destination requests the
    // required UTF-16 buffer length. Strict decoding avoids silent loss.
    let required = unsafe {
        multi_byte_to_wide_char(
            code_page,
            0x8,
            bytes.as_ptr(),
            length,
            std::ptr::null_mut(),
            0,
        )
    };
    if required <= 0 {
        return None;
    }
    let mut wide = vec![0_u16; required as usize];
    // SAFETY: the same source is unchanged and wide has the requested size.
    let written = unsafe {
        multi_byte_to_wide_char(
            code_page,
            0x8,
            bytes.as_ptr(),
            length,
            wide.as_mut_ptr(),
            required,
        )
    };
    if written > 0 {
        return String::from_utf16(&wide[..written as usize]).ok();
    }
    None
}

#[derive(Default)]
pub struct Lines {
    pending: Vec<u8>,
}

impl Lines {
    /// A file being tailed may end temporarily in the middle of a Chinese
    /// character. Retain that fragment until the line is complete.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut result = Vec::new();
        let mut start = 0;
        for (end, byte) in self.pending.iter().enumerate() {
            if *byte == b'\n' {
                result.push(
                    decode(&self.pending[start..end])
                        .trim_end_matches('\r')
                        .to_string(),
                );
                start = end + 1;
            }
        }
        self.pending.drain(..start);
        result
    }

    pub fn finish(&mut self) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let text = decode(&self.pending).trim_end_matches('\r').to_string();
        self.pending.clear();
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_utf8_across_partial_character_reads() {
        let mut lines = Lines::default();
        let text = "正在链接\r\n".as_bytes();
        assert!(lines.push(&text[..2]).is_empty());
        assert_eq!(lines.push(&text[2..]), vec!["正在链接"]);
        assert!(lines.finish().is_none());
    }

    #[test]
    fn flushes_final_line_without_newline() {
        let mut lines = Lines::default();
        assert_eq!(lines.push(b"first\r\nlast"), vec!["first"]);
        assert_eq!(lines.finish().as_deref(), Some("last"));
    }

    #[cfg(windows)]
    #[test]
    fn decodes_chinese_linker_bytes_without_replacement_characters() {
        // Decode with the known code page independently of the test host's locale.
        let bytes = [0xd5, 0xfd, 0xd4, 0xda, 0xb4, 0xb4, 0xbd, 0xa8, 0xbf, 0xe2];
        assert_eq!(decode_code_page(&bytes, 936).as_deref(), Some("正在创建库"));
    }
}
