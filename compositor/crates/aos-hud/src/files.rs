//! 底栏文件浏览器：目录读取与文件预览
//!
//! 只负责把磁盘上的目录与文件转换成可直接交给 Slint 的数据：
//! 目录列表、文本前若干行、缩放到面板尺寸的 RGBA 图片。
//! 音视频不在面板内播放，只给出信息并由合成器启动外部播放器。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use aos_shell_kit::i18n::Lang;

/// 目录列表每页行数（含 `..`）
pub const PAGE_SIZE: usize = 8;
/// 文本预览最多读取的字节数
const TEXT_BYTES: u64 = 96 * 1024;
/// 文本预览最多保留的行数
const TEXT_LINES: usize = 60;
/// 单行最多保留的字符数
const LINE_CHARS: usize = 240;
/// 图片预览的缩放上限（像素）
const IMAGE_MAX_W: u32 = 720;
const IMAGE_MAX_H: u32 = 480;

/// 交给 image crate 尝试解码的扩展名
const IMAGE_EXT: [&str; 6] = ["png", "jpg", "jpeg", "gif", "bmp", "webp"];
/// 音视频扩展名
const MEDIA_EXT: [&str; 12] = [
    "mp3", "ogg", "oga", "opus", "flac", "wav", "m4a", "aac", "mp4", "mkv", "webm", "mov",
];
/// 视频扩展名（其余媒体按音频展示）
const VIDEO_EXT: [&str; 5] = ["mp4", "mkv", "webm", "mov", "avi"];

/// 目录中的一行
#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    /// 是否为返回上级的 `..`
    pub parent: bool,
}

/// 文件预览结果
pub enum Preview {
    Text {
        text: String,
        detail: String,
    },
    Image {
        rgba: image::RgbaImage,
        detail: String,
    },
    Media {
        detail: String,
    },
    Unsupported {
        message: String,
        detail: String,
    },
}

/// 读取目录：`..` 在最前，其余目录优先、名称不区分大小写排序；隐藏文件不显示
pub fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    if let Some(parent) = dir.parent() {
        entries.push(Entry {
            name: "..".into(),
            path: parent.to_path_buf(),
            is_dir: true,
            size: 0,
            parent: true,
        });
    }

    let mut children = Vec::new();
    for item in fs::read_dir(dir)? {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = item.metadata() else { continue };
        let is_dir = meta.is_dir();
        children.push(Entry {
            name,
            path: item.path(),
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            parent: false,
        });
    }
    children.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries.extend(children);
    Ok(entries)
}

/// 人类可读的文件大小，如 `12B`、`3.4K`、`1.2M`
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "K", "M", "G"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes}B")
    } else if value < 10.0 {
        format!("{value:.1}{}", UNITS[unit])
    } else {
        format!("{value:.0}{}", UNITS[unit])
    }
}

/// 生成预览：图片优先，其次音视频，其余按文本读取
pub fn preview(path: &Path, lang: Lang) -> Preview {
    let size = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let en = lang.is_en();

    if IMAGE_EXT.contains(&extension.as_str()) {
        return match load_image(path) {
            Ok((rgba, width, height)) => Preview::Image {
                detail: if en {
                    format!("IMAGE  {width} x {height}  {}", format_size(size))
                } else {
                    format!("图片  {width} x {height}  {}", format_size(size))
                },
                rgba,
            },
            Err(error) => Preview::Unsupported {
                message: if en {
                    format!("IMAGE DECODE FAILED\n{error}")
                } else {
                    format!("图片解码失败\n{error}")
                },
                detail: if en {
                    format!("IMAGE  {}", format_size(size))
                } else {
                    format!("图片  {}", format_size(size))
                },
            },
        };
    }

    if MEDIA_EXT.contains(&extension.as_str()) {
        let kind = match (en, VIDEO_EXT.contains(&extension.as_str())) {
            (true, true) => "VIDEO",
            (true, false) => "AUDIO",
            (false, true) => "视频",
            (false, false) => "音频",
        };
        let player = media_player().unwrap_or(if en { "no player" } else { "无播放器" });
        return Preview::Media {
            detail: format!("{kind}  {}  {player}", format_size(size)),
        };
    }

    // P1 不内嵌 PDF 渲染：交给系统阅读器打开
    if extension == "pdf" {
        return Preview::Unsupported {
            message: if en {
                "PDF DOCUMENT\nPress OPEN to read"
            } else {
                "PDF 文档\n点「打开」用阅读器查看"
            }
            .into(),
            detail: format!("PDF  {}", format_size(size)),
        };
    }

    read_text(path, size, lang)
}

