//! 校验 staging.json 与 StagingManifest 契约一致（供 build/build-staging.sh 出包自检）。
//!
//! 用法：cargo run --release -p aos-installer-core --example validate_staging -- <path>
//! 解析失败（字段缺失/类型不符）时非零退出，构建脚本据此判失败。

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("用法: validate_staging <staging.json>");
        std::process::exit(2);
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("读取 {path} 失败: {e}");
            std::process::exit(1);
        }
    };
    match aos_installer_core::model::StagingManifest::from_json(&text) {
        Ok(m) => {
            println!(
                "staging.json OK: kernel={} stage={}MiB root_min={}MiB files={}",
                m.kernel,
                m.stage_img_bytes / (1 << 20),
                m.root_min_bytes / (1 << 20),
                m.files.len()
            );
        }
        Err(e) => {
            eprintln!("staging.json 不符合 StagingManifest 契约: {e}");
            std::process::exit(1);
        }
    }
}
