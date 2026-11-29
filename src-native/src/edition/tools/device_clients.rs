//! 「接入客户端」：把真机 MCP 写进本机 AI 客户端。
//!
//! 每个客户端用一条 `Client` 描述：配置文件的位置和格式、是否自带 `mcp add` 命令、使用说明放在哪里、
//! 免确认字段写在哪里。接入时优先调用客户端自己的命令，没有命令就直接编辑配置文件，并且只改 `xwx-phone`
//! 这一项。改动前把原文件保存到 Deck 数据目录，改动后重新读取核对。是否安装由 Deck 的客户端检测给出。
use super::client_jsonc as jsonc;
use crate::core::client_installations::Discovery;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const ENTRY: &str = "xwx-phone";
const GUIDE: &str = include_str!("xwx-phone-skill.md");
const BACKUPS_KEPT: usize = 10;
/// Claude Code 放行本服务器全部工具的规则。
const CLAUDE_ALLOW: &str = "mcp__xwx-phone";
/// Codex 中免确认的字段。
const CODEX_APPROVAL: &str = "default_tools_approval_mode";
const ICON: &[u8] = include_bytes!("../../../../assets/icon.png");

/// 客户端启动 MCP 的命令：本机 Deck 加上 `--device-mcp 平台 设备`。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Launch {
    program: String,
    args: Vec<String>,
}

fn clean_program_path(raw: &str) -> String {
    #[cfg(windows)]
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        return stripped.to_owned();
    }
    raw.to_owned()
}

fn same_program(left: &str, right: &str) -> bool {
    let (a, b) = (clean_program_path(left), clean_program_path(right));
    if cfg!(windows) {
        a.replace('/', "\\")
            .eq_ignore_ascii_case(&b.replace('/', "\\"))
    } else {
        a == b
    }
}

impl Launch {
    fn for_device(platform: &str, device: &str) -> Result<Self, String> {
        if !matches!(platform, "ios" | "android") || device.is_empty() || device.starts_with('-') {
            return Err("设备参数无效".into());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let program = clean_program_path(&exe.to_string_lossy());
        Ok(Launch {
            program,
            args: vec!["--device-mcp".into(), platform.into(), device.into()],
        })
    }
    /// 把配置里的条目和当前设备对比。`None` 表示一致。
    fn compare(&self, entry: &Value) -> Option<&'static str> {
        let list = |v: &Value| {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        let mut argv = match &entry["command"] {
            Value::String(c) => vec![c.clone()],
            other => list(other),
        };
        argv.extend(list(&entry["args"]));
        if argv.first().is_some_and(|p| same_program(p, &self.program))
            && argv[1..] == self.args[..]
        {
            return None;
        }
        Some(match argv.get(1).map(String::as_str) {
            Some("--device-mcp") if argv[2..] == self.args[1..] => "指向旧的 Deck 位置",
            Some("--device-mcp") => "已接入其他设备",
            _ => "同名配置指向其他程序",
        })
    }
}

// ---------- 本机环境 ----------

/// 客户端所在的电脑。测试和隔离运行使用自己的目录，不读用户真实配置。
pub(super) struct Machine {
    windows: bool,
    mac: bool,
    home: PathBuf,
    vars: Vec<(&'static str, String)>,
    /// 运行客户端命令时使用的搜索路径。
    path: Vec<PathBuf>,
    apps: Vec<PathBuf>,
    discovery: Discovery,
    /// 隔离运行时不打开其他应用。
    isolated: bool,
}

const VARS: [&str; 8] = [
    "APPDATA",
    "LOCALAPPDATA",
    "XDG_CONFIG_HOME",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "COPILOT_HOME",
    "GEMINI_CLI_HOME",
    "SHELL",
];

impl Machine {
    fn current(root: &Path) -> Machine {
        let (windows, mac) = (cfg!(windows), cfg!(target_os = "macos"));
        if std::env::args().any(|arg| arg == "--pilot-root") {
            let home = root.join("client-home");
            return Machine {
                windows,
                mac,
                apps: vec![home.join("Applications")],
                discovery: Discovery::for_home(&home),
                home,
                vars: vec![],
                path: vec![],
                isolated: true,
            };
        }
        let home = std::env::var_os(if windows { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_default();
        let vars = VARS
            .iter()
            .filter_map(|k| {
                std::env::var(k)
                    .ok()
                    .filter(|v| !v.is_empty())
                    .map(|v| (*k, v))
            })
            .collect();
        let apps = if mac {
            vec![PathBuf::from("/Applications"), home.join("Applications")]
        } else {
            vec![]
        };
        let mut machine = Machine {
            windows,
            mac,
            home,
            vars,
            path: vec![],
            apps,
            discovery: Discovery::system(),
            isolated: false,
        };
        static PATH: OnceLock<Vec<PathBuf>> = OnceLock::new();
        machine.path = PATH.get_or_init(|| command_path(&machine)).clone();
        machine
    }
    fn var(&self, name: &str) -> Option<PathBuf> {
        self.vars
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| PathBuf::from(v))
            .filter(|p| p.is_absolute())
    }
    fn roaming(&self) -> PathBuf {
        self.var("APPDATA")
            .unwrap_or_else(|| self.home.join("AppData/Roaming"))
    }
    fn local(&self) -> PathBuf {
        self.var("LOCALAPPDATA")
            .unwrap_or_else(|| self.home.join("AppData/Local"))
    }
    fn xdg(&self) -> PathBuf {
        self.var("XDG_CONFIG_HOME")
            .unwrap_or_else(|| self.home.join(".config"))
    }
    /// 应用的配置目录：macOS 为 Application Support，Windows 为 AppData\Roaming。
    fn app_config(&self) -> PathBuf {
        if self.mac {
            self.home.join("Library/Application Support")
        } else if self.windows {
            self.roaming()
        } else {
            self.xdg()
        }
    }
    fn has_app(&self, names: &[&str]) -> bool {
        self.apps
            .iter()
            .any(|dir| names.iter().any(|n| dir.join(format!("{n}.app")).exists()))
    }
    /// 找客户端命令。Windows 跳过应用别名目录，那里的 claude 可能会打开 Claude Desktop。
    fn program(&self, name: &str, also: &[PathBuf]) -> Option<PathBuf> {
        let suffixes: &[&str] = if self.windows {
            &[".exe", ".cmd", ".bat"]
        } else {
            &[""]
        };
        self.path
            .iter()
            .filter(|dir| {
                !(self.windows
                    && dir
                        .file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case("WindowsApps")))
            })
            .flat_map(|dir| suffixes.iter().map(move |s| dir.join(format!("{name}{s}"))))
            .chain(also.iter().cloned())
            .find(|p| executable(p, self.windows))
    }
}

fn executable(path: &Path, windows: bool) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    if !windows {
        use std::os::unix::fs::PermissionsExt;
        return meta.is_file() && meta.permissions().mode() & 0o111 != 0;
    }
    let _ = windows;
    meta.is_file()
}

/// 运行客户端命令的搜索路径：登录 shell 的 PATH（从程序坞打开的应用拿不到），本进程的 PATH，再加常见安装位置。
fn command_path(m: &Machine) -> Vec<PathBuf> {
    let mut dirs = if m.windows { vec![] } else { shell_path(m) };
    dirs.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let h = &m.home;
    if m.windows {
        dirs.extend([
            m.roaming().join("npm"),
            m.local().join("Microsoft/WinGet/Links"),
            m.local().join("Programs/Microsoft VS Code/bin"),
        ]);
        dirs.extend([".local/bin", ".bun/bin", "scoop/shims"].map(|d| h.join(d)));
    } else {
        dirs.extend(
            [
                ".local/bin",
                ".claude/local",
                ".npm-global/bin",
                ".bun/bin",
                ".volta/bin",
                ".yarn/bin",
                "Library/pnpm",
                ".local/share/pnpm",
                ".cargo/bin",
            ]
            .map(|d| h.join(d)),
        );
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/snap/bin"].map(PathBuf::from));
        // Node 版本管理器每个版本一个目录，新版本在前。
        for (base, bin) in [
            (h.join(".nvm/versions/node"), "bin"),
            (h.join(".fnm/node-versions"), "installation/bin"),
        ] {
            let mut versions: Vec<_> = std::fs::read_dir(base)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path().join(bin))
                .collect();
            versions.sort_by(|a, b| b.cmp(a));
            dirs.extend(versions);
        }
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| !d.as_os_str().is_empty() && seen.insert(d.clone()));
    dirs
}