/// 文本预览：最多读 96KB、保留 60 行，去除控制字符并展开制表符
fn read_text(path: &Path, size: u64, lang: Lang) -> Preview {
    let en = lang.is_en();
    let detail = if en {
        format!("TEXT  {}", format_size(size))
    } else {
        format!("文本  {}", format_size(size))
    };
    let Ok(file) = fs::File::open(path) else {
        return Preview::Unsupported {
            message: (if en {
                "CANNOT OPEN FILE"
            } else {
                "无法打开文件"
            })
            .into(),
            detail,
        };
    };

    let mut buffer = Vec::new();
    if let Err(error) = file.take(TEXT_BYTES).read_to_end(&mut buffer) {
        return Preview::Unsupported {
            message: if en {
                format!("READ FAILED\n{error}")
            } else {
                format!("读取失败\n{error}")
            },
            detail,
        };
    }
    if buffer.contains(&0) {
        return Preview::Unsupported {
            message: (if en {
                "BINARY FILE - NO PREVIEW"
            } else {
                "二进制文件 - 无法预览"
            })
            .into(),
            detail,
        };
    }

    let truncated = size > buffer.len() as u64;
    let text = String::from_utf8_lossy(&buffer);
    let mut lines = 0;
    let mut out = String::new();
    for line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        if lines >= TEXT_LINES {
            break;
        }
        if lines > 0 {
            out.push('\n');
        }
        let clean: String = line
            .replace('\t', "    ")
            .chars()
            .filter(|c| !c.is_control())
            .take(LINE_CHARS)
            .collect();
        out.push_str(&clean);
        lines += 1;
    }
    if lines == 0 {
        out.push_str(if en {
            "(empty file)"
        } else {
            "（空文件）"
        });
    }

    let detail = if truncated {
        if en {
            format!("{detail}  (truncated)")
        } else {
            format!("{detail}  （已截断）")
        }
    } else {
        detail
    };
    Preview::Text { text: out, detail }
}

/// 解码图片并按比例缩放到预览上限
fn load_image(path: &Path) -> Result<(image::RgbaImage, u32, u32), String> {
    let decoded = image::open(path).map_err(|error| error.to_string())?;
    let (width, height) = (decoded.width(), decoded.height());
    let scale = (IMAGE_MAX_W as f32 / width as f32)
        .min(IMAGE_MAX_H as f32 / height as f32)
        .min(1.0);
    let target_w = ((width as f32 * scale).round() as u32).max(1);
    let target_h = ((height as f32 * scale).round() as u32).max(1);
    let rgba = decoded
        .resize_exact(target_w, target_h, image::imageops::FilterType::Triangle)
        .to_rgba8();
    Ok((rgba, width, height))
}

/// 找到可用的外部播放器
pub fn media_player() -> Option<&'static str> {
    ["mpv", "gst-play-1.0", "gst-launch-1.0"]
        .into_iter()
        .find(|name| in_path(name))
}

fn in_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

/// 按播放器生成启动命令，交给合成器 spawn
pub fn media_command(path: &Path, player: &str) -> Vec<String> {
    let file = path.to_string_lossy().into_owned();
    match player {
        "mpv" => vec![
            "mpv".into(),
            "--fs".into(),
            "--no-terminal".into(),
            // 强制 Wayland SHM：虚拟机/无 EGL 环境不会回落到 X11 而崩溃
            "--vo=wlshm".into(),
            file,
        ],
        "gst-play-1.0" => vec!["gst-play-1.0".into(), file],
        _ => vec![
            "gst-launch-1.0".into(),
            "playbin".into(),
            format!("uri={}", file_uri(path)),
        ],
    }
}

/// 把路径转成 `file://` URI（只转义 URL 不允许的字节）
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                uri.push(byte as char);
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}
