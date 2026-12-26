//! Read-only installation discovery. Never launch a client or read its credentials.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub fn canonical_id(id: &str) -> &str {
    match id {
        "codex-cli" => "codex",
        "claude-code" => "claude",
        "cursor-cli" => "cursor",
        _ => id,
    }
}

pub fn manual_locations(
    settings: &serde_json::Map<String, serde_json::Value>,
    isolated_root: Option<&Path>,
) -> BTreeMap<String, PathBuf> {
    settings
        .get("clientInstallationLocations")
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flatten()
        .map(|(id, value)| {
            let path = PathBuf::from(value.as_str().unwrap_or(""));
            let allowed = isolated_root.is_none_or(|root| {
                path.canonicalize()
                    .ok()
                    .zip(root.canonicalize().ok())
                    .is_some_and(|(path, root)| path.starts_with(root))
            });
            (id.clone(), if allowed { path } else { PathBuf::new() })
        })
        .collect()
}

pub struct Discovery {
    bins: Vec<PathBuf>,
    apps: Vec<PathBuf>,
    extensions: Vec<PathBuf>,
    packages: Vec<(String, PathBuf)>,
    manual_locations: BTreeMap<String, PathBuf>,
    /// Lowercase entry names, read once per detection. `None` means unreadable.
    listings: Mutex<HashMap<PathBuf, Option<HashSet<String>>>>,
}

// Installers may use any drive. Only inspect registered installation locations;
// executable checks below still establish which product is actually present.
#[cfg(windows)]
fn windows_install_roots() -> Vec<PathBuf> {
    use windows::{
        core::{PCWSTR, PWSTR},
        Win32::{Foundation::ERROR_NO_MORE_ITEMS, System::Registry::*},
    };
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn value(key: HKEY, name: &str) -> Option<String> {
        let name = wide(name);
        let mut data = vec![0u16; 32768];
        let mut size = (data.len() * 2) as u32;
        let result = unsafe {
            RegGetValueW(
                key,
                None,
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        result.ok().ok()?;
        Some(
            String::from_utf16_lossy(&data[..size as usize / 2])
                .trim_end_matches('\0')
                .to_owned(),
        )
    }
    let mut roots = vec![];
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for branch in [
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            r"Software\Microsoft\Windows\CurrentVersion\App Paths",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths",
        ] {
            let name = wide(branch);
            let mut key = HKEY::default();
            if unsafe { RegOpenKeyExW(hive, PCWSTR(name.as_ptr()), None, KEY_READ, &mut key) }
                .is_err()
            {
                continue;
            }
            for index in 0..4096 {
                let mut name = vec![0u16; 1024];
                let mut length = name.len() as u32;
                let status = unsafe {
                    RegEnumKeyExW(
                        key,
                        index,
                        Some(PWSTR(name.as_mut_ptr())),
                        &mut length,
                        None,
                        None,
                        None,
                        None,
                    )
                };
                if status == ERROR_NO_MORE_ITEMS {
                    break;
                }
                if status.is_err() {
                    continue;
                }
                let mut entry = HKEY::default();
                if unsafe { RegOpenKeyExW(key, PCWSTR(name.as_ptr()), None, KEY_READ, &mut entry) }
                    .is_err()
                {
                    continue;
                }
                if let Some(location) = value(entry, "InstallLocation").filter(|s| !s.is_empty()) {
                    roots.push(PathBuf::from(location.trim_matches('"')));
                }
                if branch.ends_with("App Paths") {
                    if let Some(program) = value(entry, "") {
                        if let Some(parent) = Path::new(program.trim().trim_matches('"')).parent() {
                            roots.push(parent.to_path_buf());
                        }
                    }
                }
                if let Some(icon) = value(entry, "DisplayIcon") {
                    let icon = icon
                        .rsplit_once(',')
                        .filter(|(_, index)| index.trim().parse::<i32>().is_ok())
                        .map_or(icon.as_str(), |(path, _)| path);
                    if let Some(parent) = Path::new(icon.trim_matches('"')).parent() {
                        roots.push(parent.to_path_buf());
                    }
                }
                unsafe {
                    let _ = RegCloseKey(entry);
                }
            }
            unsafe {
                let _ = RegCloseKey(key);
            }
        }
    }
    roots.retain(|root| root.is_absolute());
    roots.sort();
    roots.dedup();
    roots
}

fn package_client(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "openai.codex" | "openai.chatgpt-desktop" | "openai.chatgpt" => Some("codex"),
        "claude" | "anthropic.claude" => Some("claude"),
        _ => None,
    }
}

/// Current-user registration is authoritative; cached package data is not an installation.
#[cfg(windows)]
fn windows_packages() -> windows_core::Result<Vec<(String, PathBuf)>> {
    use windows::{
        core::{w, PCWSTR, PWSTR},
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS},
            Storage::Packaging::Appx::{
                GetPackagePathByFullName, GetPackagesByPackageFamily, PackageFamilyNameFromFullName,
            },
            System::Registry::{
                RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
            },
        },
    };
    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
    let mut handle = HKEY::default();
    let opened = unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages"), None, KEY_READ, &mut handle)
    };
    if opened == ERROR_FILE_NOT_FOUND {
        return Ok(vec![]);
    }
    opened.ok()?;
    let key = Key(handle);
    let mut rows = vec![];
    let mut families = std::collections::HashSet::new();
    for index in 0..4096 {
        let mut name = vec![0u16; 1024];
        let mut length = name.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        status.ok()?;
        let full_name = String::from_utf16_lossy(&name[..length as usize]);
        let identity = full_name.split('_').next().unwrap_or("");
        if package_client(identity).is_none() {
            continue;
        }
        let mut family = vec![0u16; 1024];
        let mut family_length = family.len() as u32;
        if unsafe {
            PackageFamilyNameFromFullName(
                PCWSTR(name.as_ptr()),
                &mut family_length,
                Some(PWSTR(family.as_mut_ptr())),
            )
        }
        .is_err()
        {
            continue;
        }
        if !families.insert(family.clone()) {
            continue;
        }
        // This native query is restricted to the current user's registration.
        // https://learn.microsoft.com/windows/win32/api/appmodel/nf-appmodel-getpackagesbypackagefamily
        let mut count = 0;
        let mut buffer_length = 0;
        let query = unsafe {
            GetPackagesByPackageFamily(
                PCWSTR(family.as_ptr()),
                &mut count,
                None,
                &mut buffer_length,
                None,
            )
        };
        if query != ERROR_INSUFFICIENT_BUFFER
            || count == 0
            || count > 256
            || buffer_length > 1024 * 1024
        {
            continue;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buffer = vec![0u16; buffer_length as usize];
        if unsafe {
            GetPackagesByPackageFamily(
                PCWSTR(family.as_ptr()),
                &mut count,
                Some(names.as_mut_ptr()),
                &mut buffer_length,
                Some(PWSTR(buffer.as_mut_ptr())),
            )
        }
        .is_err()
        {
            continue;
        }
        for name in names.iter().take(count as usize) {
            let mut path_length = 0;
            if unsafe { GetPackagePathByFullName(PCWSTR(name.0), &mut path_length, None) }
                != ERROR_INSUFFICIENT_BUFFER
                || path_length == 0
                || path_length > 32768
            {
                continue;
            }
            let mut path = vec![0u16; path_length as usize];
            if unsafe {
                GetPackagePathByFullName(
                    PCWSTR(name.0),
                    &mut path_length,
                    Some(PWSTR(path.as_mut_ptr())),
                )
            }
            .is_ok()
            {
                rows.push((
                    identity.to_owned(),
                    PathBuf::from(String::from_utf16_lossy(
                        &path[..path_length.saturating_sub(1) as usize],
                    )),
                ));
            }
        }
    }
    Ok(rows)
}

