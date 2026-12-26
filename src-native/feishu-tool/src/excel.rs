//! Standalone workbook-to-Markdown engine inside `xwx-doc` (XLSX/CSV + VLM).
//! Parsing never executes formulas, macros, links, or embedded commands.
use crate::excel_vision;
use base64::{engine::general_purpose::STANDARD, Engine};
use calamine::{Data, Reader, Xlsx};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex,
    },
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let parent = path.parent().ok_or("无效保存路径")?;
    fs::create_dir_all(parent).map_err(err)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    tmp.write_all(content.as_bytes()).map_err(err)?;
    let _ = tmp.as_file().sync_all();
    tmp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Provider {
    pub id: String,
    pub adapter: String,
    pub base_url: String,
    pub bearer_token: String,
    pub subscription_account_id: String,
    pub protocols: Vec<String>,
    pub system_prompt_override: Option<String>,
    pub user_prompt_override: Option<String>,
}

struct FileConvertOptions {
    output_dir: Option<PathBuf>,
    provider: Option<Provider>,
    model: String,
    vlm: bool,
    cancel: Arc<Cancel>,
    progress: Progress,
}
#[derive(Clone)]
pub struct Excel {
    root: PathBuf,
    isolated: bool,
    inner: Arc<StdMutex<Inner>>,
}
#[derive(Default)]
struct Inner {
    jobs: HashMap<String, Arc<Cancel>>,
    outputs: BTreeSet<PathBuf>,
}
#[derive(Default)]
struct Cancel {
    flag: AtomicBool,
    notify: tokio::sync::Notify,
}
impl Cancel {
    fn check(&self) -> Result<()> {
        if self.flag.load(Ordering::SeqCst) {
            Err("已取消转换".into())
        } else {
            Ok(())
        }
    }
    async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.flag.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }
}
#[derive(Default, Clone)]
struct Row {
    source: u32,
    cells: Vec<String>,
}
#[derive(Default, Clone)]
struct Image {
    id: String,
    extension: String,
    bytes: Vec<u8>,
    row: Option<u32>,
    col: Option<u32>,
    description: String,
    error: String,
}
#[derive(Default, Clone)]
struct Sheet {
    name: String,
    rows: Vec<Row>,
    images: Vec<Image>,
}
struct Workbook {
    name: String,
    sheets: Vec<Sheet>,
    warnings: Vec<String>,
}
pub type Progress = Arc<dyn Fn(Value) + Send + Sync>;
impl Excel {
    pub fn new(root: PathBuf, isolated: bool) -> Self {
        let outputs = read(&root.join("excel-outputs.json"))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Vec<PathBuf>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        Self {
            root,
            isolated,
            inner: Arc::new(StdMutex::new(Inner {
                outputs,
                ..Default::default()
            })),
        }
    }
    fn path(&self, path: &Path) -> Result<()> {
        if !path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("表格路径必须为绝对路径，不能包含上级目录".into());
        }
        if self.isolated && !path.starts_with(&self.root) {
            return Err("隔离转换只允许测试目录中的文件".into());
        }
        for part in path.ancestors() {
            if fs::symlink_metadata(part).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("转换路径经过符号链接，原文件已保留".into());
            }
        }
        Ok(())
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        if let Some(job) = self.inner.lock().map_err(err)?.jobs.get(id) {
            job.flag.store(true, Ordering::SeqCst);
            job.notify.notify_waiters();
        }
        Ok(())
    }
    pub fn output_path(&self, input: &Value) -> Result<PathBuf> {
        let path = PathBuf::from(input.as_str().ok_or("无效输出路径")?);
        self.path(&path)?;
        if !self.inner.lock().map_err(err)?.outputs.contains(&path) {
            return Err("只允许打开本工具生成的文件".into());
        }
        let m = fs::symlink_metadata(&path).map_err(err)?;
        if !m.is_file() || m.len() > 32 * 1024 * 1024 {
            return Err("输出文件不是普通 Markdown 或超过读取上限".into());
        }
        Ok(path)
    }
    pub fn read_output(&self, input: &Value) -> Result<Value> {
        let path = self.output_path(input)?;
        let content = fs::read_to_string(&path).map_err(err)?;
        Ok(json!(content))
    }
    pub async fn run(
        &self,
        input: Value,
        provider: Option<Provider>,
        progress: Progress,
    ) -> Result<Value> {
        let id = text(&input, "jobId").to_owned();
        if id.is_empty() || id.len() > 128 {
            return Err("无效转换任务 ID".into());
        }
        let paths = input["paths"]
            .as_array()
            .ok_or("请选择表格文件")?
            .iter()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .take(24)
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return Ok(json!({"canceled":true}));
        }
        let vlm = input["vlmEnabled"] == true;
        let model = text(&input, "modelId").trim().to_owned();
        let output_dir = input
            .get("outputDir")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        if let Some(dir) = &output_dir {
            self.path(dir)?;
        }
        if vlm && (provider.is_none() || model.is_empty()) {
            return Err("请先选择图片识别服务和模型，或关闭图片识别后继续转换".into());
        }
        if vlm
            && provider
                .as_ref()
                .is_some_and(|p| !p.subscription_account_id.is_empty())
        {
            return Err("订阅账号的图片识别接入尚未验证，请选择 API 服务后继续".into());
        }
        let cancel = Arc::new(Cancel::default());
        {
            let mut state = self.inner.lock().map_err(err)?;
            if state.jobs.contains_key(&id) {
                return Err("此转换任务正在运行".into());
            }
            state.jobs.insert(id.clone(), cancel.clone());
        }
        let mut results = vec![];
        for (file_index, path) in paths.iter().enumerate() {
            if cancel.check().is_err() {
                break;
            }
            let report = progress.clone();
            let current = path.clone();
            let event_id = id.clone();
            let event: Progress = Arc::new(move |event| {
                report(
                    json!({"jobId":event_id,"fileIndex":file_index,"filePath":current,"event":event}),
                )
            });
            let result = self
                .one(
                    path.clone(),
                    FileConvertOptions {
                        output_dir: output_dir.clone(),
                        provider: provider.clone(),
                        model: model.clone(),
                        vlm,
                        cancel: cancel.clone(),
                        progress: event.clone(),
                    },
                )
                .await;
            match result {
                Ok(value) => results.push(value),
                Err(_) if cancel.flag.load(Ordering::SeqCst) => break,
                Err(error) => {
                    event(json!({"phase":"error","message":error}));
                    results.push(json!({"inputPath":path,"ok":false,"sheets":0,"rows":0,"images":0,"warnings":[],"error":error}));
                }
            }
        }
        self.inner.lock().map_err(err)?.jobs.remove(&id);
        let success = results
            .iter()
            .filter(|r| r["ok"] == true)
            .collect::<Vec<_>>();
        let sum = |key: &str| {
            success
                .iter()
                .map(|r| r[key].as_u64().unwrap_or(0))
                .sum::<u64>()
        };
        Ok(
            json!({"canceled":cancel.flag.load(Ordering::SeqCst),"inputPath":if paths.len()==1{json!(paths[0])}else{Value::Null},"outputPath":if paths.len()==1{success.first().map(|r|r["outputPath"].clone()).unwrap_or(Value::Null)}else{Value::Null},"files":paths.len(),"succeeded":success.len(),"failed":results.len()-success.len(),"sheets":sum("sheets"),"rows":sum("rows"),"images":sum("images"),"vlmEnabled":vlm,"results":results}),
        )
    }
    async fn one(&self, path: PathBuf, opts: FileConvertOptions) -> Result<Value> {
        let FileConvertOptions {
            output_dir,
            provider,
            model,
            vlm,
            cancel,
            progress,
        } = opts;
        self.path(&path)?;
        let meta = fs::symlink_metadata(&path).map_err(|_| "无法读取表格文件")?;
        if !meta.is_file() || meta.len() > 50 * 1024 * 1024 {
            return Err("表格必须为普通文件且不超过 50 MB；原文件已保留".into());
        }
        progress(json!({"phase":"parsing","message":"正在读取表格"}));
        let source = path.clone();
        let signal = cancel.clone();
        let mut book = tokio::task::spawn_blocking(move || parse(&source, &signal))
            .await
            .map_err(|_| "表格解析任务未完成")??;
        cancel.check()?;
        let total = book.sheets.iter().map(|s| s.images.len()).sum::<usize>();
        progress(json!({"phase":"extracting","imgTotal":total,"message":"已读取表格与嵌入图片"}));
        if vlm && total > 0 {
            let provider = provider.ok_or("未选择图片识别服务")?;
            let pending = book
                .sheets
                .iter()
                .enumerate()
                .flat_map(|(si, s)| {
                    s.images
                        .iter()
                        .enumerate()
                        .map(move |(ii, image)| (si, ii, image.clone()))
                })
                .collect::<Vec<_>>();
            // Only isolated fixtures may shorten the production 60-second limit.
            let timeout = if self.isolated {
                std::env::var("XWX_DECK_EXCEL_TEST_TIMEOUT_MS")
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|n| (50..=60_000).contains(n))
                    .map(Duration::from_millis)
                    .unwrap_or(Duration::from_secs(60))
            } else {
                Duration::from_secs(60)
            };
            let client = reqwest::Client::builder()
                .timeout(timeout)
                .build()
                .map_err(|_| "无法创建图片请求")?;
            use futures_util::StreamExt;
            let mut jobs =
                futures_util::stream::iter(pending.into_iter().map(|(si, ii, image)| {
                    let p = provider.clone();
                    let m = model.clone();
                    let c = client.clone();
                    let cancel = cancel.clone();
                    let root = self.root.clone();
                    let _ = &root;
                    async move { (si, ii, vision(&root, &p, &m, &image, &c, &cancel).await) }
                }))
                .buffer_unordered(3);
            let mut completed = 0;
            while let Some((si, ii, result)) = jobs.next().await {
                cancel.check()?;
                match result {
                    Ok(description) => book.sheets[si].images[ii].description = description,
                    Err(error) => {
                        book.warnings
                            .push(format!("图片 {}：{}", book.sheets[si].images[ii].id, error));
                        book.sheets[si].images[ii].error = error;
                    }
                }
                completed += 1;
                progress(
                    json!({"phase":"vlm","sheetIndex":si,"sheetTotal":book.sheets.len(),"imgIndex":completed,"imgTotal":total,"message":"正在识别图片"}),
                );
            }
        }
        cancel.check()?;
        progress(json!({"phase":"assembling","message":"正在生成 Markdown"}));
        let this = self.clone();
        let source = path.clone();
        let signal = cancel.clone();
        let output = tokio::task::spawn_blocking(move || {
            this.publish(&source, output_dir.as_deref(), &book, &signal)
        })
        .await
        .map_err(|_| "输出任务未完成")??;
        progress(json!({"phase":"done","message":"转换完成"}));
        Ok(output)
    }
    fn publish(
        &self,
        input: &Path,
        output_dir: Option<&Path>,
        book: &Workbook,
        cancel: &Cancel,
    ) -> Result<Value> {
        cancel.check()?;
        let parent = match output_dir {
            Some(dir) => {
                self.path(dir)?;
                fs::create_dir_all(dir)
                    .map_err(|_| "无法创建导出目录，请检查目录权限；原文件已保留")?;
                dir
            }
            None => input.parent().ok_or("无效表格目录")?,
        };
        let stem = input
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("无效表格名称")?;
        let stem = stem.replace(['\r', '\n'], "_");
        let mut dir = parent.join(&stem);
        for index in 0..1000 {
            self.path(&dir)?;
            match fs::create_dir(&dir) {
                Ok(()) => break,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    dir = parent.join(format!("{stem}.{}-{index}", millis()));
                }
                Err(_) => return Err("无法创建输出目录，请检查目录权限；原文件已保留".into()),
            }
            if index == 999 {
                return Err("无法分配独立输出目录".into());
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(err)?;
        }
        let result = (|| {
            let output = dir.join(format!("{stem}.md"));
            let images = book
                .sheets
                .iter()
                .flat_map(|s| &s.images)
                .collect::<Vec<_>>();
            if !images.is_empty() {
                let assets = dir.join("assets");
                fs::create_dir(&assets).map_err(err)?;
                for image in &images {
                    cancel.check()?;
                    new_file(
                        &assets.join(format!("{}.{}", image.id, image.extension)),
                        &image.bytes,
                    )?;
                }
            }
            let csv = input
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("csv"));
            let markdown = if csv { render_csv(book) } else { render(book) };
            cancel.check()?;
            new_file(&output, markdown.as_bytes())?;
            let mut state = self.inner.lock().map_err(err)?;
            state.outputs.insert(output.clone());
            let manifest = serde_json::to_string(&state.outputs).map_err(err)?;
            if let Err(error) = write_atomic(&self.root.join("excel-outputs.json"), &manifest) {
                state.outputs.remove(&output);
                return Err(error);
            }
            Ok(
                json!({"inputPath":input,"outputPath":output,"ok":true,"sheets":book.sheets.len(),"rows":book.sheets.iter().map(|s|s.rows.len().saturating_sub(usize::from(csv))).sum::<usize>(),"images":images.len(),"warnings":book.warnings}),
            )
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        result
    }
}
fn new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(err)?;
    file.write_all(bytes).map_err(err)?;
    file.sync_all().map_err(err)
}
fn parse(path: &Path, cancel: &Cancel) -> Result<Workbook> {
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("表格文件名无效")?
        .to_owned();
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = fs::read(path).map_err(|_| "读取表格失败")?;
    if bytes.len() > 50 * 1024 * 1024 {
        return Err("表格超过 50 MB 上限".into());
    }
    cancel.check()?;
    if extension == "csv" {
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(bytes.as_slice());
        let mut sheet = Sheet {
            name: "Sheet1".into(),
            ..Default::default()
        };
        let mut count = 0;
        for (source, record) in reader.records().enumerate() {
            cancel.check()?;
            let cells = record
                .map_err(|_| "CSV 编码或引号格式无效，请使用 UTF-8 后继续")?
                .iter()
                .map(|s| s.trim_start_matches('\u{feff}').to_owned())
                .collect::<Vec<_>>();
            count += cells.len();
            if source > 200_000 || count > 2_000_000 || cells.len() > 1024 {
                return Err("表格超过本地处理上限".into());
            }
            if cells.iter().any(|s| !s.trim().is_empty()) {
                sheet.rows.push(Row {
                    source: source as u32,
                    cells,
                });
            }
        }
        if sheet.rows.is_empty() {
            return Err("表格中没有可转换的内容".into());
        }
        return Ok(Workbook {
            name: filename,
            sheets: vec![sheet],
            warnings: vec![],
        });
    }
    if extension != "xlsx" {
        return Err("目前支持 .xlsx 和 .csv 文件".into());
    }
    let mut zip =
        zip::ZipArchive::new(Cursor::new(&bytes)).map_err(|_| "工作簿不是有效 XLSX 文件")?;
    let mut expanded = 0;
    let cell_ref = regex::Regex::new(r#"<c\s[^>]*\br="([A-Z]+)([0-9]+)""#).map_err(err)?;
    for index in 0..zip.len() {
        cancel.check()?;
        let mut file = zip.by_index(index).map_err(|_| "工作簿压缩条目无效")?;
        expanded += file.size();
        if file.size() > 64 * 1024 * 1024 || expanded > 512 * 1024 * 1024 {
            return Err("工作簿解压后超过处理上限".into());
        }
        if file.name().starts_with("xl/worksheets/") && file.name().ends_with(".xml") {
            let mut xml = String::new();
            file.read_to_string(&mut xml)
                .map_err(|_| "工作表 XML 无效")?;
            let mut max_row = 0;
            let mut max_col = 0;
            for captures in cell_ref.captures_iter(&xml) {
                let row = captures[2].parse::<u64>().unwrap_or(u64::MAX);
                let col = captures[1].bytes().fold(0u64, |n, c| {
                    n.saturating_mul(26).saturating_add((c - b'A' + 1) as u64)
                });
                max_row = max_row.max(row);
                max_col = max_col.max(col);
            }
            if max_row > 200_000 || max_col > 1024 || max_row.saturating_mul(max_col) > 2_000_000 {
                return Err("工作表范围超过处理上限，未分配大范围单元格".into());
            }
        }
    }
    drop(zip);
    let mut reader = Xlsx::new(Cursor::new(bytes)).map_err(|_| "无法读取 XLSX 工作簿")?;
    let names = reader.sheet_names().to_vec();
    if names.len() > 256 {
        return Err("工作表数量超过 256 上限".into());
    }
    let mut sheets = vec![];
    let mut warnings = vec![];
    for name in names {
        cancel.check()?;
        let range = reader
            .worksheet_range(&name)
            .map_err(|_| "无法读取工作表单元格")?;
        let formulas = reader
            .worksheet_formula(&name)
            .map_err(|_| "无法读取工作表公式文本；原文件未修改")?;
        let links = reader
            .hyperlinks_by_sheet_name(&name)
            .map_err(|_| "无法读取工作表超链接；原文件未修改")?
            .into_iter()
            .map(|link| (link.range.start, link))
            .collect::<HashMap<_, _>>();
        let merges = match reader.merge_cells_by_sheet_name(&name) {
            Ok(merges) => merges,
            Err(_) => {
                warnings.push(format!("工作表 {name}：无法读取合并区域，保留单元格数据"));
                vec![]
            }
        };
        let end = range
            .end()
            .into_iter()
            .chain(formulas.end())
            .chain(merges.iter().map(|m| m.end))
            .fold((0, 0), |(row, col), (r, c)| (row.max(r), col.max(c)));
        if end.0 >= 200_000
            || end.1 >= 1024
            || u64::from(end.0 + 1).saturating_mul(u64::from(end.1 + 1)) > 2_000_000
        {
            return Err("工作表范围超过处理上限".into());
        }
        if end.1 >= 20 {
            warnings.push(format!(
                "列数 {} 较多，Markdown 表格可能难以阅读，建议在源 Excel 中拆分该 sheet。",
                end.1 + 1
            ));
        }
        let width = end.1 as usize + 1;
        let mut slaves = vec![false; (end.0 as usize + 1) * width];
        let mut merged_cells = 0u64;
        for merge in &merges {
            cancel.check()?;
            if merge.start.0 > merge.end.0 || merge.start.1 > merge.end.1 {
                return Err("工作表合并范围无效；原文件未修改".into());
            }
            merged_cells = merged_cells.saturating_add(
                u64::from(merge.end.0 - merge.start.0 + 1)
                    * u64::from(merge.end.1 - merge.start.1 + 1),
            );
            if merged_cells > 2_000_000 {
                return Err("工作表合并范围超过处理上限；原文件未修改".into());
            }
            for row in merge.start.0..=merge.end.0 {
                for col in merge.start.1..=merge.end.1 {
                    if (row, col) != merge.start {
                        slaves[row as usize * width + col as usize] = true;
                    }
                }
            }
        }
        let mut rows = vec![];
        for ri in 0..=end.0 {
            cancel.check()?;
            let mut values = Vec::with_capacity(width);
            let mut has_slave = false;
            for ci in 0..=end.1 {
                if slaves[ri as usize * width + ci as usize] {
                    values.push(String::new());
                    has_slave = true;
                    continue;
                }
                let formula = formulas.get_value((ri, ci)).filter(|s| !s.is_empty());
                let value = range.get_value((ri, ci)).unwrap_or(&Data::Empty);
                let mut value = excel_cell_text(value, formula.map(String::as_str));
                if formula.is_none() {
                    if let Some(link) = links.get(&(ri, ci)) {
                        // Calamine decodes Excel _xHHHH_ escapes here but leaves XML
                        // attribute entities encoded. Decode exactly one layer; literal
                        // &amp; in a URL must remain literal after the XLSX round trip.
                        let target = hyperlink_text(
                            link.target
                                .as_deref()
                                .or(link.location.as_deref())
                                .unwrap_or(""),
                        )?;
                        if value.is_empty() {
                            value = match link.displayed_text.as_deref() {
                                Some(display) => hyperlink_text(display)?,
                                None => target.clone(),
                            };
                        }
                        if !target.is_empty() {
                            value = format!("[{value}]({target})");
                        }
                    }
                }
                values.push(value);
            }
            if values.iter().any(|s| !s.trim().is_empty()) || has_slave {
                rows.push(Row {
                    source: ri,
                    cells: values,
                });
            }
        }
        sheets.push(Sheet {
            name,
            rows,
            images: vec![],
        });
    }
    let pictures = reader.pictures_with_metadata();
    if pictures.len() > 1000 {
        return Err("嵌入图片超过 1000 张上限".into());
    }
    let mut image_bytes = 0;
    for (index, picture) in pictures.into_iter().enumerate() {
        cancel.check()?;
        image_bytes += picture.data.len();
        if picture.data.len() > 20 * 1024 * 1024 || image_bytes > 128 * 1024 * 1024 {
            return Err("嵌入图片超过处理上限".into());
        }
        let extension = picture.extension.to_ascii_lowercase();
        if !["png", "jpg", "jpeg", "gif", "bmp", "webp"].contains(&extension.as_str()) {
            warnings.push(format!(
                "图片 {}：格式 {} 尚不支持导出",
                index + 1,
                extension
            ));
            continue;
        }
        let matched = sheets.iter().position(|s| s.name == picture.sheet_name);
        let index_sheet = matched.unwrap_or(0);
        if matched.is_none() {
            warnings.push(format!(
                "图片 {} 无法确定工作表锚点，保留在首个工作表末尾",
                index + 1
            ));
        }
        if let Some(sheet) = sheets.get_mut(index_sheet) {
            sheet.images.push(Image {
                id: format!("sheet{}-img-{}", index_sheet + 1, sheet.images.len() + 1),
                extension,
                bytes: picture.data,
                row: matched.map(|_| picture.row),
                col: matched.map(|_| picture.col),
                ..Default::default()
            });
        }
    }
    if sheets
        .iter()
        .all(|s| s.rows.is_empty() && s.images.is_empty())
    {
        return Err("表格中没有可转换的内容".into());
    }
    Ok(Workbook {
        name: filename,
        sheets,
        warnings,
    })
}
fn hyperlink_text(value: &str) -> Result<String> {
    quick_xml::escape::unescape(value)
        .map(|s| s.into_owned())
        .map_err(|_| "工作表超链接实体无效；原文件未修改".into())
}
fn excel_number(number: f64) -> String {
    if number == 0.0 {
        return "0".into();
    }
    let absolute = number.abs();
    let source = if !(1e-6..1e21).contains(&absolute) {
        let value = format!("{number:e}");
        if let Some((head, exponent)) = value.split_once('e') {
            let exponent = exponent.parse::<i32>().unwrap_or(0);
            format!("{head}e{}{exponent}", if exponent >= 0 { "+" } else { "" })
        } else {
            value
        }
    } else {
        number.to_string()
    };
    if number.fract() != 0.0 && source.len() > 12 {
        format!("{number:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into()
    } else {
        source
    }
}
fn excel_cell_text(value: &Data, formula: Option<&str>) -> String {
    match value {
        Data::DateTime(date) => date
            .as_datetime()
            .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
            .unwrap_or_else(|| value.to_string()),
        Data::Bool(value) if formula.is_none() => if *value { "TRUE" } else { "FALSE" }.into(),
        Data::Float(value) if formula.is_none() => excel_number(*value),
        Data::Empty => formula.map(|f| format!("={f}")).unwrap_or_default(),
        _ => value.to_string(),
    }
}
fn inline(value: &str) -> String {
    value
        .replace(['\r', '\n'], " ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn table_cell(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "<br/>")
}
#[derive(Clone)]
struct Token {
    col: usize,
    cells: Vec<String>,
    note: String,
}
fn token(row: &Row) -> Option<Token> {
    let hits = row
        .cells
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty())
        .map(|(c, s)| (c, s.trim().to_owned()))
        .collect::<Vec<_>>();
    if hits.is_empty() {
        return None;
    }
    let mut note = String::new();
    let mut body = hits.as_slice();
    if hits.len() >= 2 && hits[0].0 == 0 && hits[1].0 >= 2 {
        note = hits[0].1.clone();
        body = &hits[1..];
    }
    if body.len() >= 2 && body.last()?.1.starts_with('>') {
        if !note.is_empty() {
            note.push('；');
        }
        note.push_str(body.last()?.1.trim_start_matches('>').trim());
        body = &body[..body.len() - 1];
    }
    Some(Token {
        col: body[0].0,
        cells: body.iter().map(|(_, s)| s.clone()).collect(),
        note,
    })
}
fn image_block(image: &Image) -> String {
    let mut out = format!("\n**图片 {}**", image.id);
    if let (Some(row), Some(col)) = (image.row, image.col) {
        let mut n = col + 1;
        let mut label = String::new();
        while n > 0 {
            n -= 1;
            label.insert(0, (b'A' + (n % 26) as u8) as char);
            n /= 26;
        }
        out.push_str(&format!("（{label}{}）", row + 1));
    }
    out.push_str(&format!(
        "\n\n![{}](./assets/{}.{})\n\n",
        image.id, image.id, image.extension
    ));
    if !image.error.is_empty() {
        out.push_str(&format!("> 识别失败：{}\n", inline(&image.error)));
    } else if !image.description.is_empty() {
        let fabricated = regex::Regex::new(r"!\[([^\]]*)\]\([^)]*\)").expect("fixed regex");
        let description = fabricated.replace_all(&image.description, "（图：$1）");
        let body = description
            .lines()
            .map(|line| {
                let count = line.chars().take_while(|c| *c == '#').count();
                if count > 0 && line.chars().nth(count) == Some(' ') {
                    format!("{}{}", "#".repeat((count + 1).min(6)), &line[count..])
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        out.push_str(&format!("<details><summary>{} 识别内容</summary>\n\n> **以下为图片 {} 的识别内容**\n>\n{}\n\n</details>\n",image.id,image.id,body.lines().map(|line|format!("> {line}")).collect::<Vec<_>>().join("\n")));
    }
    out
}
fn render(book: &Workbook) -> String {
    let mut out = format!("# {}\n\n", inline(&book.name));
    if book.sheets.len() > 1 {
        out.push_str("## 目录\n\n");
        let mut seen = HashMap::<String, usize>::new();
        for s in &book.sheets {
            let base = s
                .name
                .trim()
                .to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '-')
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join("-");
            let count = seen.entry(base.clone()).or_default();
            let slug = if *count == 0 {
                base
            } else {
                format!("{base}-{}", *count)
            };
            *count += 1;
            out.push_str(&format!("- [{}](#{slug})\n", inline(&s.name)));
        }
        out.push('\n');
    }
    for sheet in &book.sheets {
        out.push_str(&format!("## {}\n\n", inline(sheet.name.trim())));
        let mut images = sheet.images.iter().collect::<Vec<_>>();
        images.sort_by_key(|i| i.row.unwrap_or(u32::MAX));
        let mut cursor = 0;
        let mut take = |row: u32| {
            let mut block = String::new();
            while cursor < images.len() && images[cursor].row.is_some_and(|r| r <= row) {
                block.push_str(&image_block(images[cursor]));
                cursor += 1;
            }
            block
        };
        let tokens = sheet.rows.iter().map(token).collect::<Vec<_>>();
        let same = |a: usize, b: usize| {
            tokens[a]
                .as_ref()
                .zip(tokens[b].as_ref())
                .is_some_and(|(a, b)| a.col.abs_diff(b.col) <= 1)
        };
        let tabular = |i: usize| tokens[i].as_ref().is_some_and(|t| t.cells.len() >= 3);
        let starts_table =
            |i: usize| i + 1 < tokens.len() && tabular(i) && tabular(i + 1) && same(i, i + 1);
        let mut i = 0;
        while i < sheet.rows.len() {
            let mut end = i + 1;
            if starts_table(i) {
                while end < sheet.rows.len() && tabular(end) && same(i, end) {
                    end += 1;
                }
                if sheet.rows[i].source > 0 {
                    out.push_str(&take(sheet.rows[i].source - 1));
                }
                let rows = &sheet.rows[i..end];
                let cols = (0..rows.iter().map(|r| r.cells.len()).max().unwrap_or(0))
                    .filter(|c| {
                        rows.iter()
                            .any(|r| r.cells.get(*c).is_some_and(|s| !s.trim().is_empty()))
                    })
                    .collect::<Vec<_>>();
                for (j, row) in rows.iter().enumerate() {
                    out.push_str(&format!(
                        "| {} |\n",
                        cols.iter()
                            .map(|c| row.cells.get(*c).map(|s| table_cell(s)).unwrap_or_default())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    ));
                    if j == 0 {
                        out.push_str(&format!(
                            "| {} |\n",
                            cols.iter().map(|_| "---").collect::<Vec<_>>().join(" | ")
                        ));
                    }
                }
                out.push('\n');
                out.push_str(&take(rows.last().unwrap().source));
            } else {
                while end < sheet.rows.len() && !starts_table(end) {
                    end += 1;
                }
                let cols = tokens[i..end]
                    .iter()
                    .flatten()
                    .map(|t| t.col)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>();
                let mut section_images = String::new();
                for (index, token) in tokens.iter().enumerate().take(end).skip(i) {
                    let Some(t) = token else {
                        continue;
                    };
                    let depth = cols.iter().position(|c| *c == t.col).unwrap_or(0);
                    if depth == 0 && index > i {
                        out.push('\n');
                        out.push_str(&section_images);
                        section_images.clear();
                    }
                    let pure = t.cells.first().is_some_and(|s| {
                        [
                            "·", "•", "*", "※", "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩",
                        ]
                        .contains(&s.as_str())
                    });
                    let mut text = t.cells[usize::from(pure && t.cells.len() > 1)..]
                        .iter()
                        .map(|s| inline(s))
                        .collect::<Vec<_>>()
                        .join("  ");
                    if !t.note.is_empty() {
                        text.push_str(&format!("　_({})_", inline(&t.note)));
                    }
                    out.push_str(&format!(
                        "{}- {}\n",
                        "  ".repeat(depth),
                        if depth == 0 {
                            format!("**{text}**")
                        } else {
                            text
                        }
                    ));
                    section_images.push_str(&take(sheet.rows[index].source));
                }
                out.push('\n');
                out.push_str(&section_images);
            }
            i = end;
        }
        out.push_str(&take(u32::MAX - 1));
        for image in &images[cursor..] {
            out.push_str(&image_block(image));
        }
        if sheet.rows.is_empty() && sheet.images.is_empty() {
            out.push_str("_（空 sheet）_\n\n");
        }
    }
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    format!("{}\n", out.trim())
}
fn render_problem(value: &str) -> Option<&'static str> {
    if value
        .lines()
        .filter(|l| l.trim_start().starts_with("```"))
        .count()
        % 2
        != 0
    {
        return Some("代码块没有闭合，请修正 Markdown 并重新输出");
    }
    let fabricated = regex::Regex::new(r"!\[[^\]]*\]\([^)]*\)").expect("fixed regex");
    if fabricated.is_match(value) {
        return Some("不能编造图片语法或占位图，请改为文字描述");
    }
    let mut mermaid = false;
    for line in value.lines() {
        if line.trim().eq_ignore_ascii_case("```mermaid") {
            mermaid = true;
            continue;
        }
        if mermaid && !line.trim().is_empty() {
            if line.trim().starts_with("```") {
                return Some("Mermaid 代码块为空，请填写内容或删除空代码块");
            }
            if ![
                "graph",
                "flowchart",
                "sequenceDiagram",
                "classDiagram",
                "stateDiagram",
                "erDiagram",
                "journey",
                "gantt",
                "pie",
                "gitGraph",
                "mindmap",
                "timeline",
                "quadrantChart",
                "requirementDiagram",
                "C4Context",
                "xychart-beta",
                "block-beta",
            ]
            .iter()
            .any(|prefix| line.trim().starts_with(prefix))
            {
                return Some("Mermaid 首行必须声明图表类型");
            }
            mermaid = false;
        }
    }
    None
}
async fn vision(
    _root: &Path,
    p: &Provider,
    model: &str,
    image: &Image,
    client: &reqwest::Client,
    cancel: &Cancel,
) -> Result<String> {
    let protocols = if p.protocols.is_empty() {
        vec!["openai-chat".to_owned(), "openai-responses".to_owned()]
    } else {
        p.protocols.clone()
    };
    let mut feedback: Option<String> = None;
    let mut protocol_index = 0;
    for content_attempt in 0..3 {
        cancel.check()?;
        let last = loop {
            match vision_request(
                p,
                model,
                image,
                client,
                cancel,
                &protocols[protocol_index],
                feedback.as_deref(),
            )
            .await
            {
                Ok(content) => break content,
                Err((error, fallback)) if fallback && protocol_index + 1 < protocols.len() => {
                    protocol_index += 1;
                    let _ = error;
                }
                Err((error, _)) => return Err(error),
            }
        };
        let normalized = excel_vision::description(&last);
        match normalized {
            Ok(markdown) => {
                if let Some(problem) = render_problem(&markdown) {
                    feedback = Some(problem.into());
                } else {
                    return Ok(markdown);
                }
            }
            Err(problem) => feedback = Some(problem),
        }
        if content_attempt == 2 {
            return Err("图片识别结构或内容未通过校验，请对照原图核对后重试".into());
        }
    }
    Err("图片识别结构或内容未通过校验，请对照原图核对后重试".into())
}
async fn vision_request(
    p: &Provider,
    model: &str,
    image: &Image,
    client: &reqwest::Client,
    cancel: &Cancel,
    wire: &str,
    feedback: Option<&str>,
) -> std::result::Result<String, (String, bool)> {
    const SYSTEM_DEFAULT: &str = include_str!("excel-system-prompt.txt");
    const USER_DEFAULT: &str = include_str!("excel-user-prompt.txt");
    let system_prompt = p
        .system_prompt_override
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(SYSTEM_DEFAULT);
    let user_base = p
        .user_prompt_override
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(USER_DEFAULT);
    let user = if let Some(f) = feedback {
        format!("{user_base}\n\n上一次输出存在以下问题，请修正后重新输出完整 JSON 结果：\n- {f}")
    } else {
        user_base.to_owned()
    };
    let mime = match image.extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "webp" => "image/webp",
        _ => "image/png",
    };
    let data = STANDARD.encode(&image.bytes);
    let uri = format!("data:{mime};base64,{data}");
    let base = p.base_url.trim_end_matches('/').to_owned();
    let (endpoint, body) = match wire {
        "anthropic-messages" => (
            {
                let version = base.rsplit('/').next().unwrap_or("");
                if version
                    .strip_prefix('v')
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
                {
                    format!("{base}/messages")
                } else {
                    format!("{base}/v1/messages")
                }
            },
            json!({"model":model,"max_tokens":2000,"system":system_prompt,"messages":[{"role":"user","content":[{"type":"text","text":user},{"type":"image","source":{"type":"base64","media_type":mime,"data":data}}]}]}),
        ),
        "gemini" => {
            let encoded = model
                .trim_start_matches("models/")
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<String>();
            (
                format!(
                    "{}/v1beta/models/{encoded}:generateContent",
                    base.trim_end_matches("/v1").trim_end_matches("/v1beta")
                ),
                json!({"system_instruction":{"parts":[{"text":system_prompt}]},"contents":[{"role":"user","parts":[{"text":user},{"inline_data":{"mime_type":mime,"data":data}}]}],"generationConfig":{"maxOutputTokens":2000}}),
            )
        }
        "responses" | "openai-responses" => (
            format!("{base}/responses"),
            json!({"model":model,"instructions":system_prompt,"max_output_tokens":2000,"input":[{"role":"user","content":[{"type":"input_text","text":user},{"type":"input_image","image_url":uri}]}]}),
        ),
        _ => (
            format!("{base}/chat/completions"),
            json!({"model":model,"max_tokens":2000,"messages":[{"role":"system","content":system_prompt},{"role":"user","content":[{"type":"text","text":user},{"type":"image_url","image_url":{"url":uri}}]}]}),
        ),
    };
    'http: for attempt in 0..2 {
        cancel.check().map_err(|e| (e, false))?;
        let mut request = client.post(&endpoint).json(&body);
        if wire == "anthropic-messages" {
            request = request.header("anthropic-version", "2023-06-01");
        }
        if !p.bearer_token.is_empty() {
            request = if wire == "anthropic-messages" {
                request.header("x-api-key", &p.bearer_token)
            } else if wire == "gemini" {
                request.header("x-goog-api-key", &p.bearer_token)
            } else {
                request.bearer_auth(&p.bearer_token)
            };
        }
        let response = tokio::select! {_=cancel.cancelled()=>return Err(("已取消转换".into(),false)),response=request.send()=>response};
        let response = match response {
            Ok(response) => response,
            Err(_) if attempt == 0 => {
                tokio::select! {_=cancel.cancelled()=>return Err(("已取消转换".into(),false)),_=tokio::time::sleep(Duration::from_millis(300))=>{}}
                continue;
            }
            Err(_) => return Err(("图片请求超时或网络失败；已保留原图".into(), false)),
        };
        let status = response.status();
        if !status.is_success() {
            if status.is_server_error() && attempt == 0 {
                continue;
            }
            return Err((
                format!(
                    "图片请求返回 HTTP {}；未记录鉴权或上游正文",
                    status.as_u16()
                ),
                [400, 404, 405, 422].contains(&status.as_u16()),
            ));
        }
        use futures_util::StreamExt;
        let mut stream = response.bytes_stream();
        let mut bytes = vec![];
        loop {
            let next = tokio::select! {_=cancel.cancelled()=>return Err(("已取消转换".into(),false)),next=stream.next()=>next};
            let Some(chunk) = next else {
                break;
            };
            let chunk = match chunk {
                Ok(chunk) => chunk,
                // VLM replies are fully buffered and nothing has been published.
                // One retry of an interrupted response cannot replay client output.
                Err(_) if attempt == 0 => continue 'http,
                Err(_) => return Err(("图片响应中断；已保留原图".into(), false)),
            };
            if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
                return Err(("图片响应超过读取上限".into(), false));
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) if attempt == 0 => continue,
            Err(_) => return Err(("图片服务返回无效 JSON；已保留原图".into(), false)),
        };
        let strings = |values: &Value| {
            values
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let content = match wire {
            "anthropic-messages" => strings(&value["content"]),
            "gemini" => strings(&value["candidates"][0]["content"]["parts"]),
            "responses" | "openai-responses" => {
                let direct = text(&value, "output_text");
                if !direct.is_empty() {
                    direct.into()
                } else {
                    value["output"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|v| strings(&v["content"]))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            }
            _ => value["choices"][0]["message"]["content"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| strings(&value["choices"][0]["message"]["content"])),
        };
        if content.trim().is_empty() {
            return Err(("图片识别返回空内容；已保留原图".into(), false));
        }
        return Ok(content.trim().into());
    }
    Err(("图片请求未完成".into(), false))
}

fn render_csv(book: &Workbook) -> String {
    let mut out = format!(
        "# {}\n\n",
        book.name
            .trim_end_matches(".csv")
            .trim_end_matches(".CSV")
            .replace('\\', "\\\\")
            .replace('|', "\\|")
    );
    let rows = &book.sheets[0].rows;
    let width = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    let cell = |s: &str| {
        s.replace('\\', "\\\\")
            .replace('|', "\\|")
            .trim()
            .replace("\r\n", "<br>")
            .replace('\n', "<br>")
    };
    for (i, row) in rows.iter().enumerate() {
        out.push_str(&format!(
            "| {} |\n",
            (0..width)
                .map(|col| row.cells.get(col).map(|s| cell(s)).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" | ")
        ));
        if i == 0 {
            out.push_str(&format!(
                "| {} |\n",
                (0..width).map(|_| "---").collect::<Vec<_>>().join(" | ")
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn converts_csv_workbook_offline_and_tracks_output() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let csv = root.join("offline.csv");
        fs::write(&csv, "name,value\nalpha,42\n").unwrap();
        let excel = Excel::new(root, true);
        let res = excel
            .run(
                json!({
                    "jobId": "test-csv-1",
                    "paths": [csv.to_string_lossy()],
                    "vlmEnabled": false
                }),
                None,
                Arc::new(|_| {}),
            )
            .await
            .unwrap();
        assert_eq!(res["succeeded"], 1);
        let out_path = PathBuf::from(res["outputPath"].as_str().unwrap());
        let md = fs::read_to_string(&out_path).unwrap();
        assert!(md.contains("alpha") && md.contains("42"));
    }
}
