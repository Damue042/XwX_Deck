//! Cross-platform directory link helpers for single-source Skill syncing.
//! Unix creates relative symlinks; Windows tries true directory symlinks first
//! and falls back to NTFS directory junctions without spawning subprocesses.
use super::*;
use std::path::Component;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LinkKind {
    Symlink,
    #[cfg(windows)]
    Junction,
}

/// Returns true only for an actual symlink or Windows mount-point/symlink reparse point.
pub(super) fn is_dir_link(path: &Path, meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        if is_windows_reparse_point(meta) && fs::read_link(path).is_ok() {
            return true;
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
    false
}

/// Computes a clean relative path from `canonical(link_parent)` to `canonical(target)`.
/// Returns `None` when paths live on different Windows volumes or roots.
pub(super) fn relative_link_target(link_parent: &Path, target: &Path) -> Option<PathBuf> {
    let real_parent = fs::canonicalize(link_parent).ok()?;
    let real_target = fs::canonicalize(target).ok()?;
    let parent_clean = PathBuf::from(display_resolved_path(&real_parent));
    let target_clean = PathBuf::from(display_resolved_path(&real_target));
    let parent_parts: Vec<Component<'_>> = parent_clean.components().collect();
    let target_parts: Vec<Component<'_>> = target_clean.components().collect();

    let mut common = 0usize;
    while common < parent_parts.len() && common < target_parts.len() {
        let same = if cfg!(windows) {
            parent_parts[common]
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&target_parts[common].as_os_str().to_string_lossy())
        } else {
            parent_parts[common] == target_parts[common]
        };
        if !same {
            break;
        }
        common += 1;
    }
    if common == 0 {
        return None;
    }

    let mut relative = PathBuf::new();
    for _ in common..parent_parts.len() {
        relative.push("..");
    }
    for part in &target_parts[common..] {
        relative.push(part.as_os_str());
    }
    (!relative.as_os_str().is_empty()).then_some(relative)
}

