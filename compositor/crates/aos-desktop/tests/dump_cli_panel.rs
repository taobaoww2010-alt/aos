//! 包 G4「收起面板」CLI 级验收：直接运行编出的 `aos-desktop` 二进制，锁定
//! `--dump`（默认收起）与 `--dump --panel`（强制展开）的输出差异与 `DESKTOP_DUMP` 行格式。

use std::path::PathBuf;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_aos-desktop")
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aos-desktop-cli-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run_dump(out: &PathBuf, extra: &[&str]) -> (String, String, Vec<u8>) {
    let mut cmd = Command::new(bin());
    cmd.arg("--dump").arg(out);
    for a in extra {
        cmd.arg(a);
    }
    let o = cmd.output().expect("spawn aos-desktop");
    let stdout = String::from_utf8_lossy(&o.stdout).to_string();
    let stderr = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(o.status.success(), "dump 失败 rc={:?} stderr={stderr}", o.status.code());
    let bytes = std::fs::read(out).unwrap();
    (stdout, stderr, bytes)
}

#[test]
fn cli_dump_default_hidden_is_reproducible_and_panel_flag_differs() {
    let dir = tmpdir("panel");
    let a = dir.join("a.ppm");
    let b = dir.join("b.ppm");
    let p = dir.join("p.ppm");
    let common = ["--size", "1280x800", "--rot", "40", "--t", "2.0"];

    let (out_a, _, pa) = run_dump(&a, &common);
    let (_out_b, _, pb) = run_dump(&b, &common);
    // 顶栏右上角时钟取自墙钟（now_epoch），跨秒时两次运行会差在时钟像素上；
    // 因此逐字节一致性断言作用于顶栏以下区域（世界地图/粒子环/粒子流/底行输入行）。
    let header = b"P6\n1280 800\n255\n".len();
    let top = 64usize;
    let body_a = &pa[header + top * 1280 * 3..];
    let body_b = &pb[header + top * 1280 * 3..];
    assert_eq!(body_a, body_b, "默认 --dump（面板收起）两次应逐字节一致（顶栏以下区域）");
    assert!(out_a.contains(" panel=0 "), "默认 DESKTOP_DUMP 应含 panel=0: {out_a}");
    assert!(out_a.starts_with("DESKTOP_DUMP path="), "{out_a}");
    assert!(out_a.contains(" w=1280 h=800 rot_deg=40 t=2 panel=0 nonblack_pct="), "{out_a}");

    let mut with_panel = common.to_vec();
    with_panel.push("--panel");
    let (out_p, _, pp) = run_dump(&p, &with_panel);
    assert!(out_p.contains(" panel=1 "), "--panel DESKTOP_DUMP 应含 panel=1: {out_p}");
    assert_ne!(pa, pp, "--dump --panel 与默认（收起）画面应不同");
    assert_eq!(pa.len(), pp.len(), "两种状态 PPM 字节数相同（仅像素内容不同）");

    // 隐藏态与展开态：顶栏以下区域差异像素应显著（面板显隐 + 流避让矩形变化都会造成差异；
    // 顶栏右上角时钟取自墙钟，不计入）
    let mut diff = 0usize;
    for y in top..800usize {
        for x in 0..1280usize {
            let i = header + (y * 1280 + x) * 3;
            if pa[i..i + 3] != pp[i..i + 3] {
                diff += 1;
            }
        }
    }
    assert!(diff > 20000, "展开/收起差异像素应显著（{diff}）");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_help_mentions_panel_flag() {
    let o = Command::new(bin()).arg("--help").output().expect("spawn --help");
    assert!(o.status.success());
    let s = String::from_utf8_lossy(&o.stdout);
    assert!(s.contains("--panel"), "--help 应说明 --panel: {s}");
    assert!(s.contains("--t SEC"), "--help 应保留 --t: {s}");
}
