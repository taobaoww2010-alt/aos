//! 屏幕键盘布局
//!
//! 键位取 eDEX-UI 自带的 Dvorak 布局（`en-DVORAK.json`），
//! 与截图里 "tron-disrupted + DVORAK keyboard" 的组合一致。
//! `code` 是发给合成器的字符或特殊键名。

/// 一个按键
pub struct KeyDef {
    /// 普通状态显示的文字
    pub label: &'static str,
    /// 按住 Shift 时显示 / 输入的字符（无则留空）
    pub shifted: &'static str,
    /// 发给合成器的字符或特殊键名
    pub code: &'static str,
    /// 相对标准键宽（1.0 为一格）
    pub wide: f32,
    /// 是否为字母键：大小写由 Shift / Caps 决定
    pub letter: bool,
}

/// 五行键位
pub struct Rows {
    pub numbers: Vec<KeyDef>,
    pub upper: Vec<KeyDef>,
    pub home: Vec<KeyDef>,
    pub lower: Vec<KeyDef>,
    pub space: Vec<KeyDef>,
}

const fn key(label: &'static str, shifted: &'static str, code: &'static str, wide: f32) -> KeyDef {
    KeyDef {
        label,
        shifted,
        code,
        wide,
        letter: false,
    }
}

const fn letter(label: &'static str, code: &'static str) -> KeyDef {
    KeyDef {
        label,
        shifted: "",
        code,
        wide: 1.0,
        letter: true,
    }
}

pub fn rows() -> Rows {
    Rows {
        // 数字行在 Dvorak 里多出 [ ]，原来的 - = 移到主行
        numbers: vec![
            key("ESC", "", "ESC", 1.3),
            key("`", "~", "`", 1.0),
            key("1", "!", "1", 1.0),
            key("2", "@", "2", 1.0),
            key("3", "#", "3", 1.0),
            key("4", "$", "4", 1.0),
            key("5", "%", "5", 1.0),
            key("6", "^", "6", 1.0),
            key("7", "&", "7", 1.0),
            key("8", "*", "8", 1.0),
            key("9", "(", "9", 1.0),
            key("0", ")", "0", 1.0),
            key("[", "{", "[", 1.0),
            key("]", "}", "]", 1.0),
            key("BACK", "", "BACK", 1.6),
        ],
        upper: vec![
            key("TAB", "", "TAB", 1.4),
            key("'", "\"", "'", 1.0),
            key(",", "<", ",", 1.0),
            key(".", ">", ".", 1.0),
            letter("P", "p"),
            letter("Y", "y"),
            letter("F", "f"),
            letter("G", "g"),
            letter("C", "c"),
            letter("R", "r"),
            letter("L", "l"),
            key("/", "?", "/", 1.0),
            key("=", "+", "=", 1.0),
            key("ENTER", "", "ENTER", 1.7),
        ],
        home: vec![
            key("CAPS", "", "CAPS", 1.5),
            letter("A", "a"),
            letter("O", "o"),
            letter("E", "e"),
            letter("U", "u"),
            letter("I", "i"),
            letter("D", "d"),
            letter("H", "h"),
            letter("T", "t"),
            letter("N", "n"),
            letter("S", "s"),
            key("-", "_", "-", 1.0),
            key("\\", "|", "\\", 1.0),
        ],
        lower: vec![
            key("SHIFT", "", "SHIFT", 1.7),
            key("<", ">", "<", 1.0),
            key(";", ":", ";", 1.0),
            letter("Q", "q"),
            letter("J", "j"),
            letter("K", "k"),
            letter("X", "x"),
            letter("B", "b"),
            letter("M", "m"),
            letter("W", "w"),
            letter("V", "v"),
            letter("Z", "z"),
            key("SHIFT", "", "SHIFT", 1.7),
            key("UP", "", "UP", 1.0),
        ],
        space: vec![
            key("CTRL", "", "CTRL", 1.4),
            key("FN", "", "FN", 1.0),
            key("SPACE", "", "SPACE", 6.2),
            key("ALT GR", "", "ALT", 1.4),
            key("CTRL", "", "CTRL", 1.4),
            key("LEFT", "", "LEFT", 1.0),
            key("DOWN", "", "DOWN", 1.0),
            key("RIGHT", "", "RIGHT", 1.0),
        ],
    }
}
