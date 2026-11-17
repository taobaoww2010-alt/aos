//! AOS Skills 仓库
//!
//! 技能是带 frontmatter 的目录（`SKILL.md` + 可选资源），用于让 Agent 学会
//! 在 AOS 里做应用、Shell 插件和主题。本工具只做本地文件操作，不联网。
//!
//! 用法：
//! ```text
//! aos-skills list
//! aos-skills install <name> [--opencode]
//! aos-skills new <app|plugin|theme> <name> [--dir PATH]
//! aos-skills path
//! aos-skills doctor
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

/// 镜像内置技能目录
const SYSTEM_DIR: &str = "/usr/share/aos/skills";
/// 允许脚手架化的技能类型
const KINDS: [&str; 3] = ["app", "plugin", "theme"];

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            print_usage();
            Ok(())
        }
        Some("list") => list(),
        Some("install") => install(&args[1..]),
        Some("new") => scaffold(&args[1..]),
        Some("path") => {
            println!("{}", bundled_dir().display());
            Ok(())
        }
        Some("doctor") => doctor(),
        Some(other) => bail!("未知命令：{other}（--help 查看用法）"),
    }
}

fn print_usage() {
    println!(
        "aos-skills {}\n\n\
         用法：\n\
         \x20 aos-skills list                         列出内置与已安装技能\n\
         \x20 aos-skills install <name> [--opencode]  安装到 ~/.local/share/aos/skills\n\
         \x20 aos-skills new <app|plugin|theme> <name> 在当前目录生成技能骨架\n\
         \x20 aos-skills path                         显示内置技能目录\n\
         \x20 aos-skills doctor                       检查目录与安装状态\n\n\
         \x20 --opencode  同时链接到 ~/.config/opencode/skills（OpenCode 全局技能目录）\n\
         \x20 --dir      new 的输出目录，默认当前目录",
        env!("CARGO_PKG_VERSION")
    );
}

#[derive(Debug)]
struct Skill {
    name: String,
    description: String,
    dir: PathBuf,
    source: &'static str,
}

fn list() -> Result<()> {
    // 已安装的同名技能优先展示，避免内置与用户目录重复
    let mut skills = scan_dir(&user_dir()?, "user");
    let installed: std::collections::HashSet<String> =
        skills.iter().map(|skill| skill.name.clone()).collect();
    skills.extend(
        scan_dir(&bundled_dir(), "builtin")
            .into_iter()
            .filter(|skill| !installed.contains(&skill.name)),
    );
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    if skills.is_empty() {
        println!("没有找到技能；内置目录：{}", bundled_dir().display());
        return Ok(());
    }
    println!("{:<18} {:<8} DESCRIPTION", "NAME", "SOURCE");
    for skill in skills {
        println!(
            "{:<18} {:<8} {}",
            skill.name, skill.source, skill.description
        );
    }
    println!("\n安装：aos-skills install <name>；脚手架：aos-skills new <app|plugin|theme> <name>");
    Ok(())
}

fn install(args: &[String]) -> Result<()> {
    let mut name = None;
    let mut link_opencode = false;
    for arg in args {
        match arg.as_str() {
            "--opencode" => link_opencode = true,
            other if !other.starts_with('-') => name = Some(other.to_string()),
            other => bail!("未知参数：{other}"),
        }
    }
    let name = name.context("需要技能名：aos-skills install <name>")?;
    let source = find_skill(&name).with_context(|| format!("找不到技能：{name}"))?;
    if source.source == "user" {
        println!("{} 已安装在 {}", name, source.dir.display());
        return Ok(());
    }

    let target = user_dir()?.join(&name);
    if target.exists() {
        fs::remove_dir_all(&target)
            .with_context(|| format!("覆盖旧版本失败：{}", target.display()))?;
    }
    copy_dir(&source.dir, &target)?;
    println!("已安装 {name} → {}", target.display());

    let opencode_dir = config_dir()?.join("opencode");
    if link_opencode || opencode_dir.is_dir() {
        let skills = opencode_dir.join("skills");
        fs::create_dir_all(&skills)?;
        let link = skills.join(&name);
        if link.exists() || link.symlink_metadata().is_ok() {
            let _ = fs::remove_file(&link);
        }
        if let Err(error) = std::os::unix::fs::symlink(&target, &link) {
            println!(
                "  OpenCode 链接失败（{}），可手动复制：{}",
                error,
                target.display()
            );
        } else {
            println!("  已链接到 {}", link.display());
        }
    } else {
        println!("  提示：加 --opencode 可链接到 ~/.config/opencode/skills");
    }
    Ok(())
}