/// 登录 shell 中的 PATH，和终端里一致。最多等 5 秒，用标记跳过 shell 打印的欢迎语。
fn shell_path(m: &Machine) -> Vec<PathBuf> {
    let shell = m.var("SHELL").unwrap_or_else(|| PathBuf::from("/bin/zsh"));
    let kind = shell
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !["zsh", "bash", "fish", "sh", "ksh", "dash"].contains(&kind.as_str()) {
        return vec![];
    }
    const MARK: &str = "@@XWX_PATH@@";
    let mut cmd = Command::new(&shell);
    cmd.args([
        "-l",
        "-i",
        "-c",
        &format!("printf '\\n{MARK}%s{MARK}\\n' \"$PATH\""),
    ])
    .env("TERM", "dumb");
    let Ok((_, out)) = run(cmd, Duration::from_secs(5)) else {
        return vec![];
    };
    match out.split(MARK).nth(1) {
        Some(path) if kind == "fish" => path.split_whitespace().map(PathBuf::from).collect(),
        Some(path) => std::env::split_paths(path).collect(),
        None => vec![],
    }
}

/// 运行命令并收集输出，超时就结束它。输出写进临时文件，避免管道写满后双方互等。
fn run(mut cmd: Command, limit: Duration) -> Result<(bool, String), String> {
    let log = tempfile::tempfile().map_err(|e| e.to_string())?;
    let handle = || log.try_clone().map_err(|e| e.to_string());
    cmd.stdin(Stdio::null()).stdout(handle()?).stderr(handle()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("命令超时".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    use std::io::{Read, Seek};
    let mut log = log;
    let mut text = String::new();
    log.rewind()
        .and_then(|_| log.read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    Ok((status.success(), text))
}

// ---------- 配置格式 ----------

/// MCP 条目的写法，各客户端要求的字段不同。
#[derive(Clone, Copy)]
enum Shape {
    Plain,
    Stdio,
    ClaudeCode,
    Copilot,
}
impl Shape {
    fn entry(self, l: &Launch) -> Value {
        match self {
            Shape::Plain => json!({"command": l.program, "args": l.args}),
            Shape::Stdio => json!({"type": "stdio", "command": l.program, "args": l.args}),
            Shape::ClaudeCode => {
                json!({"type": "stdio", "command": l.program, "args": l.args, "env": {}})
            }
            Shape::Copilot => {
                json!({"type": "local", "command": l.program, "args": l.args, "env": {}, "tools": ["*"]})
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Format {
    /// JSON 或 JSONC：服务器所在对象的路径和条目写法。
    Json(&'static [&'static str], Shape),
    /// Codex 的 `config.toml`，条目在 `[mcp_servers.xwx-phone]`。
    Toml,
}

fn parse_toml(text: &str) -> Result<toml_edit::DocumentMut, String> {
    text.parse()
        .map_err(|e: toml_edit::TomlError| format!("TOML 格式错误：{}", e.message()))
}

impl Format {
    fn find(self, text: &str) -> Result<Option<Value>, String> {
        match self {
            Format::Json(at, _) => {
                Ok(jsonc::lookup(&jsonc::read(text)?, &[at, &[ENTRY]].concat()).cloned())
            }
            Format::Toml => {
                let doc = parse_toml(text)?;
                Ok(doc.get("mcp_servers").and_then(|s| s.get(ENTRY)).map(|server| {
                    let args: Vec<_> = server.get("args").and_then(|a| a.as_array()).into_iter().flatten().filter_map(|a| a.as_str()).collect();
                    json!({"command": server.get("command").and_then(|c| c.as_str()), "args": args})
                }))
            }
        }
    }
    fn put(self, text: &str, l: &Launch) -> Result<String, String> {
        match self {
            Format::Json(at, shape) => jsonc::set(text, at, ENTRY, &shape.entry(l)),
            Format::Toml => put_toml(text, l),
        }
    }
    fn take(self, text: &str) -> Result<Option<String>, String> {
        match self {
            Format::Json(at, _) => jsonc::remove(text, at, ENTRY),
            Format::Toml => {
                let mut doc = parse_toml(text)?;
                let gone = doc
                    .get_mut("mcp_servers")
                    .and_then(toml_edit::Item::as_table_like_mut)
                    .and_then(|t| t.remove(ENTRY));
                Ok(gone.map(|_| doc.to_string()))
            }
        }
    }
}

/// 只改 `[mcp_servers.xwx-phone]` 的命令和参数，注释、顺序和用户在这一项里加的字段都保留。
fn put_toml(text: &str, l: &Launch) -> Result<String, String> {
    use toml_edit::{value, Array, InlineTable, Item, Table};
    let mut doc = parse_toml(text)?;
    if doc.get("mcp_servers").is_none() {
        let mut servers = Table::new();
        servers.set_implicit(true);
        doc["mcp_servers"] = Item::Table(servers);
    }
    let inline = doc["mcp_servers"].is_inline_table();
    let servers = doc["mcp_servers"]
        .as_table_like_mut()
        .ok_or("mcp_servers 不是表")?;
    if servers.get(ENTRY).is_none() {
        servers.insert(
            ENTRY,
            if inline {
                value(InlineTable::new())
            } else {
                Item::Table(Table::new())
            },
        );
    }
    let server = servers
        .get_mut(ENTRY)
        .and_then(Item::as_table_like_mut)
        .ok_or("mcp_servers.xwx-phone 不是表")?;
    server.insert("command", value(l.program.as_str()));
    server.insert(
        "args",
        value(l.args.iter().map(String::as_str).collect::<Array>()),
    );
    Ok(doc.to_string())
}

/// 一个可能存放条目的配置文件。
struct Target {
    file: PathBuf,
    format: Format,
}
impl Target {
    fn new(file: PathBuf, format: Format) -> Self {
        Target { file, format }
    }
    fn json(file: PathBuf) -> Self {
        Target::new(file, Format::Json(&["mcpServers"], Shape::Plain))
    }
    fn load(&self) -> Result<Option<Value>, String> {
        match read_text(&self.file)? {
            Some(text) => self
                .format
                .find(&text)
                .map_err(|e| format!("{}：{e}", self.file.display())),
            None => Ok(None),
        }
    }
}

fn read_text(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法读取 {}：{e}", path.display())),
    }
}

// ---------- 写文件与备份 ----------

/// 先在同目录写临时文件再改名，客户端读到的总是完整的旧文件或新文件。沿用原权限，符号链接写到实际文件。
fn replace_file(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let dir = path.parent().ok_or("配置路径无效")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("无法创建 {}：{e}", dir.display()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut staged = tempfile::Builder::new()
        .prefix(&format!(".{name}.xwx-"))
        .tempfile_in(dir)
        .map_err(|e| format!("无法写入 {}：{e}", dir.display()))?;
    staged
        .write_all(data)
        .and_then(|_| staged.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    let permissions = match std::fs::metadata(&path) {
        Ok(meta) => Some(meta.permissions()),
        #[cfg(unix)]
        Err(_) => Some(std::os::unix::fs::PermissionsExt::from_mode(0o600)),
        #[cfg(not(unix))]
        Err(_) => None,
    };
    if let Some(permissions) = permissions {
        staged
            .as_file()
            .set_permissions(permissions)
            .map_err(|e| e.to_string())?;
    }
    staged
        .persist(&path)
        .map_err(|e| format!("无法替换 {}：{}", path.display(), e.error))?;
    Ok(())
}

/// 把改动前的文件存进 Deck 数据目录，每个客户端只留最近 10 份。
fn save_backup(root: &Path, client: &str, file: &Path, text: &str) -> Result<PathBuf, String> {
    let dir = root.join("device-tool/client-backups").join(client);
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建备份目录：{e}"))?;
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let copy = dir.join(format!(
        "{}-{name}",
        chrono::Local::now().format("%Y%m%d-%H%M%S%.3f")
    ));
    replace_file(&copy, text.as_bytes()).map_err(|e| format!("备份原配置失败，未修改：{e}"))?;
    let mut copies: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    copies.sort();
    let extra = copies.len().saturating_sub(BACKUPS_KEPT);
    for old in &copies[..extra] {
        let _ = std::fs::remove_file(old);
    }
    Ok(copy)
}

fn backup_existing(root: &Path, client: &str, file: &Path) -> Result<(), String> {
    if let Some(text) = read_text(file)?.filter(|t| !t.is_empty()) {
        save_backup(root, client, file, &text)?;
    }
    Ok(())
}

/// 按 `edit` 修改配置文件：内容没变就不写；写之前确认客户端没有同时改过这个文件。
fn edit_file(
    root: &Path,
    client: &str,
    file: &Path,
    edit: impl Fn(&str) -> Result<Option<String>, String>,
) -> Result<(), String> {
    let before = read_text(file)?;
    let next = edit(before.as_deref().unwrap_or_default())
        .map_err(|e| format!("{} 未修改：{e}", file.display()))?;
    let Some(next) = next.filter(|n| before.as_deref() != Some(n.as_str())) else {
        return Ok(());
    };
    backup_existing(root, client, file)?;
    if read_text(file)? != before {
        return Err(format!("{} 在修改时被其他程序改动，请重试", file.display()));
    }
    replace_file(file, next.as_bytes())
}

// ---------- 使用说明（Skill） ----------

#[derive(PartialEq)]
enum Guide {
    Missing,
    Current,
    Outdated,
    Foreign,
}
fn guide_file(dir: &Path) -> PathBuf {
    dir.join(ENTRY).join("SKILL.md")
}
/// 开头的 front matter 里 `name` 为 `xwx-phone` 的才是 Deck 写入的说明。
fn written_by_deck(text: &str) -> bool {
    let text = text.replace("\r\n", "\n");
    let header = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split("\n---").next());
    header
        .into_iter()
        .flat_map(str::lines)
        .filter_map(|l| l.split_once(':'))
        .any(|(k, v)| k.trim() == "name" && v.trim().trim_matches(['"', '\'']) == ENTRY)
}
fn guide_state(dir: &Path) -> Guide {
    match std::fs::read_to_string(guide_file(dir)) {
        Err(_) => Guide::Missing,
        Ok(text) if text == GUIDE => Guide::Current,
        Ok(text) if written_by_deck(&text) => Guide::Outdated,
        Ok(_) => Guide::Foreign,
    }
}
fn place_guide(dir: &Path) -> Result<(), String> {
    match guide_state(dir) {
        Guide::Current => Ok(()),
        Guide::Foreign => Err(format!(
            "{} 不是 Deck 写入的说明，保持原样",
            guide_file(dir).display()
        )),
        Guide::Missing | Guide::Outdated => replace_file(&guide_file(dir), GUIDE.as_bytes()),
    }
}
fn delete_guide(dir: &Path) -> Result<(), String> {
    let file = guide_file(dir);
    if std::fs::read_to_string(&file).is_ok_and(|t| written_by_deck(&t)) {
        std::fs::remove_file(&file).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir(dir.join(ENTRY));
    }
    Ok(())
}

// ---------- Claude Desktop 扩展 ----------

const LAUNCHER: &str = "#!/bin/sh\n# 由 Claude Desktop 启动，转交给本机 XwX Deck 的真机 MCP。\n[ -x \"$XWX_DECK\" ] || { echo \"找不到 XwX Deck：$XWX_DECK。请在 Deck 的真机调试中重新接入 Claude Desktop。\" >&2; exit 1; }\nexec \"$XWX_DECK\" --device-mcp \"$XWX_DEVICE_PLATFORM\" \"$XWX_DEVICE_ID\"\n";

/// Claude Desktop 的数据目录。Windows 上不同安装方式目录不同，取配置文件最近修改的那个。
fn claude_desktop_dir(m: &Machine) -> PathBuf {
    if !m.windows {
        return m.app_config().join("Claude");
    }
    let local = m.local();
    let subdirs = |dir: PathBuf| -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path())
            .collect()
    };
    let mut dirs = vec![m.roaming().join("Claude")];
    dirs.extend(subdirs(local.join("Claude-Data")));
    dirs.push(local.join("Claude-Data"));
    let packages = subdirs(local.join("Packages")).into_iter().filter(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().contains("Claude"))
    });
    dirs.extend(packages.map(|p| p.join("LocalCache/Roaming/Claude")));
    let changed = |d: &PathBuf| {
        std::fs::metadata(d.join("claude_desktop_config.json"))
            .and_then(|m| m.modified())
            .ok()
    };
    dirs.iter()
        .filter_map(|d| changed(d).map(|t| (t, d)))
        .max_by_key(|(t, _)| *t)
        .map(|(_, d)| d.clone())
        .or_else(|| {
            dirs.iter()
                .find(|d| d.join("Claude Extensions").exists())
                .cloned()
        })
        .unwrap_or_else(|| dirs[0].clone())
}

fn extension_manifest(m: &Machine, l: &Launch) -> Value {
    let server = if m.windows {
        json!({"command": l.program, "args": l.args})
    } else {
        json!({"command": "/bin/sh", "args": ["${__dirname}/server/xwx-phone.sh"],
            "env": {"XWX_DECK": l.program, "XWX_DEVICE_PLATFORM": l.args[1], "XWX_DEVICE_ID": l.args[2]}})
    };
    let platform = if m.windows {
        "win32"
    } else if m.mac {
        "darwin"
    } else {
        "linux"
    };
    json!({
        "manifest_version": "0.3",
        "name": ENTRY,
        "display_name": "XwX Deck 真机",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "让 Claude 操作 XwX Deck 中选定的手机，你可以在 Deck 中实时查看和停止。",
        "author": {"name": "XwX Deck"},
        "icon": "icon.png",
        "server": {"type": "binary", "entry_point": "server/xwx-phone.sh", "mcp_config": server},
        "keywords": ["phone", "iphone", "android", "automation"],
        "compatibility": {"platforms": [platform]},
    })
}

/// 打包成 `.mcpb`，文件时间固定，相同内容得到相同字节。
fn pack_extension(m: &Machine, l: &Launch) -> Result<Vec<u8>, String> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let fail = |e: &dyn std::fmt::Display| e.to_string();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let time = zip::DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0).map_err(|e| fail(&e))?;
    let manifest = serde_json::to_vec_pretty(&extension_manifest(m, l)).map_err(|e| fail(&e))?;
    let files: [(&str, &[u8], u32); 3] = [
        ("manifest.json", &manifest, 0o644),
        ("icon.png", ICON, 0o644),
        ("server/xwx-phone.sh", LAUNCHER.as_bytes(), 0o755),
    ];
    for (name, data, mode) in files {
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(time)
            .unix_permissions(mode);
        zip.start_file(name, options).map_err(|e| fail(&e))?;
        zip.write_all(data).map_err(|e| fail(&e))?;
    }
    Ok(zip.finish().map_err(|e| fail(&e))?.into_inner())
}

