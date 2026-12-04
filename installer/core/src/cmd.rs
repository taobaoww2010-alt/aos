use std::fmt;

/// 一条待执行的系统命令。核心逻辑只构造、不执行；执行发生在 setup/winboot。
/// `stdin` 用于传递口令等敏感输入（cryptsetup --key-file - 教训：不得带尾部换行）。
#[derive(Clone, PartialEq, Eq)]
pub struct Cmd {
    /// 完整 argv（argv[0] 为程序名）
    pub argv: Vec<String>,
    /// 需要写入 stdin 的字节（如 LUKS 口令）
    pub stdin: Option<Vec<u8>>,
    /// 人类可读说明，用于进度展示与日志
    pub note: String,
}

impl Cmd {
    pub fn new(argv: &[&str], note: impl Into<String>) -> Self {
        Self { argv: argv.iter().map(|s| s.to_string()).collect(), stdin: None, note: note.into() }
    }

    pub fn with_stdin(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(bytes.into());
        self
    }

    /// 管道命令：以 `sh -c "a | b | c"` 执行。各段自动加引号。
    pub fn pipeline(parts: &[&[&str]], note: impl Into<String>) -> Self {
        let joined = parts
            .iter()
            .map(|p| p.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join(" | ");
        Self { argv: vec!["sh".into(), "-c".into(), joined], stdin: None, note: note.into() }
    }

    /// 以 sh -c 执行任意脚本片段（仅用于 glob 展开等确需 shell 语义的场景）。
    pub fn sh(script: impl Into<String>, note: impl Into<String>) -> Self {
        let s: String = script.into();
        Self { argv: vec!["sh".into(), "-c".into(), s], stdin: None, note: note.into() }
    }

    /// 通过 stdin 传口令：去除尾部换行（v1 cryptsetup --key-file 教训）。
    pub fn password_stdin(pw: &str) -> Vec<u8> {
        pw.trim_end_matches(['\n', '\r']).as_bytes().to_vec()
    }
}

impl fmt::Debug for Cmd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不打印 stdin 内容，避免口令进日志
        write!(f, "Cmd({:?}) /* {} */", self.argv, self.note)
    }
}

fn shell_quote(a: &str) -> String {
    if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=+:@%".contains(c)) {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipeline_quotes_special_chars() {
        let c = Cmd::pipeline(&[&["zstd", "-dc", "/tmp/a b.img"], &["dd", "of=/dev/x1"]], "x");
        assert_eq!(c.argv[2], "zstd -dc '/tmp/a b.img' | dd of=/dev/x1");
    }

    #[test]
    fn password_stdin_strips_newlines() {
        assert_eq!(Cmd::password_stdin("secret\n"), b"secret");
        assert_eq!(Cmd::password_stdin("secret\r\n"), b"secret");
    }

    #[test]
    fn debug_hides_stdin() {
        let c = Cmd::new(&["cryptsetup", "open"], "x").with_stdin(b"secret".to_vec());
        assert!(!format!("{c:?}").contains("secret"));
    }
}
