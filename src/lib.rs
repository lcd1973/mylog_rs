use anyhow::{anyhow, Context, Result};
use chrono::Local;
use std::{fs, path::{Path, PathBuf}};
use tracing::Level;
use tracing_subscriber::{
    fmt::{format::Writer, time::FormatTime},
    prelude::*,                 // ★ 帶入 .with() 與 .with_filter()
    util::SubscriberInitExt,
};
use tracing_subscriber::filter::LevelFilter as TSLevelFilter; // 避免名稱混淆
use logroller::{LogRollerBuilder, Rotation, RotationAge, TimeZone};

struct LocalTimer;
impl FormatTime for LocalTimer {
    fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
        write!(w, "{}", Local::now().format("%Y-%m-%d %H:%M:%S"))
    }
}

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

/// 回傳一個 fmt layer（讓編譯器自行推斷層型別）
fn build_fmt_layer<W>(
    writer: W,
    _log_pattern: &str,
) -> impl tracing_subscriber::Layer<tracing_subscriber::Registry>
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_timer(LocalTimer)
        .with_level(true)
        .with_target(false)
        .with_file(true)
        .with_line_number(true)
        .with_ansi(false)
}

pub struct LogGuards {
    _non_blocking_guard: tracing_appender::non_blocking::WorkerGuard,
}

pub fn init_logging(
    log_file: &str,
    log_level: &str,
    log_keep_days: usize,
    log_pattern: &str,
) -> Result<LogGuards> {
    // 1) 檔案路徑檢查
    let path = PathBuf::from(log_file);
//    if !path.is_absolute() {
//        return Err(anyhow!("Invalid log file: 必須是絕對路徑，如 /var/log/app/app.log"));
//    }

    // 2) 解析等級（tracing::Level）
    let level: Level = parse_level_to_tracing_level(log_level)?;

    // 3) 確保目錄存在
    ensure_parent_dir_exists(&path)?;

    // 4) 建立 logroller（兩個參數都給 &Path）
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
        .max_keep_files(u64::try_from(log_keep_days).unwrap()) // usize -> u64
        .build()
        .with_context(|| "建立 logroller 失敗")?;

    // 5) non_blocking 包裝
    let (non_blocking, guard) = tracing_appender::non_blocking(roller);

    // 6) 建立 fmt layer，並在「此層」套用等級過濾（per-layer filter）
    let fmt_layer_filtered =
        build_fmt_layer(non_blocking, log_pattern)
            .with_filter(TSLevelFilter::from_level(level));  // ★ 取代 with_max_level

    // 7) 安裝全域 subscriber —— 只掛單一層，型別界線單純
    tracing_subscriber::registry()
        .with(fmt_layer_filtered)
        .try_init()
        .map_err(|e| anyhow!("初始化 tracing 失敗（可能已初始化過）：{}", e))?;

    log_panics::init();

    Ok(LogGuards { _non_blocking_guard: guard })
}

/// Builder（同前）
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