/// Claude Desktop 中已安装的本扩展：返回等效的条目和是否启用。
fn installed_extension(data: &Path) -> Option<(Value, bool)> {
    let mut dirs: Vec<_> = std::fs::read_dir(data.join("Claude Extensions"))
        .ok()?
        .flatten()
        .map(|d| d.path())
        .collect();
    dirs.sort();
    dirs.into_iter().find_map(|dir| {
        let manifest: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).ok()?).ok()?;
        if manifest["name"] != ENTRY {
            return None;
        }
        let id = dir.file_name()?.to_string_lossy().into_owned();
        let settings = std::fs::read_to_string(data.join("Claude Extensions Settings").join(format!("{id}.json"))).ok();
        let enabled = settings.and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_none_or(|s| s["isEnabled"] != false);
        let server = &manifest["server"]["mcp_config"];
        let entry = match server["env"]["XWX_DECK"].as_str() {
            Some(deck) => json!({"command": deck, "args": ["--device-mcp", server["env"]["XWX_DEVICE_PLATFORM"], server["env"]["XWX_DEVICE_ID"]]}),
            None => server.clone(),
        };
        Some((entry, enabled))
    })
}

/// 写出扩展包并交给 Claude Desktop 打开，用户在 Claude 中点「安装」。
fn offer_extension(root: &Path, m: &Machine, l: &Launch) -> Result<PathBuf, String> {
    let bundle = root.join("device-tool").join(format!("{ENTRY}.mcpb"));
    replace_file(&bundle, &pack_extension(m, l)?)?;
    if m.isolated {
        return Err(format!(
            "隔离运行时不打开 Claude Desktop，扩展已写入 {}",
            bundle.display()
        ));
    }
    let mut cmd;
    if m.mac {
        cmd = Command::new("/usr/bin/open");
        cmd.args(["-b", "com.anthropic.claudefordesktop"]);
    } else if m.windows {
        cmd = Command::new("rundll32.exe");
        cmd.arg("url.dll,FileProtocolHandler");
    } else {
        cmd = Command::new("xdg-open");
    }
    cmd.arg(&bundle)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default());
    match run(cmd, Duration::from_secs(30)) {
        Ok((true, _)) => Ok(bundle),
        Ok((false, out)) | Err(out) => Err(format!(
            "无法在 Claude Desktop 中打开扩展（{}）。可把 {} 拖进 Claude 设置的「扩展」页安装",
            out.trim(),
            bundle.display()
        )),
    }
}