/// Returns whether the volume backing `canonical_target_root` can host directory links.
/// Read-only check used during planning so unsupported filesystems (e.g. FAT32/exFAT)
/// plan ordinary copies directly instead of looping on runtime fallback.
pub(super) fn supports_dir_links(canonical_target_root: &Path) -> bool {
    #[cfg(unix)]
    {
        let _ = canonical_target_root;
        true
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetVolumeInformationW;

        let raw = canonical_target_root.to_string_lossy().replace('/', "\\");
        if raw.starts_with(r"\\?\UNC\")
            || raw.starts_with(r"\\?\unc\")
            || (raw.starts_with(r"\\") && !raw.starts_with(r"\\?\"))
        {
            return false;
        }
        let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        let Some(drive) = clean.get(..2) else {
            return true;
        };
        if !drive.as_bytes()[0].is_ascii_alphabetic() || drive.as_bytes()[1] != b':' {
            return true;
        }
        let volume_root = format!("{drive}\\");
        let wide_root: Vec<u16> = std::ffi::OsStr::new(&volume_root)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut fs_name = [0u16; 64];
        // SAFETY: `wide_root` is NUL-terminated and `fs_name` is a valid writable buffer.
        let ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(wide_root.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut fs_name),
            )
        };
        if ok.is_err() {
            return true;
        }
        let end = fs_name
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(fs_name.len());
        let name = String::from_utf16_lossy(&fs_name[..end]);
        matches!(name.to_ascii_uppercase().as_str(), "NTFS" | "REFS")
    }
}

/// Checks whether `link_path` is an existing directory link resolving to `expected_target`.
pub(super) fn dir_link_matches(link_path: &Path, expected_target: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(link_path) else {
        return false;
    };
    if !is_dir_link(link_path, &meta) {
        return false;
    }
    let Ok(actual_canon) = fs::canonicalize(link_path) else {
        return false;
    };
    let Ok(expected_canon) = fs::canonicalize(expected_target) else {
        return false;
    };
    canonical_paths_equal(&actual_canon, &expected_canon)
        && fs::metadata(&actual_canon).is_ok_and(|m| m.is_dir())
}

/// Creates a directory link at `link_path` pointing to `canonical_target`.
/// Fails cleanly without leaving partial state so callers can fall back to copying.
pub(super) fn create_dir_link(link_path: &Path, canonical_target: &Path) -> Result<LinkKind> {
    if !fs::metadata(canonical_target).is_ok_and(|m| m.is_dir()) {
        return Err("目标实体目录不存在，无法创建链接".into());
    }
    let link_parent = link_path.parent().ok_or("目标目录无效")?;
    #[cfg(unix)]
    {
        let target_arg = relative_link_target(link_parent, canonical_target)
            .unwrap_or_else(|| canonical_target.to_path_buf());
        std::os::unix::fs::symlink(&target_arg, link_path).map_err(err)?;
        Ok(LinkKind::Symlink)
    }
    #[cfg(windows)]
    {
        let resolved_display = PathBuf::from(display_resolved_path(canonical_target));
        let symlink_arg =
            relative_link_target(link_parent, canonical_target).unwrap_or(resolved_display);
        if std::os::windows::fs::symlink_dir(&symlink_arg, link_path).is_ok() {
            return Ok(LinkKind::Symlink);
        }
        create_windows_junction(link_path, canonical_target)?;
        Ok(LinkKind::Junction)
    }
}

/// Removes only the link/junction entry itself and never deletes the target directory's contents.
pub(super) fn remove_dir_link(link_path: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(link_path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(e)),
    };
    if !is_dir_link(link_path, &meta) {
        return Err("目标不是符号链接，未删除".into());
    }
    #[cfg(unix)]
    {
        fs::remove_file(link_path).map_err(err)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0010;
        if (meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY) != 0 {
            fs::remove_dir(link_path).map_err(err)
        } else {
            fs::remove_file(link_path).map_err(err)
        }
    }
}

#[cfg(windows)]
fn create_windows_junction(link_path: &Path, target: &Path) -> Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    const GENERIC_WRITE_ACCESS: u32 = 0x4000_0000;
    const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
    const OPEN_EXISTING_DISP: u32 = 3;
    const FILE_FLAGS_REPARSE_DIR: u32 = 0x0200_0000 | 0x0020_0000;
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const MAX_REPARSE_BUFFER: usize = 16 * 1024;
    const INVALID_HANDLE: *mut c_void = -1isize as *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: *mut c_void,
        ) -> *mut c_void;
        fn DeviceIoControl(
            h_device: *mut c_void,
            dw_io_control_code: u32,
            lp_in_buffer: *const c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
    }

    let resolved = fs::canonicalize(target).map_err(err)?;
    let raw = resolved.to_string_lossy().replace('/', "\\");
    if raw.starts_with(r"\\?\UNC\")
        || raw.starts_with(r"\\?\unc\")
        || (raw.starts_with(r"\\") && !raw.starts_with(r"\\?\"))
    {
        return Err("网络路径不支持目录联接".into());
    }
    let print_name = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let substitute_name = format!(r"\??\{print_name}");

    let sub_u16: Vec<u16> = std::ffi::OsStr::new(&substitute_name)
        .encode_wide()
        .collect();
    let print_u16: Vec<u16> = std::ffi::OsStr::new(print_name).encode_wide().collect();
    let sub_bytes = sub_u16.len() * 2;
    let print_bytes = print_u16.len() * 2;
    let reparse_data_len = 8 + sub_bytes + 2 + print_bytes + 2;
    let total_len = 8 + reparse_data_len;
    if total_len > MAX_REPARSE_BUFFER || reparse_data_len > u16::MAX as usize {
        return Err("目标路径过长，无法创建目录联接".into());
    }

    let mut buffer = Vec::with_capacity(total_len);
    buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend_from_slice(&(reparse_data_len as u16).to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&(sub_bytes as u16).to_le_bytes());
    buffer.extend_from_slice(&((sub_bytes + 2) as u16).to_le_bytes());
    buffer.extend_from_slice(&(print_bytes as u16).to_le_bytes());
    for code in sub_u16 {
        buffer.extend_from_slice(&code.to_le_bytes());
    }
    buffer.extend_from_slice(&0u16.to_le_bytes());
    for code in print_u16 {
        buffer.extend_from_slice(&code.to_le_bytes());
    }
    buffer.extend_from_slice(&0u16.to_le_bytes());

    fs::create_dir(link_path).map_err(err)?;
    let result = (|| -> Result<()> {
        let wide_link: Vec<u16> = link_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide_link` is NUL-terminated for the duration of `CreateFileW`.
        let raw_handle = unsafe {
            CreateFileW(
                wide_link.as_ptr(),
                GENERIC_WRITE_ACCESS,
                FILE_SHARE_ALL,
                std::ptr::null(),
                OPEN_EXISTING_DISP,
                FILE_FLAGS_REPARSE_DIR,
                std::ptr::null_mut(),
            )
        };
        if raw_handle.is_null() || raw_handle == INVALID_HANDLE {
            return Err(err(std::io::Error::last_os_error()));
        }
        // SAFETY: `raw_handle` is a valid OS file handle owned exclusively here.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw_handle) };
        let mut bytes_returned = 0u32;
        // SAFETY: `buffer` holds a valid `REPARSE_DATA_BUFFER` matching `total_len`.
        let ok = unsafe {
            DeviceIoControl(
                handle.as_raw_handle(),
                FSCTL_SET_REPARSE_POINT,
                buffer.as_ptr().cast(),
                buffer.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut bytes_returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_dir(link_path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_link_roundtrip_matches_and_removes_without_touching_target() {
        let root = std::env::temp_dir().join(format!(
            "xwx-sync-link-test-{}-{}",
            std::process::id(),
            millis()
        ));
        let _ = fs::remove_dir_all(&root);
        let canonical = root.join(".agents/skills/demo");
        let link_parent = root.join(".claude/skills");
        let link = link_parent.join("demo");
        fs::create_dir_all(&canonical).unwrap();
        fs::create_dir_all(&link_parent).unwrap();
        fs::write(canonical.join("SKILL.md"), "hello skill\n").unwrap();

        let kind = create_dir_link(&link, &canonical).unwrap();
        assert!(matches!(kind, LinkKind::Symlink) || cfg!(windows));
        let meta = fs::symlink_metadata(&link).unwrap();
        assert!(is_dir_link(&link, &meta));
        assert!(dir_link_matches(&link, &canonical));
        assert_eq!(
            fs::read_to_string(link.join("SKILL.md")).unwrap(),
            "hello skill\n"
        );

        remove_dir_link(&link).unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
        assert_eq!(
            fs::read_to_string(canonical.join("SKILL.md")).unwrap(),
            "hello skill\n"
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