fn directories(path: &Path, limit: usize) -> Vec<PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .take(limit)
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect()
}

/// Children whose own contents are checked next; no directory check needed.
fn entries(path: &Path, limit: usize) -> Vec<PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .take(limit)
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect()
}

fn executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexCandidate {
    pub path: PathBuf,
    pub source: &'static str,
}

fn runnable_binary(path: &Path) -> bool {
    executable(path) && fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
}

fn normalized_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        raw.to_ascii_lowercase()
    } else {
        raw
    }
}

fn is_windowsapps_alias_dir(dir: &Path) -> bool {
    cfg!(windows) && normalized_key(dir).contains("/microsoft/windowsapps")
}

fn is_appdata_codex_bin(dir: &Path) -> bool {
    cfg!(windows) && normalized_key(dir).contains("/openai/codex/bin")
}

fn npm_vendor_codex_binaries(bin_dir: &Path) -> Vec<PathBuf> {
    if cfg!(windows) {
        let arches: &[(&str, &str)] = if cfg!(target_arch = "aarch64") {
            &[
                ("arm64", "aarch64-pc-windows-msvc"),
                ("x64", "x86_64-pc-windows-msvc"),
            ]
        } else {
            &[
                ("x64", "x86_64-pc-windows-msvc"),
                ("arm64", "aarch64-pc-windows-msvc"),
            ]
        };
        let mut found = vec![];
        let modules = bin_dir.join("node_modules/@openai");
        if !modules.is_dir() {
            return found;
        }
        for (arch, triple) in arches {
            found.push(modules.join("codex/node_modules/@openai").join(format!(
                "codex-win32-{arch}/vendor/{triple}/codex/codex.exe"
            )));
            found.push(modules.join(format!(
                "codex-win32-{arch}/vendor/{triple}/codex/codex.exe"
            )));
        }
        return found;
    }
    if cfg!(target_os = "macos") {
        let arches: &[(&str, &str)] = if cfg!(target_arch = "aarch64") {
            &[
                ("arm64", "aarch64-apple-darwin"),
                ("x64", "x86_64-apple-darwin"),
            ]
        } else {
            &[
                ("x64", "x86_64-apple-darwin"),
                ("arm64", "aarch64-apple-darwin"),
            ]
        };
        let mut module_roots = vec![bin_dir.join("node_modules/@openai")];
        if bin_dir.file_name().is_some_and(|n| n == "bin") {
            if let Some(parent) = bin_dir.parent() {
                module_roots.push(parent.join("lib/node_modules/@openai"));
            }
        }
        let mut found = vec![];
        for modules in module_roots {
            if !modules.is_dir() {
                continue;
            }
            for (arch, triple) in arches {
                found.push(
                    modules
                        .join("codex/node_modules/@openai")
                        .join(format!("codex-darwin-{arch}/vendor/{triple}/codex/codex")),
                );
                found
                    .push(modules.join(format!("codex-darwin-{arch}/vendor/{triple}/codex/codex")));
            }
        }
        return found;
    }
    vec![]
}

fn modified_time(path: &Path) -> std::time::SystemTime {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .unwrap_or(std::time::UNIX_EPOCH)
}

fn codex_bundle_identity(path: &Path) -> bool {
    if !fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() <= 256 * 1024)
    {
        return false;
    }
    // Validate both XML and binary plists with the same native consumer parser.
    // The guard applies only to macOS bundles; executable discovery is separate.
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
            .arg(path)
            .output()
            .is_ok_and(|output| output.status.success() && output.stdout == b"com.openai.codex\n")
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