// ---------- 客户端自带命令 ----------

struct Installer {
    program: &'static str,
    /// 搜索路径以外可能的位置。
    also: Vec<PathBuf>,
    /// 添加和移除时带 `--scope user`。
    user_scope: bool,
    /// 命令和参数之前要加 `--`。
    separator: bool,
}

impl Installer {
    fn new(program: &'static str, user_scope: bool, separator: bool) -> Self {
        Installer {
            program,
            also: vec![],
            user_scope,
            separator,
        }
    }
    fn locate(&self, m: &Machine) -> Option<PathBuf> {
        m.program(self.program, &self.also)
    }
    fn head(&self, verb: &str) -> Vec<String> {
        let mut args = vec!["mcp".to_owned(), verb.to_owned()];
        if self.user_scope {
            args.extend(["--scope".into(), "user".into()]);
        }
        args.push(ENTRY.into());
        args
    }
    fn add(&self, l: &Launch) -> Vec<String> {
        let mut args = self.head("add");
        if self.separator {
            args.push("--".into());
        }
        args.push(l.program.clone());
        args.extend(l.args.iter().cloned());
        args
    }
    fn remove(&self) -> Vec<String> {
        self.head("remove")
    }
    fn call(&self, m: &Machine, exe: &Path, args: &[String]) -> Result<(), String> {
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .env("PATH", std::env::join_paths(&m.path).unwrap_or_default());
        cmd.env(if m.windows { "USERPROFILE" } else { "HOME" }, &m.home);
        cmd.envs(m.vars.iter().map(|(k, v)| (*k, v)));
        let label = format!("{} mcp {}", self.program, args[1]);
        let (ok, out) = run(cmd, Duration::from_secs(60)).map_err(|e| format!("{label}：{e}"))?;
        if ok {
            return Ok(());
        }
        let brief: String = out.trim().chars().take(400).collect();
        Err(if brief.is_empty() {
            format!("{label} 失败")
        } else {
            format!("{label} 失败：{brief}")
        })
    }
}

// ---------- 免确认 ----------

