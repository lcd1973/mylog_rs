use anyhow::{anyhow, Context, Result};
use chrono::Local;
use std::{fs, path::{Path, PathBuf}};
use tracing::{Level, Event};
use tracing_subscriber::{
    fmt::{self, format::Writer, FormatEvent, FormatFields},
    prelude::*,
    util::SubscriberInitExt,
    registry::LookupSpan,
};
use tracing_subscriber::filter::LevelFilter as TSLevelFilter;
use logroller::{LogRollerBuilder, Rotation, RotationAge, TimeZone};

// --- 新增：自定義格式化結構體 ---
struct MyCustomFormatter;

impl<S, N> FormatEvent<S, N> for MyCustomFormatter
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &fmt::FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> std::fmt::Result {
        let meta = event.metadata();

        // 1. 輸出時間 (YYYY-MM-DD HH:MM:SS)
        write!(writer, "{} ", Local::now().format("%H:%M:%S"))?;

        // 2. 輸出 Level (例如 INFO)
        write!(writer, "{:>5} ", meta.level())?;

        // 3. 處理檔名：只取最後一個元件 (檔名)，排除路徑
        if let Some(file) = meta.file() {
            let filename = file.split(['/', '\\']).last().unwrap_or(file);
            write!(writer, "{}", filename)?;
        }

        // 4. 輸出行號
        if let Some(line) = meta.line() {
            write!(writer, ":{}: ", line)?;
        } else {
            write!(writer, ": ")?;
        }

        // 5. 輸出實際的 Log 訊息內容
        ctx.format_fields(writer.by_ref(), event)?;

        writeln!(writer)
    }
}

// 原有的輔助函式保持不變...
fn ensure_parent_dir_exists(abs_log_file: &Path) -> Result<()> {
    let dir = abs_log_file.parent().ok_or_else(|| anyhow!("`{}` 沒有父目錄", abs_log_file.display()))?;
    if !dir.as_os_str().is_empty() && dir != Path::new("/") {
        fs::create_dir_all(dir).with_context(|| format!("建立目錄 `{}` 失敗", dir.display()))?;
    }
    Ok(())
}

fn parse_level_to_tracing_level(s: &str) -> Result<Level> {
    let norm = s.trim().to_ascii_uppercase();
    let lv = match norm.as_str() {
        "TRACE" => Level::TRACE,
        "DEBUG" => Level::DEBUG,
        "INFO" | "NOTICE" => Level::INFO,
        "WARN" | "WARNING" => Level::WARN,
        "ERROR" | "FATAL" | "CRITICAL" | "ALERT" | "EMERG" => Level::ERROR,
        other => return Err(anyhow!("無效的 log 等級：{}", other)),
    };
    Ok(lv)
}

/// 修改後的 build_fmt_layer
fn build_fmt_layer<W>(
    writer: W,
    _log_pattern: &str,
) -> impl tracing_subscriber::Layer<tracing_subscriber::Registry>
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    // 使用 .event_format(MyCustomFormatter) 取代原本的 with_file/with_timer 等
    tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .event_format(MyCustomFormatter) 
        .with_ansi(false) // 檔案輸出通常不建議帶 ANSI 色彩碼
}

// init_logging 與 LogGuards 保持不變
pub struct LogGuards {
    _non_blocking_guard: tracing_appender::non_blocking::WorkerGuard,
}

pub fn init_logging(
    log_file: &str,
    log_level: &str,
    log_keep_days: usize,
    log_pattern: &str,
) -> Result<LogGuards> {
    let path = PathBuf::from(log_file);
    let level: Level = parse_level_to_tracing_level(log_level)?;
    ensure_parent_dir_exists(&path)?;

    let dir: &Path = path.parent().unwrap();
    let filename_str = path
        .file_name()
        .ok_or_else(|| anyhow!("`{}` 取不到檔名", path.display()))?
        .to_string_lossy()
        .to_string();
    let filename_path = Path::new(&filename_str);

    let roller = LogRollerBuilder::new(dir, filename_path)
        .rotation(Rotation::AgeBased(RotationAge::Daily))
        .time_zone(TimeZone::Local)
        .max_keep_files(u64::try_from(log_keep_days).unwrap())
        .build()
        .with_context(|| "建立 logroller 失敗")?;

    let (non_blocking, guard) = tracing_appender::non_blocking(roller);

    let fmt_layer_filtered =
        build_fmt_layer(non_blocking, log_pattern)
            .with_filter(TSLevelFilter::from_level(level));

    tracing_subscriber::registry()
        .with(fmt_layer_filtered)
        .try_init()
        .map_err(|e| anyhow!("初始化 tracing 失敗：{}", e))?;

    log_panics::init();

    Ok(LogGuards { _non_blocking_guard: guard })
}

pub struct LoggingConfig<'a> {
    pub log_file: &'a str,
    pub log_level: &'a str,
    pub keep_days: usize,
    pub pattern: &'a str,
}
impl<'a> LoggingConfig<'a> {
    pub fn init(self) -> Result<LogGuards> {
        init_logging(self.log_file, self.log_level, self.keep_days, self.pattern)
    }
}