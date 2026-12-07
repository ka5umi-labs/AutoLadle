use std::io;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("配置错误：{0}")]
    Config(String),
    #[error("窗口或系统操作失败：{0}")]
    Platform(String),
    /// Input attempt failed or was interrupted; re-observe at the usual cadence,
    /// not the exponential window/capture outage backoff.
    #[error("输入未完成：{0}")]
    Input(String),
    #[error("截图期间客户区尺寸或位置发生变化，请重新定位")]
    CaptureGeometryChanged,
    #[error("界面错误：{0}")]
    Ui(String),
    #[error("工作线程已退出")]
    Disconnected,
    #[error("文件操作失败：{0}")]
    Io(#[from] io::Error),
    #[error("TOML 格式错误：{0}")]
    Toml(#[from] toml::de::Error),
    #[error("配置序列化失败：{0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("JSON 格式错误：{0}")]
    Json(#[from] serde_json::Error),
    #[error("图像处理失败：{0}")]
    Image(#[from] image::ImageError),
}

#[cfg(windows)]
impl AppError {
    /// When adding context to a platform error, keep its category prefix once.
    pub(crate) fn detail(&self) -> &dyn std::fmt::Display {
        match self {
            Self::Platform(message) => message,
            error => error,
        }
    }
}

pub type Result<T> = std::result::Result<T, AppError>;