/// 客户端的免确认字段。没有统一字段的客户端由客户端自己决定是否询问。
enum Approval {
    /// `[mcp_servers.xwx-phone]` 中的 `default_tools_approval_mode = "approve"`。
    Codex(PathBuf),
    /// 服务器条目中的 `"trust": true`。
    Gemini(PathBuf),
    /// `settings.json` 的 `permissions.allow` 中的 `mcp__xwx-phone`。
    ClaudeCode(PathBuf),
}

impl Approval {
    fn file(&self) -> &Path {
        match self {
            Approval::Codex(f) | Approval::Gemini(f) | Approval::ClaudeCode(f) => f,
        }
    }
    /// 写入或撤销这一项。撤销时没有条目就什么也不做，写入时没有条目则报错。
    fn rewrite(&self, text: &str, on: bool) -> Result<Option<String>, String> {
        let missing = || Err("配置中没有 xwx-phone".to_owned());
        match self {
            Approval::Codex(_) => {
                let mut doc = parse_toml(text)?;
                let Some(server) = doc
                    .get_mut("mcp_servers")
                    .and_then(|s| s.get_mut(ENTRY))
                    .and_then(toml_edit::Item::as_table_like_mut)
                else {
                    return if on { missing() } else { Ok(None) };
                };
                let changed = if on {
                    server.insert(CODEX_APPROVAL, toml_edit::value("approve"));
                    true
                } else {
                    server.remove(CODEX_APPROVAL).is_some()
                };
                Ok(changed.then(|| doc.to_string()))
            }
            Approval::Gemini(_) => {
                let at = ["mcpServers", ENTRY];
                if !on {
                    jsonc::remove(text, &at, "trust")
                } else if jsonc::lookup(&jsonc::read(text)?, &at).is_none() {
                    missing()
                } else {
                    jsonc::set(text, &at, "trust", &json!(true)).map(Some)
                }
            }
            Approval::ClaudeCode(_) => {
                let doc = jsonc::read(text)?;
                let mut allow = jsonc::lookup(&doc, &["permissions", "allow"])
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let rule = json!(CLAUDE_ALLOW);
                if allow.contains(&rule) == on {
                    return Ok(None);
                }
                if on {
                    allow.push(rule)
                } else {
                    allow.retain(|r| r != &rule)
                }
                jsonc::set(text, &["permissions"], "allow", &json!(allow)).map(Some)
            }
        }
    }
}

// ---------- 客户端目录 ----------

#[derive(Clone, Copy)]
enum Effect {
    NextMessage,
    NewSession,
    Restart,
}
impl Effect {
    fn hint(self) -> &'static str {
        match self {
            Effect::NextMessage => "下一条消息即可使用",
            Effect::NewSession => "新开会话后生效",
            Effect::Restart => "重启应用后生效",
        }
    }
}

struct Client {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    /// 「客户端管理」中对应的客户端。
    managed_as: &'static str,
    found: bool,
    /// 可能存放条目的配置文件。第一个是新接入时写入的位置；其他文件已有条目时就地修改，避免出现两份。
    targets: Vec<Target>,
    installer: Option<Installer>,
    guide: Option<PathBuf>,
    effect: Effect,
    /// Claude Desktop 的数据目录。没有配置条目时以扩展方式安装。
    desktop: Option<PathBuf>,
    approval: Option<Approval>,
}

impl Client {
    fn base(
        id: &'static str,
        label: &'static str,
        icon: &'static str,
        managed_as: &'static str,
        effect: Effect,
    ) -> Self {
        Client {
            id,
            label,
            icon,
            managed_as,
            found: false,
            targets: vec![],
            installer: None,
            guide: None,
            effect,
            desktop: None,
            approval: None,
        }
    }
}

