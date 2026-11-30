//! `can-tools` 二进制入口: 解析参数、启动 CAN 工作线程与 Web 服务。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use tokio::net::TcpListener;

use can_tools::can::dbc;
use can_tools::can::types::MAX_CHANNEL;
use can_tools::logging;
use can_tools::paths;
use can_tools::server::{self, AppState};
use can_tools::service::CanService;
use can_tools::state::{ServerInfo, SharedState};

/// Web 上位机: 配置 USBCAN 波特率/滤波并录制报文。
#[derive(Debug, Parser)]
#[command(name = "can-tools", version, about)]
struct Cli {
    /// 监听地址 (默认监听所有网卡)。
    #[arg(short = 'H', long, default_value = "0.0.0.0")]
    host: String,
    /// 监听端口。
    #[arg(short, long, default_value_t = 8787)]
    port: u16,
    /// 数据目录 (DBC 与录制目录设置; 默认录制到其 recordings 子目录)。
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// 启动后不自动打开浏览器。
    #[arg(long)]
    no_browser: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let result = run().await;
    if let Err(error) = &result {
        // 顶层错误同时写入运行日志; 返回值仍让 Rust 打印到 stderr。
        tracing::error!("{error:#}");
    }
    result
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    let data_dir = cli.data_dir.unwrap_or_else(paths::default_data_dir);
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("无法创建数据目录 {}", data_dir.display()))?;
    // 状态与录制目录统一使用绝对路径。
    let data_dir = std::fs::canonicalize(&data_dir).unwrap_or(data_dir);
    // 数据目录确定后再初始化日志: 文件日志位于 <data_dir>/logs。
    let log_file = logging::init(&data_dir);
    let recordings_dir = paths::load_recordings_dir(&data_dir)
        .unwrap_or_else(|| paths::default_recordings_dir(&data_dir));

    let server_info = ServerInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        data_dir: data_dir.display().to_string(),
        recordings_dir: recordings_dir.display().to_string(),
    };
    let shared = SharedState::new(server_info);
    load_persisted_dbc(&data_dir, &shared);
    let service = Arc::new(
        CanService::spawn(shared.clone(), recordings_dir.clone())
            .context("无法启动 CAN 工作线程")?,
    );
    let state = AppState {
        shared: shared.clone(),
        service: service.clone(),
        data_dir: data_dir.clone(),
    };

    let listener = TcpListener::bind((cli.host.as_str(), cli.port))
        .await
        .with_context(|| format!("无法监听 {}:{}", cli.host, cli.port))?;
    let address = listener.local_addr()?;
    let display_host = match cli.host.as_str() {
        "0.0.0.0" | "::" | "[::]" => "127.0.0.1",
        host => host,
    };
    let url = format!("http://{display_host}:{}/", address.port());
    // 启动日志/控制台统一打印用户实际指定的监听地址与端口, 便于排查。
    let listen_port = if cli.port == 0 {
        address.port()
    } else {
        cli.port
    };
    let listen = format!("{}:{}", cli.host, listen_port);
    println!("CAN Tools {} 已启动: {url}", env!("CARGO_PKG_VERSION"));
    println!("监听地址: {listen}");
    println!("数据目录: {}", data_dir.display());
    println!("录制目录: {}", recordings_dir.display());
    match &log_file {
        Some(path) => println!("运行日志: {}", path.display()),
        None => println!("运行日志: 仅控制台输出"),
    }
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        listen = %listen,
        host = %cli.host,
        port = listen_port,
        %url,
        data_dir = %data_dir.display(),
        recordings_dir = %recordings_dir.display(),
        log = log_file.as_ref().map_or("-", |path| path.to_str().unwrap_or("-")),
        "CAN Tools 启动"
    );
    if !cli.no_browser {
        open_browser(&url);
    }

    let app = server::router(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("Web 服务异常退出")?;
    service.shutdown().await;
    tracing::info!("已退出");
    Ok(())
}

/// 启动时加载 `<data_dir>/dbc` 下持久化的每通道 DBC 定义。
///
/// 文件名形如 `channel-<id>-<原名>.dbc`; 旧版单个 `.dbc` 文件按通道 0 兼容加载。
/// 读取或解析失败只记录告警, 不阻止服务启动。
fn load_persisted_dbc(data_dir: &Path, shared: &SharedState) {
    let directory = data_dir.join("dbc");
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!("无法读取 DBC 目录 {}: {error}", directory.display());
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                tracing::warn!("读取 DBC 目录项失败: {error}");
                continue;
            }
        };
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("dbc") {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let (channel, display_name) = channel_dbc_name(&file_name);
        let content = match std::fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) => {
                tracing::warn!("无法读取 DBC 文件 {}: {error}", path.display());
                continue;
            }
        };
        match dbc::parse(&display_name, &content) {
            Ok(definition) => shared.set_dbc(channel, Some(Arc::new(definition))),
            Err(error) => tracing::warn!("加载 DBC 失败: {error}"),
        }
    }
}

/// 从 `channel-<id>-<原名>.dbc` 解析通道与展示名; 旧文件按通道 0 处理。
fn channel_dbc_name(file_name: &str) -> (u8, String) {
    if let Some(rest) = file_name.strip_prefix("channel-") {
        if let Some((raw_channel, name)) = rest.split_once('-') {
            if let Ok(channel) = raw_channel.parse::<u8>() {
                if channel <= MAX_CHANNEL {
                    return (channel, name.to_string());
                }
            }
        }
    }
    (0, file_name.to_string())
}

/// 在图形会话中打开默认浏览器; 无桌面环境时静默跳过。
fn open_browser(url: &str) {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return;
        }
        let result = Command::new("xdg-open")
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(error) = result {
            tracing::warn!("无法打开浏览器: {error}");
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = url;
    }
}

/// 等待 Ctrl-C 或 SIGTERM。
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!("无法安装 Ctrl-C 处理器: {error}");
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => tracing::error!("无法安装 SIGTERM 处理器: {error}"),
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
      () = ctrl_c => {}
      () = terminate => {}
    }
    tracing::info!("收到退出信号");
}

#[cfg(test)]
mod tests {
    use super::{channel_dbc_name, Cli};
    use clap::Parser;

    #[test]
    fn default_host_listens_on_all_interfaces() {
        let cli = Cli::parse_from(["can-tools"]);
        assert_eq!(cli.host, "0.0.0.0");
        assert_eq!(cli.port, 8787);
    }

    #[test]
    fn explicit_host_and_port_are_kept_for_logging() {
        let cli = Cli::parse_from(["can-tools", "--host", "192.168.1.10", "--port", "9000"]);
        assert_eq!(cli.host, "192.168.1.10");
        assert_eq!(cli.port, 9000);
    }

    #[test]
    fn channel_dbc_name_parses_prefixed_files() {
        assert_eq!(
            channel_dbc_name("channel-0-demo.dbc"),
            (0, "demo.dbc".to_string())
        );
        assert_eq!(
            channel_dbc_name("channel-65-CAN-FD.dbc"),
            (65, "CAN-FD.dbc".to_string())
        );
    }

    #[test]
    fn channel_dbc_name_falls_back_to_channel_zero() {
        assert_eq!(
            channel_dbc_name("legacy.dbc"),
            (0, "legacy.dbc".to_string())
        );
        assert_eq!(
            channel_dbc_name("channel-99-too-big.dbc"),
            (0, "channel-99-too-big.dbc".to_string())
        );
        assert_eq!(
            channel_dbc_name("channel-x-name.dbc"),
            (0, "channel-x-name.dbc".to_string())
        );
    }
}