fn scaffold(args: &[String]) -> Result<()> {
    let mut positional = Vec::new();
    let mut dir = PathBuf::from(".");
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dir" => {
                dir = PathBuf::from(iter.next().context("--dir 缺少路径参数")?);
            }
            other if other.starts_with('-') => bail!("未知参数：{other}"),
            other => positional.push(other.to_string()),
        }
    }
    if positional.len() != 2 {
        bail!("用法：aos-skills new <app|plugin|theme> <name>");
    }
    let kind = positional[0].as_str();
    let name = positional[1].as_str();
    if !KINDS.contains(&kind) {
        bail!("类型必须是 {} 之一", KINDS.join(" / "));
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        bail!("技能名只能用小写字母、数字和 -");
    }

    let target = dir.join(name);
    if target.exists() {
        bail!("目录已存在：{}", target.display());
    }
    fs::create_dir_all(&target)?;
    fs::write(target.join("SKILL.md"), template(kind, name))?;
    fs::create_dir_all(target.join("assets"))?;
    fs::write(
        target.join("assets/.keep"),
        "把模板、示例配置或截图放在这里，供 SKILL.md 引用。\n",
    )?;
    println!("已生成 {} 技能：{}", kind, target.display());
    println!("下一步：编辑 SKILL.md 的 description 与步骤，然后 aos-skills install {name}");
    Ok(())
}

fn doctor() -> Result<()> {
    let bundled = bundled_dir();
    let user = user_dir()?;
    println!("内置目录：{} {}", bundled.display(), exists(&bundled));
    println!("用户目录：{} {}", user.display(), exists(&user));
    println!(
        "OpenCode 技能目录：{} {}",
        config_dir()?.join("opencode").join("skills").display(),
        exists(&config_dir()?.join("opencode"))
    );
    println!(
        "内置技能 {} 个，已安装 {} 个",
        count(&bundled),
        count(&user)
    );
    if !bundled.is_dir() {
        println!("提示：源码仓库里运行可设置 AOS_SKILLS_DIR=$PWD/skills");
    }
    Ok(())
}

fn exists(path: &Path) -> &'static str {
    if path.exists() {
        "存在"
    } else {
        "缺失"
    }
}

fn count(dir: &Path) -> usize {
    scan_dir(dir, "x").len()
}

/// 收集目录下的技能（每个子目录一个 SKILL.md）
fn scan_dir(dir: &Path, source: &'static str) -> Vec<Skill> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut skills = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Ok(text) = fs::read_to_string(path.join("SKILL.md")) else {
            continue;
        };
        let Some((name, description)) = parse_meta(&text) else {
            continue;
        };
        skills.push(Skill {
            name,
            description,
            dir: path,
            source,
        });
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

fn find_skill(name: &str) -> Option<Skill> {
    scan_dir(&bundled_dir(), "builtin")
        .into_iter()
        .chain(scan_dir(&user_dir().ok()?, "user"))
        .find(|skill| skill.name == name)
}

/// 解析 frontmatter 里的 `name` 与 `description`
fn parse_meta(text: &str) -> Option<(String, String)> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut name = None;
    let mut description = None;
    for line in lines {
        let line = line.trim();
        if line == "---" {
            break;
        }
        if let Some(value) = line.strip_prefix("name:") {
            name = Some(clean(value));
        } else if let Some(value) = line.strip_prefix("description:") {
            description = Some(clean(value));
        }
    }
    Some((name?, description.unwrap_or_default()))
}

fn clean(value: &str) -> String {
    value
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_string()
}