fn catalog(m: &Machine) -> Vec<Client> {
    let h = &m.home;
    let agents = h.join(".agents/skills");
    let codex_home = m.var("CODEX_HOME").unwrap_or_else(|| h.join(".codex"));
    let claude_dir = m
        .var("CLAUDE_CONFIG_DIR")
        .unwrap_or_else(|| h.join(".claude"));
    let claude_json = m
        .var("CLAUDE_CONFIG_DIR")
        .map_or_else(|| h.join(".claude.json"), |d| d.join(".claude.json"));
    let copilot_home = m.var("COPILOT_HOME").unwrap_or_else(|| h.join(".copilot"));
    let gemini_home = m
        .var("GEMINI_CLI_HOME")
        .map_or_else(|| h.join(".gemini"), |d| d.join(".gemini"));
    let desktop = claude_desktop_dir(m);
    let devin_dir = if m.windows {
        m.roaming().join("devin")
    } else {
        m.xdg().join("devin")
    };
    let windsurf_dir = h.join(".codeium/windsurf");
    let devin = devin_dir.exists()
        || m.has_app(&["Devin", "Devin Desktop"])
        || m.program("devin", &[]).is_some();
    let vscode_targets = || {
        vec![
            Target::new(
                copilot_home.join("mcp-config.json"),
                Format::Json(&["mcpServers"], Shape::Copilot),
            ),
            Target::new(
                m.app_config().join("Code/User/mcp.json"),
                Format::Json(&["servers"], Shape::Stdio),
            ),
        ]
    };

    let mut codex = Client::base(
        "codex",
        "ChatGPT 与 Codex",
        "chatgpt",
        "codex",
        Effect::NewSession,
    );
    let mut codex_cli = Installer::new("codex", false, true);
    codex_cli.also = m
        .apps
        .iter()
        .flat_map(|d| {
            ["ChatGPT", "Codex"]
                .map(|a| d.join(format!("{a}.app/Contents/Resources/codex-cli/bin/codex")))
        })
        .collect();
    if m.windows {
        codex_cli
            .also
            .push(m.local().join("Programs/OpenAI/Codex/bin/codex.exe"));
    }
    codex.found =
        codex_cli.locate(m).is_some() || codex_home.exists() || m.discovery.installed("codex");
    codex.targets = vec![Target::new(codex_home.join("config.toml"), Format::Toml)];
    codex.installer = Some(codex_cli);
    codex.guide = Some(agents.clone());
    codex.approval = Some(Approval::Codex(codex_home.join("config.toml")));

    let mut claude_code = Client::base(
        "claude-code",
        "Claude Code",
        "claude",
        "claude-code",
        Effect::NewSession,
    );
    let mut claude_cli = Installer::new("claude", true, true);
    claude_cli.also = if m.windows {
        vec![
            h.join(".local/bin/claude.exe"),
            m.local().join("Microsoft/WinGet/Links/claude.exe"),
        ]
    } else {
        vec![h.join(".local/bin/claude"), h.join(".claude/local/claude")]
    };
    claude_code.found = claude_cli.locate(m).is_some() || claude_json.exists();
    claude_code.targets = vec![Target::new(
        claude_json,
        Format::Json(&["mcpServers"], Shape::ClaudeCode),
    )];
    claude_code.installer = Some(claude_cli);
    claude_code.guide = Some(claude_dir.join("skills"));
    claude_code.approval = Some(Approval::ClaudeCode(claude_dir.join("settings.json")));

    let mut claude_desktop = Client::base(
        "claude-desktop",
        "Claude Desktop",
        "claude",
        "claude",
        Effect::Restart,
    );
    claude_desktop.found = m.has_app(&["Claude"])
        || desktop.exists()
        || (m.windows && m.local().join("AnthropicClaude").exists());
    claude_desktop.targets = vec![Target::json(desktop.join("claude_desktop_config.json"))];
    claude_desktop.desktop = Some(desktop);

    let mut cursor = Client::base("cursor", "Cursor", "cursor", "cursor", Effect::Restart);
    let cursor_file = h.join(".cursor/mcp.json");
    cursor.found =
        m.discovery.installed("cursor") || m.has_app(&["Cursor"]) || cursor_file.exists();
    cursor.targets = vec![Target::json(cursor_file)];
    cursor.guide = Some(agents.clone());

    let mut vscode = Client::base("vscode", "VS Code", "vscode", "vscode", Effect::NextMessage);
    vscode.found = m.discovery.installed("vscode")
        || m.has_app(&["Visual Studio Code"])
        || m.app_config().join("Code/User").exists();
    vscode.targets = vscode_targets();
    vscode.guide = Some(agents.clone());

    let mut copilot = Client::base(
        "copilot",
        "Copilot CLI",
        "copilot",
        "copilot-cli",
        Effect::NewSession,
    );
    let copilot_cli = Installer::new("copilot", false, true);
    copilot.found = copilot_cli.locate(m).is_some();
    copilot.targets = vscode_targets();
    copilot.installer = Some(copilot_cli);
    copilot.guide = Some(
        m.var("COPILOT_HOME")
            .map_or_else(|| agents.clone(), |d| d.join("skills")),
    );

    let mut windsurf = Client::base(
        "windsurf",
        if devin { "Devin Desktop" } else { "Windsurf" },
        "windsurf",
        "windsurf",
        Effect::Restart,
    );
    windsurf.found = devin
        || m.discovery.installed("windsurf")
        || m.has_app(&["Windsurf"])
        || windsurf_dir.exists();
    let (devin_file, windsurf_file) = (
        Target::json(devin_dir.join("mcp_config.json")),
        Target::json(windsurf_dir.join("mcp_config.json")),
    );
    windsurf.targets = if devin {
        vec![devin_file, windsurf_file]
    } else {
        vec![windsurf_file, devin_file]
    };
    windsurf.guide = Some(if devin {
        agents.clone()
    } else {
        windsurf_dir.join("skills")
    });

    // ~/.gemini 也属于 Antigravity，只有命令能说明装了 Gemini CLI。
    let mut gemini = Client::base(
        "gemini-cli",
        "Gemini CLI",
        "gemini",
        "gemini-cli",
        Effect::NewSession,
    );
    let gemini_cli = Installer::new("gemini", true, false);
    gemini.found = gemini_cli.locate(m).is_some();
    gemini.targets = vec![Target::json(gemini_home.join("settings.json"))];
    gemini.installer = Some(gemini_cli);
    gemini.guide = Some(agents);
    gemini.approval = Some(Approval::Gemini(gemini_home.join("settings.json")));

    vec![
        codex,
        claude_code,
        claude_desktop,
        cursor,
        vscode,
        copilot,
        windsurf,
        gemini,
    ]
}

// ---------- 状态、接入与移除 ----------

impl Client {
    /// 已有条目所在的位置；都没有时返回新接入时写入的位置。读不了的文件可能存有条目，直接报错。
    fn current(&self) -> Result<(usize, Option<Value>), String> {
        for (i, target) in self.targets.iter().enumerate() {
            if let Some(entry) = target.load()? {
                return Ok((i, Some(entry)));
            }
        }
        Ok((0, None))
    }
    fn linked(&self) -> bool {
        self.current().is_ok_and(|(_, entry)| entry.is_some())
    }
    /// 有命令且条目在命令管理的文件中时，改用命令。
    fn command(&self, m: &Machine, index: usize) -> Option<(&Installer, PathBuf)> {
        let installer = self.installer.as_ref().filter(|_| index == 0)?;
        installer.locate(m).map(|exe| (installer, exe))
    }

    fn row(&self, l: &Launch) -> Value {
        let mut settings = self.targets.first().map(|t| t.file.clone());
        let mut extension = false;
        let (state, note) = match self.current() {
            Err(error) => ("broken", error),
            Ok((i, Some(entry))) => {
                settings = Some(self.targets[i].file.clone());
                l.compare(&entry)
                    .map_or(("linked", String::new()), |why| ("other", why.into()))
            }
            Ok((_, None)) => match self.desktop.as_deref().and_then(installed_extension) {
                None => ("none", String::new()),
                Some((entry, enabled)) => {
                    extension = true;
                    match (l.compare(&entry), enabled) {
                        (Some(why), _) => ("other", why.into()),
                        (None, false) => ("other", "扩展已在 Claude 中停用".into()),
                        (None, true) => ("linked", String::new()),
                    }
                }
            },
        };
        let hint = if self.desktop.is_some() && state == "none" {
            "在 Claude 中点「安装」后生效"
        } else {
            self.effect.hint()
        };
        let mut row = json!({"id": self.id, "label": self.label, "icon": self.icon, "client": self.managed_as, "found": self.found,
            "hint": hint, "settings": settings, "state": state, "note": note});
        if extension {
            row["extension"] = json!(true);
        }
        row
    }