impl Discovery {
    /// Returns false only when one listing of `dir` proves `name` is absent.
    /// Candidates that may exist still go through the normal file checks.
    fn may_contain(&self, dir: &Path, name: &str) -> bool {
        let Ok(mut listings) = self.listings.lock() else {
            return true;
        };
        let names = listings
            .entry(dir.to_path_buf())
            .or_insert_with(|| match fs::read_dir(dir) {
                Ok(rows) => Some(
                    rows.filter_map(|entry| entry.ok())
                        .map(|entry| entry.file_name().to_string_lossy().to_lowercase())
                        .collect(),
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(HashSet::new()),
                Err(_) => None,
            });
        names
            .as_ref()
            .is_none_or(|names| names.contains(&name.to_lowercase()))
    }
    #[cfg(all(test, windows))]
    fn real_system_summary() -> serde_json::Value {
        let started = std::time::Instant::now();
        let discovery = Self::system();
        let inventory_ms = started.elapsed().as_millis();
        let catalog: serde_json::Value =
            serde_json::from_str(crate::embedded_assets::clients().unwrap()).unwrap();
        let clients:Vec<_>=catalog.as_array().unwrap().iter().map(|row| {
            let clock=std::time::Instant::now();let id=row["id"].as_str().unwrap();
            let installed=discovery.installed(id);let manageable=row["modelManagement"]==true&&discovery.management_supported(id);
            serde_json::json!({"id":id,"installed":installed,"modelManagement":manageable,"elapsedMs":clock.elapsed().as_millis()})
        }).collect();
        serde_json::json!({"inventoryMs":inventory_ms,"totalMs":started.elapsed().as_millis(),"codex":discovery.installed("codex"),"claude":discovery.installed("claude"),"clients":clients})
    }
    pub fn with_manual_locations(mut self, locations: BTreeMap<String, PathBuf>) -> Self {
        self.manual_locations = locations;
        self
    }
    /// A user-selected installation folder is inspected without launching it.
    pub fn for_location(location: &Path) -> Self {
        let mut discovery = Self {
            bins: vec![],
            apps: vec![],
            extensions: vec![],
            packages: vec![],
            manual_locations: BTreeMap::new(),
            listings: Default::default(),
        };
        if !location.is_absolute() || !location.is_dir() {
            return discovery;
        }
        discovery
            .bins
            .extend([location.to_path_buf(), location.join("bin")]);
        discovery.apps.push(location.to_path_buf());
        discovery.extensions.push(location.to_path_buf());
        // A selected .app or extension folder needs its containing catalog root.
        if location.extension().is_some_and(|ext| ext == "app") {
            if let Some(parent) = location.parent() {
                discovery.apps.push(parent.to_path_buf());
            }
        }
        discovery
    }
    pub fn management_supported(&self, id: &str) -> bool {
        if let Some(location) = self.manual_locations.get(canonical_id(id)) {
            return Self::for_location(location).management_supported(id);
        }
        if id == "cline" {
            if self.bins.iter().any(|dir| {
                ["cline", "cline.exe", "cline.cmd", "cline.bat"]
                    .iter()
                    .any(|name| executable(&dir.join(name)))
            }) {
                return true;
            }
            return self.extensions.iter().any(|dir| {
                // Read only Cline's own folders, named as in `installed`.
                entries(dir, 512)
                    .iter()
                    .filter(|extension| {
                        let name = extension.file_name().unwrap_or_default().to_string_lossy();
                        name.starts_with("saoudrizwan.claude-dev-")
                            || name.starts_with("cline.cline-")
                    })
                    .chain(std::iter::once(dir))
                    .any(|extension| {
                        fs::read_to_string(extension.join("package.json"))
                            .ok()
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                            .is_some_and(|v| {
                                (v["name"] == "claude-dev" || v["name"] == "cline")
                                    && v["version"]
                                        .as_str()
                                        .and_then(|s| s.split('.').next())
                                        .and_then(|s| s.parse::<u32>().ok())
                                        .is_some_and(|major| major >= 4)
                            })
                    })
            });
        }
        if id != "vscode" {
            return true;
        }
        self.apps.iter().any(|root| {
            let mut bases = vec![root.clone()];
            if self.may_contain(root, "Microsoft VS Code") {
                bases.push(root.join("Microsoft VS Code"));
            }
            for base in bases.clone() {
                // Check the name before the directory to avoid a stat per entry.
                bases.extend(
                    entries(&base, 64)
                        .into_iter()
                        .filter(|dir| {
                            dir.file_name().is_some_and(|name| {
                                let name = name.to_string_lossy();
                                name.len() >= 8 && name.chars().all(|c| c.is_ascii_hexdigit())
                            })
                        })
                        .filter(|dir| dir.is_dir()),
                );
            }
            let mut packages: Vec<_> = bases
                .into_iter()
                .map(|base| base.join("resources/app/package.json"))
                .collect();
            packages.push(root.join("Visual Studio Code.app/Contents/Resources/app/package.json"));
            packages.iter().any(|path| {
                let identity = path
                    .parent()
                    .and_then(|dir| fs::read_to_string(dir.join("product.json")).ok())
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
                if !identity.is_some_and(|v| {
                    v["applicationName"] == "code"
                        && (v["nameShort"] == "Code" || v["nameShort"] == "Visual Studio Code")
                }) {
                    return false;
                }
                fs::read_to_string(path)
                    .ok()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                    .and_then(|v| v["version"].as_str().map(str::to_owned))
                    .is_some_and(|version| {
                        let mut parts = version
                            .split('.')
                            .filter_map(|part| part.parse::<u32>().ok());
                        let major = parts.next().unwrap_or(0);
                        let minor = parts.next().unwrap_or(0);
                        major > 1 || major == 1 && minor >= 122
                    })
            })
        })
    }
    pub fn for_home(home: &Path) -> Self {
        Self::in_home(home)
    }
    pub fn system() -> Self {
        let home = if cfg!(windows) {
            env::var_os("USERPROFILE").or_else(|| env::var_os("HOME"))
        } else {
            env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"))
        }
        .map(PathBuf::from)
        .unwrap_or_default();
        let mut discovery = Self::in_home(&home);
        #[cfg(windows)]
        {
            discovery.packages = windows_packages().unwrap_or_default();
            let roots = windows_install_roots();
            discovery.bins.extend(roots.iter().cloned());
            discovery.apps.extend(roots);
        }
        discovery.bins.extend(
            env::var_os("PATH")
                .into_iter()
                .flat_map(|path| env::split_paths(&path).collect::<Vec<_>>())
                .filter(|path| path.is_absolute()),
        );
        if cfg!(target_os = "macos") {
            discovery.apps.push(PathBuf::from("/Applications"));
        }
        if cfg!(unix) {
            discovery
                .bins
                .extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
            discovery.apps.push(PathBuf::from("/opt"));
        }
        for key in [
            "LOCALAPPDATA",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "APPDATA",
        ] {
            if let Some(root) = env::var_os(key).map(PathBuf::from) {
                discovery.apps.push(root.clone());
                discovery.apps.push(root.join("Programs"));
                discovery.bins.push(root.join("npm"));
            }
        }
        for key in [
            "NPM_CONFIG_PREFIX",
            "npm_config_prefix",
            "VOLTA_HOME",
            "MCODE_INSTALL_DIR",
        ] {
            if let Some(root) = env::var_os(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
            {
                discovery.bins.push(root.join("bin"));
                discovery.bins.push(root);
            }
        }
        if let Some(root) = env::var_os("NVM_DIR").map(PathBuf::from) {
            for version in directories(&root.join("versions/node"), 64) {
                discovery.bins.push(version.join("bin"));
            }
        }
        discovery
    }

    fn in_home(home: &Path) -> Self {
        let mut bins = [
            ".local/bin",
            ".npm-global/bin",
            ".cargo/bin",
            ".bun/bin",
            ".volta/bin",
            ".asdf/shims",
            ".grok/bin",
            ".kimi/bin",
            ".opencode/bin",
            ".minimax-code/bin",
            ".minimax-code",
            ".factory/bin",
            ".hermes/venv/bin",
            ".mimocode/bin",
            ".qoder/bin",
            ".omp/bin",
            ".dsh/bin",
        ]
        .map(|path| home.join(path))
        .to_vec();
        for root in [
            home.join(".nvm/versions/node"),
            home.join(".local/share/fnm/node-versions"),
            home.join(".fnm/node-versions"),
            home.join("Library/Application Support/fnm/node-versions"),
        ] {
            for version in directories(&root, 64) {
                bins.push(version.join("bin"));
                bins.push(version.join("installation/bin"));
            }
        }
        let mut apps = vec![home.join("Applications"), home.join(".local/share")];
        if cfg!(windows) {
            for root in [home.join("AppData/Local"), home.join("AppData/Roaming")] {
                apps.push(root.join("Programs"));
                apps.push(root.clone());
                bins.push(root.join("npm"));
            }
            let root = home.join("AppData/Local/OpenAI/Codex/bin");
            bins.push(root.clone());
            bins.extend(directories(&root, 64));
        }
        Self {
            bins,
            apps,
            packages: vec![],
            manual_locations: BTreeMap::new(),
            listings: Default::default(),
            extensions: [
                ".vscode/extensions",
                ".vscode-insiders/extensions",
                ".cursor/extensions",
                ".windsurf/extensions",
            ]
            .map(|path| home.join(path))
            .to_vec(),
        }
    }

    /// Locate all candidate native account interfaces shipped with the desktop app or CLI,
    /// ordered from most reliable user-space binaries to MSIX sandboxed resources.
    /// Never launch ChatGPT.exe/Codex.exe from the GUI root as an account helper.
    pub fn codex_executables(&self) -> Vec<CodexCandidate> {
        if let Some(location) = self.manual_locations.get("codex") {
            if location.is_file() {
                let mut manual = vec![];
                if let Some(parent) = location.parent() {
                    if cfg!(windows) && parent.join("resources").is_dir() {
                        for rel in ["resources/codex.exe", "resources/codex-cli/bin/codex.exe"] {
                            let helper = parent.join(rel);
                            if runnable_binary(&helper) {
                                manual.push(CodexCandidate {
                                    path: helper,
                                    source: "manual",
                                });
                            }
                        }
                    }
                }
                let file_name = location
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if manual.is_empty()
                    && matches!(file_name.as_str(), "codex.exe" | "codex")
                    && runnable_binary(location)
                {
                    manual.push(CodexCandidate {
                        path: location.clone(),
                        source: "manual",
                    });
                }
                return manual;
            }
            if cfg!(target_os = "macos")
                && location.is_dir()
                && location.extension().is_some_and(|ext| ext == "app")
            {
                let mut manual = vec![];
                if codex_bundle_identity(&location.join("Contents/Info.plist")) {
                    for rel in [
                        "Contents/Resources/codex-cli/bin/codex",
                        "Contents/Resources/codex",
                    ] {
                        let helper = location.join(rel);
                        if runnable_binary(&helper) {
                            manual.push(CodexCandidate {
                                path: helper,
                                source: "manual",
                            });
                        }
                    }
                }
                return manual;
            }
            return Self::for_location(location)
                .codex_executables()
                .into_iter()
                .map(|mut item| {
                    item.source = "manual";
                    item
                })
                .collect();
        }

        let name = if cfg!(windows) { "codex.exe" } else { "codex" };
        let mut raw_candidates: Vec<CodexCandidate> = vec![];

        // 1. User-space OpenAI Codex managed bins (newest binary first).
        let mut appdata_bins: Vec<PathBuf> = self
            .bins
            .iter()
            .filter(|dir| is_appdata_codex_bin(dir))
            .map(|dir| dir.join(name))
            .filter(|path| runnable_binary(path))
            .collect();
        appdata_bins.sort_by_key(|b| std::cmp::Reverse(modified_time(b)));
        raw_candidates.extend(appdata_bins.into_iter().map(|path| CodexCandidate {
            path,
            source: "appdata-codex-bin",
        }));

        // 2. Native binaries inside global npm `@openai/codex` installations.
        for dir in &self.bins {
            for path in npm_vendor_codex_binaries(dir) {
                raw_candidates.push(CodexCandidate {
                    path,
                    source: "npm-vendor",
                });
            }
        }

        // 3. Regular PATH / CLI bin directories (skipping WindowsApps execution aliases and Electron GUI roots).
        for dir in &self.bins {
            if is_appdata_codex_bin(dir)
                || is_windowsapps_alias_dir(dir)
                || (cfg!(windows) && dir.join("resources").is_dir())
            {
                continue;
            }
            raw_candidates.push(CodexCandidate {
                path: dir.join(name),
                source: "path-bin",
            });
        }

        // 4. Desktop application installations outside MSIX WindowsApps.
        for root in &self.apps {
            if ["ChatGPT.exe", "Codex.exe"]
                .iter()
                .any(|exe_name| executable(&root.join(exe_name)))
            {
                raw_candidates.push(CodexCandidate {
                    path: root.join("resources/codex.exe"),
                    source: "desktop-app",
                });
                raw_candidates.push(CodexCandidate {
                    path: root.join("resources/codex-cli/bin/codex.exe"),
                    source: "desktop-app",
                });
            }
            for app in ["Codex", "ChatGPT"] {
                let bundle = root.join(format!("{app}.app"));
                if codex_bundle_identity(&bundle.join("Contents/Info.plist")) {
                    raw_candidates.push(CodexCandidate {
                        path: bundle.join("Contents/Resources/codex-cli/bin/codex"),
                        source: "desktop-app",
                    });
                    raw_candidates.push(CodexCandidate {
                        path: bundle.join("Contents/Resources/codex"),
                        source: "desktop-app",
                    });
                }
                for folder in [root.join(app), root.join("OpenAI").join(app)] {
                    raw_candidates.push(CodexCandidate {
                        path: folder.join("resources/codex.exe"),
                        source: "desktop-app",
                    });
                    raw_candidates.push(CodexCandidate {
                        path: folder.join("resources/codex-cli/bin/codex.exe"),
                        source: "desktop-app",
                    });
                }
            }
        }

        // 5. MSIX WindowsApps desktop packages (newest package path first).
        let mut codex_packages: Vec<&PathBuf> = self
            .packages
            .iter()
            .filter(|(pkg_name, _)| package_client(pkg_name) == Some("codex"))
            .map(|(_, root)| root)
            .collect();
        codex_packages.sort_by(|a, b| b.cmp(a));
        for root in codex_packages {
            for base in [root.join("app"), root.clone()] {
                raw_candidates.push(CodexCandidate {
                    path: base.join("resources/codex.exe"),
                    source: "windowsapps-msix",
                });
                raw_candidates.push(CodexCandidate {
                    path: base.join("resources/codex-cli/bin/codex.exe"),
                    source: "windowsapps-msix",
                });
            }
        }

        let mut seen = HashSet::new();
        raw_candidates
            .into_iter()
            .filter(|candidate| runnable_binary(&candidate.path))
            .filter(|candidate| seen.insert(normalized_key(&candidate.path)))
            .collect()
    }

    /// Locate the highest-priority native account interface shipped with the desktop app or CLI.
    #[cfg(test)]
    pub fn codex_executable(&self) -> Option<PathBuf> {
        self.codex_executables().into_iter().next().map(|c| c.path)
    }

    pub fn installed(&self, id: &str) -> bool {
        if let Some(location) = self.manual_locations.get(canonical_id(id)) {
            return Self::for_location(location).installed(id);
        }
        let (apps, commands): (&[&str], &[&str]) = match canonical_id(id) {
            "codex" => (&["ChatGPT", "Codex"], &["codex"]),
            "claude" => (&["Claude", "AnthropicClaude"], &["claude"]),
            "deepseek-harness" => (&["DeepSeek Harness", "DSH"], &["dsh"]),
            "zcode" => (&["ZCode"], &["zcode"]),
            "kimi-code" => (&["Kimi Code"], &["kimi"]),
            // The desktop app ships as "MiniMax Agent" (global) and "MiniMax" (China).
            "minimax-code" => (&["MiniMax Code", "MiniMax Agent", "MiniMax"], &["mcode"]),
            "gemini-cli" => (&[], &["gemini"]),
            "qwen-code" => (&["Qwen Code", "Qwen Code Desktop"], &["qwen"]),
            "grok-build" => (&[], &["grok"]),
            "cursor" => (&["Cursor"], &["cursor", "cursor-agent"]),
            "pi" => (&[], &["pi"]),
            "oh-my-pi" => (&[], &["omp"]),
            "crush" => (&[], &["crush"]),
            "qoder" => (&["Qoder"], &["qoder", "qodercli"]),
            "droid" => (&[], &["droid"]),
            "copilot-cli" => (&[], &["copilot"]),
            "mimo-code" => (&["MiMo Code", "Xiaomi MiMo"], &["mimo", "mimocode"]),
            "workbuddy" => (&["WorkBuddy"], &["workbuddy"]),
            "codebuddy-code" => (&[], &["codebuddy", "cbc"]),
            "hermes-agent" => (&[], &["hermes"]),
            "antigravity-cli" => (
                &["Antigravity", "Antigravity IDE", "Google Antigravity"],
                &["agy", "antigravity"],
            ),
            "openchamber" => (&["OpenChamber"], &["openchamber"]),
            "t3-code" => (&["T3 Code", "T3 Code (Alpha)"], &["t3code"]),
            "windsurf" => (&["Windsurf", "Devin"], &["windsurf"]),
            "vscode" => (&["Visual Studio Code", "Microsoft VS Code"], &["code"]),
            "zed" => (&["Zed"], &["zed"]),
            "trae" => (&["Trae", "TRAE"], &["trae"]),
            "opencode" => (&["OpenCode"], &["opencode"]),
            "cline" => (&[], &["cline"]),
            "goose" => (&["Goose"], &["goose"]),
            "cherry-studio" => (&["Cherry Studio"], &["cherry-studio"]),
            "ollama-app" => (&["Ollama"], &["ollama"]),
            "lmstudio-app" => (&["LM Studio"], &["lms"]),
            _ => return false,
        };
        if self.packages.iter().any(|(name, root)| {
            package_client(name) == Some(canonical_id(id))
                && apps.iter().any(|app| {
                    [root.clone(), root.join("app")]
                        .iter()
                        .any(|folder| executable(&folder.join(format!("{app}.exe"))))
                })
        }) {
            return true;
        }
        if self.bins.iter().any(|directory| {
            commands.iter().any(|command| {
                if cfg!(windows) {
                    [".exe", ".cmd", ".bat"].iter().any(|suffix| {
                        let name = format!("{command}{suffix}");
                        self.may_contain(directory, &name) && executable(&directory.join(name))
                    })
                } else {
                    self.may_contain(directory, command) && executable(&directory.join(command))
                }
            })
        }) {
            return true;
        }
        if self.apps.iter().any(|root| {
            // Registry roots already name the installation directory itself.
            if apps.iter().any(|name| {
                let file = format!("{name}.exe");
                self.may_contain(root, &file) && executable(&root.join(file))
            }) {
                return true;
            }
            apps.iter().any(|name| {
                if self.may_contain(root, &format!("{name}.app")) {
                    let bundle = root.join(format!("{name}.app/Contents/MacOS"));
                    let supported_bundle = !(bundle.is_dir()
                        && canonical_id(id) == "codex"
                        && *name == "ChatGPT"
                        && !codex_bundle_identity(&root.join("ChatGPT.app/Contents/Info.plist")));
                    // Only an actual macOS bundle has this identity contract.
                    // Keep Windows executable discovery until its own acceptance.
                    if supported_bundle
                        && fs::read_dir(bundle)
                            .into_iter()
                            .flatten()
                            .take(32)
                            .filter_map(|entry| entry.ok())
                            .any(|entry| executable(&entry.path()))
                    {
                        return true;
                    }
                }
                // Every remaining candidate lives under root/name.
                if !self.may_contain(root, name) {
                    return false;
                }
                let directory = root.join(name);
                if executable(&directory.join(format!("{name}.exe"))) {
                    return true;
                }
                // Electron installs on Windows often put the executable in app-<version>.
                if directories(&directory, 32).iter().any(|version| {
                    executable(&version.join(format!("{name}.exe")))
                        || commands
                            .iter()
                            .any(|command| executable(&version.join(format!("{command}.exe"))))
                }) {
                    return true;
                }
                commands.iter().any(|command| {
                    if cfg!(windows) {
                        [".exe", ".cmd", ".bat"]
                            .iter()
                            .any(|suffix| executable(&directory.join(format!("{command}{suffix}"))))
                    } else {
                        executable(&directory.join(command))
                            || executable(&directory.join("bin").join(command))
                    }
                })
            })
        }) {
            return true;
        }
        id == "cline"
            && self.extensions.iter().any(|root| {
                entries(root, 512)
                    .iter()
                    .chain(std::iter::once(root))
                    .any(|directory| {
                        let name = directory.file_name().unwrap_or_default().to_string_lossy();
                        (name.starts_with("saoudrizwan.claude-dev-")
                            || name.starts_with("cline.cline-"))
                            && directory.join("package.json").is_file()
                            && ["dist/extension.js", "extension.js"]
                                .iter()
                                .any(|path| directory.join(path).is_file())
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(windows)]
    #[ignore = "read-only inspection of this Windows user's registered clients"]
    fn real_windows_installations() {
        let summary = Discovery::real_system_summary();
        println!("{summary}");
        assert_eq!(summary["codex"], true);
        assert_eq!(summary["claude"], true);
    }
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).unwrap();
            let nonce: String = nonce.iter().map(|value| format!("{value:02x}")).collect();
            let root = env::temp_dir().join(format!(
                "xwx-client-discovery-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn file(&self, path: &str, runnable: bool) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "fixture").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(
                    &path,
                    fs::Permissions::from_mode(if runnable { 0o755 } else { 0o644 }),
                )
                .unwrap();
            }
            #[cfg(not(unix))]
            let _ = runnable;
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn manual_location_is_product_scoped_and_missing_choice_does_not_fall_back() {
        let f = Fixture::new();
        let command = if cfg!(windows) { "dsh.cmd" } else { "dsh" };
        f.file(&format!("custom install/{command}"), true);
        f.file(&format!(".local/bin/{command}"), true);
        let chosen = f.0.join("custom install");
        let discovery = Discovery::for_home(&f.0).with_manual_locations(BTreeMap::from([(
            "deepseek-harness".into(),
            chosen.clone(),
        )]));
        assert!(discovery.installed("deepseek-harness"));
        assert!(!Discovery::for_location(&chosen).installed("claude"));
        fs::remove_file(chosen.join(command)).unwrap();
        assert!(!discovery.installed("deepseek-harness"));
        assert!(Discovery::for_home(&f.0).installed("deepseek-harness"));
    }
    #[test]
    fn isolated_manual_locations_cannot_escape_the_fixture_root() {
        let f = Fixture::new();
        let settings = serde_json::json!({"clientInstallationLocations":{"deepseek-harness":f.0.parent().unwrap(),"vscode":f.0}});
        let locations = manual_locations(settings.as_object().unwrap(), Some(&f.0));
        assert!(locations["deepseek-harness"].as_os_str().is_empty());
        assert_eq!(locations["vscode"], f.0);
    }
    #[test]
    #[cfg(windows)]
    fn manual_desktop_location_reuses_the_native_codex_account_interface() {
        let f = Fixture::new();
        f.file("custom/Codex.exe", true);
        f.file("custom/resources/codex.exe", true);
        let discovery = Discovery::for_home(&f.0)
            .with_manual_locations(BTreeMap::from([("codex".into(), f.0.join("custom"))]));
        assert!(discovery.installed("codex-cli"));
        assert_eq!(
            discovery.codex_executable(),
            Some(f.0.join("custom/resources/codex.exe"))
        );
        fs::remove_file(f.0.join("custom/resources/codex.exe")).unwrap();
        assert_eq!(discovery.codex_executable(), None);
    }
    #[test]
    fn does_not_mistake_configuration_or_empty_bundle_for_installation() {
        let f = Fixture::new();
        f.file(".codex/config.toml", false);
        f.file("Applications/Cursor.app/Contents/Info.plist", false);
        let discovery = Discovery::in_home(&f.0);
        assert!(!discovery.installed("codex"));
        assert!(!discovery.installed("cursor"));
        f.file("Applications/Cursor.app/Contents/MacOS/Cursor", true);
        assert!(discovery.installed("cursor"));
    }
    #[test]
    fn vscode_versioned_installation_checks_product_identity_and_supported_version() {
        let f = Fixture::new();
        let base = f.0.join("custom-code");
        let app = base.join("7e7950df89/resources/app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("package.json"), r#"{"version":"1.126.0"}"#).unwrap();
        fs::write(
            app.join("product.json"),
            r#"{"applicationName":"code","nameShort":"Code"}"#,
        )
        .unwrap();
        let mut discovery = Discovery::in_home(&f.0);
        discovery.apps.push(base);
        assert!(discovery.management_supported("vscode"));
        fs::write(
            app.join("product.json"),
            r#"{"applicationName":"cursor","nameShort":"Cursor"}"#,
        )
        .unwrap();
        assert!(!discovery.management_supported("vscode"));
        fs::write(
            app.join("product.json"),
            r#"{"applicationName":"code","nameShort":"Code"}"#,
        )
        .unwrap();
        fs::write(app.join("package.json"), r#"{"version":"1.100.0"}"#).unwrap();
        assert!(!discovery.management_supported("vscode"));
    }
    #[test]
    fn finds_cli_without_gui_path_and_merges_cli_aliases() {
        let f = Fixture::new();
        f.file(
            if cfg!(windows) {
                ".local/bin/claude.cmd"
            } else {
                ".local/bin/claude"
            },
            true,
        );
        let discovery = Discovery::in_home(&f.0);
        assert!(discovery.installed("claude"));
        assert!(discovery.installed("claude-code"));
        assert!(!discovery.installed("codex"));
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn desktop_consumer_identity_distinguishes_legacy_chatgpt_and_renamed_codex() {
        let f = Fixture::new();
        f.file("Applications/ChatGPT.app/Contents/MacOS/ChatGPT", true);
        f.file("Applications/ChatGPT.app/Contents/Info.plist", false);
        let info = f.0.join("Applications/ChatGPT.app/Contents/Info.plist");
        fs::write(&info, "<plist><dict><key>CFBundleIdentifier</key><string>com.openai.chat</string></dict></plist>").unwrap();
        let discovery = Discovery::in_home(&f.0);
        assert!(!discovery.installed("codex"));
        assert!(!discovery.installed("codex-cli"));
        fs::write(&info, "<plist><dict><key>CFBundleIdentifier</key><string>com.openai.codex</string><key>CFBundleExecutable</key><string>ChatGPT</string></dict></plist>").unwrap();
        assert!(
            discovery.installed("codex"),
            "the currently renamed official Codex consumer remains manageable"
        );
        assert!(discovery.installed("codex-cli"));
        fs::write(&info, "<plist><dict><key>CFBundleIdentifier</key><string>com.openai.chat</string></dict></plist>").unwrap();
        f.file(
            if cfg!(windows) {
                "Applications/Codex/Codex.exe"
            } else {
                "Applications/Codex.app/Contents/MacOS/Codex"
            },
            true,
        );
        let refreshed = Discovery::in_home(&f.0);
        assert!(refreshed.installed("codex"));
        assert!(refreshed.installed("codex-cli"));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn macos_codex_executables_support_npm_vendor_and_manual_app_bundle() {
        let f = Fixture::new();
        f.file(
            ".npm-global/lib/node_modules/@openai/codex/node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/codex/codex",
            true,
        );
        f.file(".npm-global/bin/codex", true);
        let all = Discovery::in_home(&f.0).codex_executables();
        let sources: Vec<&str> = all.iter().map(|c| c.source).collect();
        assert_eq!(sources, vec!["npm-vendor", "path-bin"]);

        f.file("Applications/Codex Beta.app/Contents/Resources/codex", true);
        f.file("Applications/Codex Beta.app/Contents/Info.plist", false);
        fs::write(
            f.0.join("Applications/Codex Beta.app/Contents/Info.plist"),
            "<plist><dict><key>CFBundleIdentifier</key><string>com.openai.codex</string></dict></plist>",
        )
        .unwrap();
        let bundle = f.0.join("Applications/Codex Beta.app");
        let picked = Discovery::in_home(&f.0)
            .with_manual_locations(BTreeMap::from([("codex".into(), bundle)]))
            .codex_executables();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].source, "manual");
        assert_eq!(
            picked[0].path,
            f.0.join("Applications/Codex Beta.app/Contents/Resources/codex")
        );
    }

    #[test]
    fn non_macos_named_chatgpt_executable_does_not_require_a_mac_plist() {
        let f = Fixture::new();
        f.file("Applications/ChatGPT/ChatGPT.exe", true);
        assert!(Discovery::in_home(&f.0).installed("codex"));
    }

    #[test]
    fn registered_packages_require_a_matching_identity_and_executable() {
        let f = Fixture::new();
        let mut discovery = Discovery::in_home(&f.0);
        discovery
            .packages
            .push(("OpenAI.Codex".into(), f.0.join("msix/codex")));
        discovery
            .packages
            .push(("Claude".into(), f.0.join("msix/claude")));
        assert!(!discovery.installed("codex"));
        f.file("msix/codex/app/Codex.exe", true);
        f.file("msix/claude/app/Claude.exe", true);
        assert!(discovery.installed("codex-cli"));
        assert!(discovery.installed("claude-code"));
        discovery.packages[0].0 = "Unrelated.ChatGPT".into();
        assert!(!discovery.installed("codex"));
        discovery.packages.clear();
        assert!(
            !discovery.installed("claude"),
            "orphaned files without package registration must not count"
        );
    }

    #[test]
    fn account_helper_uses_registered_desktop_resources_and_never_the_gui() {
        let f = Fixture::new();
        let mut discovery = Discovery::in_home(&f.0);
        discovery
            .packages
            .push(("OpenAI.Codex".into(), f.0.join("msix/codex")));
        f.file("msix/codex/app/Codex.exe", true);
        assert!(discovery.installed("codex"));
        assert_eq!(discovery.codex_executable(), None);
        f.file("msix/codex/app/resources/codex.exe", true);
        assert_eq!(
            discovery.codex_executable(),
            Some(f.0.join("msix/codex/app/resources/codex.exe"))
        );
        discovery.packages[0].0 = "Unrelated.Codex".into();
        assert_eq!(discovery.codex_executable(), None);
    }

    #[test]
    #[cfg(windows)]
    fn prefers_user_space_and_npm_vendor_binaries_over_msix_and_skips_zero_byte_aliases() {
        let f = Fixture::new();
        f.file("AppData/Local/OpenAI/Codex/bin/v1/codex.exe", true);
        f.file(
            "AppData/Roaming/npm/node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/codex/codex.exe",
            true,
        );
        f.file("msix/codex/app/resources/codex.exe", true);
        // Simulate a 0-byte WindowsApps App Execution Alias in PATH.
        let alias = f.0.join("AppData/Local/Microsoft/WindowsApps/codex.exe");
        fs::create_dir_all(alias.parent().unwrap()).unwrap();
        fs::write(&alias, b"").unwrap();
        let mut discovery = Discovery::in_home(&f.0);
        discovery.bins.push(alias.parent().unwrap().to_path_buf());
        discovery
            .packages
            .push(("OpenAI.Codex".into(), f.0.join("msix/codex")));
        let all = discovery.codex_executables();
        let sources: Vec<&str> = all.iter().map(|c| c.source).collect();
        assert_eq!(
            sources,
            vec!["appdata-codex-bin", "npm-vendor", "windowsapps-msix"]
        );
        assert!(all.iter().all(|c| c.path != alias));
    }

    #[test]
    #[cfg(windows)]
    fn manual_codex_binary_file_is_accepted_directly() {
        let f = Fixture::new();
        f.file("portable-cli/codex.exe", true);
        let picked = f.0.join("portable-cli/codex.exe");
        let discovery = Discovery::for_home(&f.0)
            .with_manual_locations(BTreeMap::from([("codex".into(), picked.clone())]));
        assert_eq!(discovery.codex_executable(), Some(picked));
    }

    #[test]
    #[cfg(windows)]
    fn finds_windows_user_installs_and_bundled_cli_without_path() {
        let f = Fixture::new();
        f.file("AppData/Local/AnthropicClaude/app-1.2.3/claude.exe", true);
        f.file(
            "AppData/Local/OpenAI/Codex/bin/fixture-version/codex.exe",
            true,
        );
        let discovery = Discovery::in_home(&f.0);
        assert!(discovery.installed("claude"));
        assert!(discovery.installed("codex"));
        assert_eq!(
            discovery.codex_executable(),
            Some(f.0.join("AppData/Local/OpenAI/Codex/bin/fixture-version/codex.exe"))
        );
    }

    #[test]
    #[cfg(windows)]
    fn opt_in_current_user_package_discovery_without_path_or_config() {
        let Ok(expected) = env::var("XWX_NATIVE_TEST_SYSTEM_CLIENT") else {
            return;
        };
        let discovery = Discovery {
            bins: vec![],
            apps: vec![],
            extensions: vec![],
            packages: windows_packages().expect("read current-user package registration"),
            manual_locations: BTreeMap::new(),
            listings: Default::default(),
        };
        assert!(
            discovery.installed(&expected),
            "registered package executable must be detected without PATH or client settings"
        );
        if expected == "codex" {
            assert!(
                discovery.codex_executable().is_some(),
                "registered desktop must provide its native account helper without PATH"
            );
        }
    }

    #[test]
    fn invalid_consumer_plist_does_not_imply_managed_configuration() {
        let f = Fixture::new();
        f.file("Applications/ChatGPT.app/Contents/Info.plist", false);
        let info = f.0.join("Applications/ChatGPT.app/Contents/Info.plist");
        for content in ["broken plist", "<plist><dict><key>Other</key><string>com.openai.codex</string></dict></plist>", "<plist><dict><key>CFBundleIdentifier</key><string>com.openai.chat</string></dict></plist>"] {
            fs::write(&info, content).unwrap();
            assert!(!codex_bundle_identity(&info));
        }
    }

    #[test]
    fn finds_current_mimo_command_and_preserves_its_legacy_alias() {
        for command in ["mimo", "mimocode"] {
            let f = Fixture::new();
            f.file(
                &format!(
                    ".local/bin/{command}{}",
                    if cfg!(windows) { ".cmd" } else { "" }
                ),
                true,
            );
            assert!(Discovery::in_home(&f.0).installed("mimo-code"));
        }
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn binary_and_oversized_plists_follow_the_same_identity_contract() {
        let f = Fixture::new();
        f.file("Applications/ChatGPT.app/Contents/Info.plist", false);
        let path = f.0.join("Applications/ChatGPT.app/Contents/Info.plist");
        fs::write(&path, "<plist><dict><key>CFBundleIdentifier</key><string>com.openai.codex</string></dict></plist>").unwrap();
        assert!(std::process::Command::new("/usr/bin/plutil")
            .args(["-convert", "binary1"])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        assert!(codex_bundle_identity(&path));
        fs::write(&path, vec![b' '; 256 * 1024 + 1]).unwrap();
        assert!(!codex_bundle_identity(&path));
    }
    #[test]
    fn finds_antigravity_desktop_and_cli_installations() {
        let f = Fixture::new();
        f.file(".gemini/settings.json", false);
        assert!(!Discovery::in_home(&f.0).installed("antigravity-cli"));
        f.file(
            if cfg!(windows) {
                "Applications/Antigravity/Antigravity.exe"
            } else {
                "Applications/Antigravity.app/Contents/MacOS/Antigravity"
            },
            true,
        );
        assert!(Discovery::in_home(&f.0).installed("antigravity-cli"));

        let ide = Fixture::new();
        ide.file(
            if cfg!(windows) {
                "Applications/Antigravity IDE/Antigravity IDE.exe"
            } else {
                "Applications/Antigravity IDE.app/Contents/MacOS/Antigravity IDE"
            },
            true,
        );
        assert!(Discovery::in_home(&ide.0).installed("antigravity-cli"));

        let cli = Fixture::new();
        cli.file(
            if cfg!(windows) {
                ".local/bin/agy.cmd"
            } else {
                ".local/bin/agy"
            },
            true,
        );
        assert!(Discovery::in_home(&cli.0).installed("antigravity-cli"));
    }
    #[test]
    fn finds_qwen_desktop_without_a_separate_cli() {
        let f = Fixture::new();
        f.file(
            if cfg!(windows) {
                "Applications/Qwen Code Desktop/Qwen Code Desktop.exe"
            } else {
                "Applications/Qwen Code Desktop.app/Contents/MacOS/Qwen Code Desktop"
            },
            true,
        );
        let discovery = Discovery::in_home(&f.0);
        assert!(discovery.installed("qwen-code"));
        assert!(!discovery.installed("gemini-cli"));
    }
    #[test]
    fn finds_node_version_manager_and_rechecks_after_installation() {
        let f = Fixture::new();
        let discovery = Discovery::in_home(&f.0);
        assert!(!discovery.installed("gemini-cli"));
        f.file(
            if cfg!(windows) {
                ".nvm/versions/node/v22/bin/gemini.cmd"
            } else {
                ".nvm/versions/node/v22/bin/gemini"
            },
            true,
        );
        assert!(Discovery::in_home(&f.0).installed("gemini-cli"));
    }
    #[test]
    fn requires_extension_package_and_compiled_entry() {
        let f = Fixture::new();
        f.file(
            ".vscode/extensions/saoudrizwan.claude-dev-3.0/package.json",
            false,
        );
        let discovery = Discovery::in_home(&f.0);
        assert!(!discovery.installed("cline"));
        f.file(
            ".vscode/extensions/saoudrizwan.claude-dev-3.0/dist/extension.js",
            false,
        );
        assert!(discovery.installed("cline"));
    }
    #[test]
    fn cline_extension_management_checks_only_cline_folders() {
        let f = Fixture::new();
        let package = |folder: &str, body: &str| {
            let path =
                f.0.join(".vscode/extensions")
                    .join(folder)
                    .join("package.json");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        };
        package("other.tool-1.0", r#"{"name":"cline","version":"9.0.0"}"#);
        assert!(!Discovery::in_home(&f.0).management_supported("cline"));
        package(
            "saoudrizwan.claude-dev-3.0",
            r#"{"name":"claude-dev","version":"3.0.0"}"#,
        );
        assert!(!Discovery::in_home(&f.0).management_supported("cline"));
        package(
            "saoudrizwan.claude-dev-4.1",
            r#"{"name":"claude-dev","version":"4.1.0"}"#,
        );
        assert!(Discovery::in_home(&f.0).management_supported("cline"));
    }
    #[test]
    #[cfg(unix)]
    fn ignores_non_executable_files_and_broken_symlinks() {
        let f = Fixture::new();
        f.file(".local/bin/codex", false);
        std::os::unix::fs::symlink("/missing-client", f.0.join(".local/bin/grok")).unwrap();
        let discovery = Discovery::in_home(&f.0);
        assert!(!discovery.installed("codex"));
        assert!(!discovery.installed("grok-build"));
    }
}