fn template(kind: &str, name: &str) -> String {
    let (title, steps) = match kind {
        "app" => (
            "AOS 应用",
            "1. 确定应用是 Shell 组件（Slint + aos-shell-kit）还是普通 Wayland 客户端\n\
             2. 普通应用提供 .desktop 文件与图标，安装到 /usr/share/applications\n\
             3. Shell 组件按 `compositor/crates/aos-launcher` 的结构建 crate 与 build.rs\n\
             4. 在 build/build-shell.sh、os/Containerfile、menu.toml 中登记\n\
             5. 在 164 上 fmt / clippy / test / build-shell，再热部署到灰度 VM 验收",
        ),
        "plugin" => (
            "AOS Shell 插件",
            "1. 以独立进程运行，使用 `aos-shell-kit` 的 `ShellApp`，不要依赖 Smithay\n\
             2. 选择 layer（bar=top，面板=overlay）与键盘交互方式\n\
             3. 通过 `aos-ipc` 的 Event/Request 与合成器通信，不直接操作窗口\n\
             4. 增加 systemd user 单元并挂到 `aos-shell.target`\n\
             5. 按 `Super+Shift+Space` 等入口在 `keybindings.rs` 注册动作\n\
             6. 164 构建 + VM 热部署截图验收",
        ),
        _ => (
            "AOS 主题",
            "1. 颜色与尺寸集中在 `aos-shell-kit/ui/theme.slint` 的 `Theme` global\n\
             2. 明暗两套色值都给出，组件只引用 `Theme.*`，不要写死颜色\n\
             3. 需要新令牌时先加到 Theme，再改各 Shell 组件\n\
             4. 主题切换走 `Super+Shift+D` 与 IPC `ToggleTheme`\n\
             5. 灰度 VM 逐进程检查顶栏、启动器、通知、控制中心、Agent 面板",
        ),
    };
    format!(
        "---\nname: {name}\ndescription: {title}技能（{kind}）。说明何时使用、关键文件与验收步骤。\n---\n\n\
         # {title} · {name}\n\n\
         ## 何时使用\n\n\
         当用户要在 AOS 中创建或修改{title}时使用本技能。\n\n\
         ## 步骤\n\n{steps}\n\n\
         ## 约束\n\n\
         - 不新增未缓存的 Rust 依赖；离线构建用 `cargo --offline`\n\
         - Shell 进程不得依赖 Smithay，合成器代码不得依赖 Slint\n\
         - 所有用户可见文案保持中文，代码标识符用英文\n\n\
         ## 验收\n\n\
         - 164：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`\n\
         - 灰度 VM 热部署并截图，记录到 `build/output/`\n"
    )
}

fn bundled_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AOS_SKILLS_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    let system = PathBuf::from(SYSTEM_DIR);
    if system.is_dir() {
        return system;
    }
    PathBuf::from("skills")
}

fn user_dir() -> Result<PathBuf> {
    Ok(home_dir()?.join(".local/share/aos/skills"))
}

fn config_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Ok(PathBuf::from(dir));
        }
    }
    Ok(home_dir()?.join(".config"))
}

fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .context("HOME 未设置")
}

/// 递归复制目录
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).with_context(|| format!("创建目录失败：{}", to.display()))?;
    for entry in fs::read_dir(from).with_context(|| format!("读取失败：{}", from.display()))? {
        let entry = entry?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &target)?;
        } else {
            fs::copy(&path, &target).with_context(|| format!("复制失败：{}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("aos-skills-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 解析_frontmatter() {
        let text = "---\nname: demo\ndescription: \"示例技能\"\n---\n\n# 内容\n";
        let (name, description) = parse_meta(text).unwrap();
        assert_eq!(name, "demo");
        assert_eq!(description, "示例技能");
        assert!(parse_meta("# 无 frontmatter").is_none());
        assert!(parse_meta("---\ndescription: 缺少名字\n---").is_none());
    }

    #[test]
    fn 扫描目录只收有效技能() {
        let dir = temp_dir("scan");
        fs::create_dir_all(dir.join("one")).unwrap();
        fs::write(
            dir.join("one/SKILL.md"),
            "---\nname: one\ndescription: 技能一\n---\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("bad")).unwrap();
        fs::write(dir.join("bad/SKILL.md"), "没有 frontmatter").unwrap();
        fs::create_dir_all(dir.join("empty")).unwrap();

        let skills = scan_dir(&dir, "builtin");
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "one");
        assert_eq!(skills[0].description, "技能一");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn 复制目录保留文件() {
        let dir = temp_dir("copy");
        let from = dir.join("src");
        fs::create_dir_all(from.join("assets")).unwrap();
        fs::write(from.join("SKILL.md"), "content").unwrap();
        fs::write(from.join("assets/keep"), "x").unwrap();

        let to = dir.join("dst");
        copy_dir(&from, &to).unwrap();
        assert_eq!(fs::read_to_string(to.join("SKILL.md")).unwrap(), "content");
        assert!(to.join("assets/keep").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn 模板包含类型与验收命令() {
        for kind in KINDS {
            let text = template(kind, "demo");
            assert!(text.starts_with("---\nname: demo\ndescription:"));
            assert!(text.contains("cargo clippy"));
            assert!(text.contains("灰度 VM"));
        }
        assert!(template("app", "x").contains("Slint"));
        assert!(template("plugin", "x").contains("aos-shell-kit"));
        assert!(template("theme", "x").contains("theme.slint"));
    }
}