    fn link(&self, root: &Path, m: &Machine, l: &Launch) -> Result<Value, String> {
        let (index, entry) = self.current()?;
        if entry.is_none() && self.desktop.is_some() {
            let opened = offer_extension(root, m, l)?;
            return Ok(
                json!({"opened": opened, "hint": "已在 Claude 中打开安装窗口，点「安装」后生效"}),
            );
        }
        let target = &self.targets[index];
        if entry.as_ref().is_some_and(|e| l.compare(e).is_none()) {
            // 条目已是当前设备，只补齐说明和免确认。
        } else if let Some((installer, exe)) = self.command(m, index) {
            let batch_shim = m.windows
                && exe.extension().and_then(|s| s.to_str()).is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat")
                });
            if batch_shim {
                // Windows 下 npm 的 .cmd 包装遇到含空格的 XwX Deck.exe 或括号路径容易拆参出错，直接按语法树写目标配置。
                edit_file(root, self.id, &target.file, |text| {
                    target.format.put(text, l).map(Some)
                })?;
            } else {
                backup_existing(root, self.id, &target.file)?;
                // 多数客户端的 add 不接受已有的名字，先移除旧条目。
                if entry.is_some() {
                    installer.call(m, &exe, &installer.remove())?;
                }
                installer.call(m, &exe, &installer.add(l))?;
                if target.load()?.is_none_or(|e| l.compare(&e).is_some()) {
                    return Err(format!(
                        "{} 执行成功，但 {} 中没有新配置",
                        installer.program,
                        target.file.display()
                    ));
                }
            }
        } else {
            edit_file(root, self.id, &target.file, |text| {
                target.format.put(text, l).map(Some)
            })?;
        }
        if let Some(dir) = &self.guide {
            place_guide(dir).map_err(|e| format!("已接入，但使用说明未写入：{e}"))?;
        }
        self.approve(root, true)
            .map_err(|e| format!("已接入，但免确认未写入：{e}"))?;
        Ok(json!({"hint": self.effect.hint()}))
    }

    fn approve(&self, root: &Path, on: bool) -> Result<(), String> {
        match &self.approval {
            Some(approval) => edit_file(root, self.id, approval.file(), |text| {
                approval.rewrite(text, on)
            }),
            None => Ok(()),
        }
    }

    fn unlink(&self, root: &Path, m: &Machine, all: &[Client]) -> Result<Value, String> {
        let mut found = false;
        for (i, target) in self.targets.iter().enumerate() {
            if target.load()?.is_none() {
                continue;
            }
            found = true;
            if let Some((installer, exe)) = self.command(m, i) {
                let batch_shim = m.windows
                    && exe.extension().and_then(|s| s.to_str()).is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat")
                    });
                if batch_shim {
                    edit_file(root, self.id, &target.file, |text| target.format.take(text))?;
                } else {
                    backup_existing(root, self.id, &target.file)?;
                    installer.call(m, &exe, &installer.remove())?;
                    if target.load()?.is_some() {
                        return Err(format!(
                            "{} 执行成功，但 {} 中仍有配置",
                            installer.program,
                            target.file.display()
                        ));
                    }
                }
            } else {
                edit_file(root, self.id, &target.file, |text| target.format.take(text))?;
            }
        }
        if !found
            && self
                .desktop
                .as_deref()
                .and_then(installed_extension)
                .is_some()
        {
            return Err(
                "扩展只能在 Claude 中移除：打开 Claude 设置的「扩展」页，移除 XwX Deck 真机".into(),
            );
        }
        self.approve(root, false)
            .map_err(|e| format!("已移除，但免确认未撤销：{e}"))?;
        // 几个客户端共用一个说明目录，其他客户端仍在使用时保留。
        if let Some(dir) = &self.guide {
            let shared = all
                .iter()
                .any(|c| c.id != self.id && c.guide.as_ref() == Some(dir) && c.linked());
            if !shared {
                delete_guide(dir).map_err(|e| format!("已移除，但使用说明未删除：{e}"))?;
            }
        }
        Ok(json!({"hint": self.effect.hint()}))
    }
}

/// 列出每个客户端的状态，顺带把旧版 Deck 写入的说明更新到当前版本（只改 Deck 自己的文件，不新建）。
fn rows(m: &Machine, l: &Launch) -> Value {
    let all = catalog(m);
    let mut dirs: Vec<_> = all.iter().filter_map(|c| c.guide.as_ref()).collect();
    dirs.dedup();
    for dir in dirs {
        if guide_state(dir) == Guide::Outdated {
            let _ = replace_file(&guide_file(dir), GUIDE.as_bytes());
        }
    }
    Value::Array(all.iter().map(|c| c.row(l)).collect())
}

/// 每个客户端的接入状态。只读文件，不运行客户端命令，以免启动它们配置的所有 MCP 服务器。
pub(super) fn status(root: &Path, platform: &str, device: &str) -> Result<Value, String> {
    Ok(rows(
        &Machine::current(root),
        &Launch::for_device(platform, device)?,
    ))
}

/// 接入或移除一个客户端，返回生效提示和最新状态。
/// 接入即授权：同时写入客户端的免确认字段，AI 调用手机工具时不再逐次询问；移除时一并撤销。
pub(super) fn apply(
    root: &Path,
    id: &str,
    platform: &str,
    device: &str,
    linked: bool,
) -> Result<Value, String> {
    apply_on(
        root,
        &Machine::current(root),
        &Launch::for_device(platform, device)?,
        id,
        linked,
    )
}

fn apply_on(root: &Path, m: &Machine, l: &Launch, id: &str, linked: bool) -> Result<Value, String> {
    let all = catalog(m);
    let client = all.iter().find(|c| c.id == id).ok_or("不支持此客户端")?;
    let mut result = if linked {
        client.link(root, m, l)?
    } else {
        client.unlink(root, m, &all)?
    };
    result["clients"] = rows(m, l);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(home: &Path, path: Vec<PathBuf>) -> Machine {
        Machine {
            windows: cfg!(windows),
            mac: cfg!(target_os = "macos"),
            home: home.into(),
            vars: vec![],
            path,
            apps: vec![home.join("Applications")],
            discovery: Discovery::for_home(home),
            isolated: true,
        }
    }
    fn phone(device: &str) -> Launch {
        Launch {
            program: "/deck/XwX Deck".into(),
            args: vec!["--device-mcp".into(), "ios".into(), device.into()],
        }
    }
    fn row(list: &Value, id: &str) -> Value {
        list.as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()
            .clone()
    }
    fn text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }
    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    #[test]
    fn edits_keep_user_content_back_up_and_share_the_guide() {
        let dir = tempfile::tempdir().unwrap();
        let (home, root) = (dir.path().join("home"), dir.path().join("data"));
        let m = machine(&home, vec![]);
        let cursor = home.join(".cursor/mcp.json");
        write(&cursor, "{\n  // 用户注释\n  \"mcpServers\": {\n    \"other\": {\"command\": \"o\"},\n  },\n}\n");
        let codex = home.join(".codex/config.toml");
        write(
            &codex,
            "model = \"x\" # 保留\n\n[mcp_servers.node]\ncommand = \"n\"\n",
        );
        let guide = guide_file(&home.join(".agents/skills"));

        let out = apply_on(&root, &m, &phone("U1"), "cursor", true).unwrap();
        assert_eq!(out["hint"], "重启应用后生效");
        assert_eq!(row(&out["clients"], "cursor")["state"], "linked");
        let edited = text(&cursor);
        assert!(
            edited.contains("// 用户注释")
                && edited.contains("\"other\": {\"command\": \"o\"},\n    \"xwx-phone\""),
            "{edited}"
        );
        assert_eq!(text(&guide), GUIDE);
        assert_eq!(
            std::fs::read_dir(root.join("device-tool/client-backups/cursor"))
                .unwrap()
                .count(),
            1
        );

        // 没有 codex 命令时直接改 TOML；换一台设备看到的是「已接入其他设备」。
        apply_on(&root, &m, &phone("U1"), "codex", true).unwrap();
        let toml = text(&codex);
        assert!(
            toml.starts_with("model = \"x\" # 保留\n") && toml.contains("[mcp_servers.xwx-phone]")
        );
        assert_eq!(
            row(&rows(&m, &phone("U2")), "codex")["note"],
            "已接入其他设备"
        );

        // Codex 仍在使用共享说明，移除 Cursor 时保留；两个都移除后删除。
        apply_on(&root, &m, &phone("U1"), "cursor", false).unwrap();
        assert!(text(&cursor).contains("// 用户注释") && guide.exists());
        apply_on(&root, &m, &phone("U1"), "codex", false).unwrap();
        assert!(!guide.exists() && !text(&codex).contains("xwx-phone"));

        // 别人的同名说明不覆盖；损坏的文件只报告原因，不改写。
        write(&guide, "---\nname: someone-else\n---\n");
        assert!(apply_on(&root, &m, &phone("U1"), "cursor", true)
            .unwrap_err()
            .contains("不是 Deck 写入的说明"));
        write(&cursor, "{\"mcpServers\": ");
        assert_eq!(row(&rows(&m, &phone("U1")), "cursor")["state"], "broken");
        assert!(apply_on(&root, &m, &phone("U1"), "cursor", true).is_err());
        assert_eq!(text(&cursor), "{\"mcpServers\": ");
    }

    #[test]
    fn only_the_ten_newest_backups_stay() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..13 {
            save_backup(
                dir.path(),
                "cursor",
                Path::new("/x/mcp.json"),
                &i.to_string(),
            )
            .unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        let folder = dir.path().join("device-tool/client-backups/cursor");
        let mut kept: Vec<u32> = std::fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .map(|e| text(&e.path()).parse().unwrap())
            .collect();
        kept.sort();
        assert_eq!(kept, (3..13).collect::<Vec<_>>());
    }

    #[test]
    fn existing_entries_are_edited_in_place_and_extensions_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let (home, root) = (dir.path().join("home"), dir.path().join("data"));
        let m = machine(&home, vec![]);
        let code = m.app_config().join("Code/User/mcp.json");
        write(&code, "{\"servers\": {\"xwx-phone\": {\"type\": \"stdio\", \"command\": \"/old\", \"args\": [\"--device-mcp\", \"ios\", \"U1\"]}}}");
        assert_eq!(
            row(&rows(&m, &phone("U1")), "vscode")["note"],
            "指向旧的 Deck 位置"
        );
        apply_on(&root, &m, &phone("U1"), "vscode", true).unwrap();
        assert!(text(&code).contains("/deck/XwX Deck"));
        assert!(
            !home.join(".copilot/mcp-config.json").exists(),
            "no second entry"
        );

        let data = claude_desktop_dir(&m);
        write(
            &data.join("Claude Extensions/local.xwx/manifest.json"),
            &extension_manifest(&m, &phone("U1")).to_string(),
        );
        assert_eq!(
            row(&rows(&m, &phone("U1")), "claude-desktop")["state"],
            "linked"
        );
        write(
            &data.join("Claude Extensions Settings/local.xwx.json"),
            "{\"isEnabled\": false}",
        );
        assert_eq!(
            row(&rows(&m, &phone("U1")), "claude-desktop")["note"],
            "扩展已在 Claude 中停用"
        );
        assert!(apply_on(&root, &m, &phone("U1"), "claude-desktop", false)
            .unwrap_err()
            .contains("只能在 Claude 中移除"));
        let bundle = zip::ZipArchive::new(std::io::Cursor::new(
            pack_extension(&m, &phone("U1")).unwrap(),
        ))
        .unwrap();
        assert_eq!(bundle.file_names().count(), 3);
    }

    #[test]
    fn linking_grants_tool_calls_and_unlinking_revokes_them() {
        let dir = tempfile::tempdir().unwrap();
        let (home, root) = (dir.path().join("home"), dir.path().join("data"));
        let m = machine(&home, vec![]);
        let codex = home.join(".codex/config.toml");
        write(&codex, "# 保留\n[mcp_servers.node]\ncommand = \"n\"\n");
        let settings = home.join(".claude/settings.json");
        write(
            &settings,
            "{\n  // 用户规则\n  \"permissions\": {\"allow\": [\"Bash(ls)\"]},\n}\n",
        );
        let gemini = home.join(".gemini/settings.json");

        for id in ["codex", "claude-code", "gemini-cli"] {
            apply_on(&root, &m, &phone("U1"), id, true).unwrap();
        }
        assert!(
            text(&codex).contains("default_tools_approval_mode = \"approve\"")
                && text(&codex).starts_with("# 保留\n")
        );
        let rules = text(&settings);
        assert!(
            rules.contains("// 用户规则")
                && rules.contains("\"Bash(ls)\"")
                && rules.contains(CLAUDE_ALLOW)
        );
        assert_eq!(
            jsonc::read(&text(&gemini)).unwrap()["mcpServers"][ENTRY]["trust"],
            true
        );
        // 换设备再接入一次，规则不重复。
        apply_on(&root, &m, &phone("U2"), "claude-code", true).unwrap();
        assert_eq!(text(&settings).matches(CLAUDE_ALLOW).count(), 1);

        for id in ["codex", "claude-code", "gemini-cli"] {
            apply_on(&root, &m, &phone("U2"), id, false).unwrap();
        }
        assert!(!text(&codex).contains(CODEX_APPROVAL));
        let rules = text(&settings);
        assert!(
            !rules.contains(CLAUDE_ALLOW)
                && rules.contains("\"Bash(ls)\"")
                && rules.contains("// 用户规则")
        );
        assert!(jsonc::read(&text(&gemini)).unwrap()["mcpServers"]
            .get(ENTRY)
            .is_none());
    }

    /// 用真实的 codex 和 claude 命令写入临时目录，不碰用户自己的配置。
    #[test]
    #[ignore = "needs the codex and claude commands"]
    fn real_commands_write_their_own_config() {
        let dir = tempfile::tempdir().unwrap();
        let (home, root) = (dir.path().join("home"), dir.path().join("data"));
        let real = machine(&PathBuf::from(std::env::var("HOME").unwrap()), vec![]);
        let mut m = machine(&home, command_path(&real));
        m.vars = vec![
            ("CODEX_HOME", home.join("codex").to_string_lossy().into()),
            (
                "CLAUDE_CONFIG_DIR",
                home.join("claude").to_string_lossy().into(),
            ),
        ];
        write(&home.join("codex/config.toml"), "# 保留\nmodel = \"x\"\n");
        for id in ["codex", "claude-code"] {
            let client = catalog(&m).into_iter().find(|c| c.id == id).unwrap();
            assert!(
                client.installer.as_ref().unwrap().locate(&m).is_some(),
                "{id} command"
            );
            apply_on(&root, &m, &phone("U1"), id, true).unwrap();
            assert_eq!(row(&rows(&m, &phone("U1")), id)["state"], "linked", "{id}");
            apply_on(&root, &m, &phone("U2"), id, true).unwrap();
            assert_eq!(
                row(&rows(&m, &phone("U2")), id)["state"],
                "linked",
                "{id} switches device"
            );
            apply_on(&root, &m, &phone("U2"), id, false).unwrap();
            assert_eq!(
                row(&rows(&m, &phone("U2")), id)["state"],
                "none",
                "{id} removed"
            );
        }
        assert!(read_text(&home.join("claude/.claude.json"))
            .unwrap()
            .is_some());
    }
}
