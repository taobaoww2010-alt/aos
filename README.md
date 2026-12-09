# AOS

自研 Linux 桌面系统。不可变底座 + 自研 Wayland 合成器 + 内置 Agent 运行时。

## 这是什么

AOS 不是又一个发行版，而是一套"整机产品"的尝试：从引导链、安装器、桌面合成器到 Agent 运行时，全部自己实现或深度定制，目标是让一台机器开箱即是一个能干活的工作站。

| 层 | 实现 |
|---|---|
| 底座 | Fedora bootc（ostree 不可变镜像），`/usr` 只读，回滚以 deployment 为单位 |
| 合成器 | Rust + Smithay 自研 `aos-comp`，Wayland，自带顶栏 / HUD / 通知中心 / 星图工作区 |
| 安装器 | Windows 侧 `aos-winboot` + 目标机 `aos-setup`，支持双系统并存与无人值守 |
| Agent | `aos-agentd` + 多个 Agent 面板，内置模型接入与工具调用 |

## 目录结构

```
compositor/     Rust workspace：合成器、顶栏、HUD、通知、Agent 面板
installer/      v2 安装器：winboot（Windows 端）/ core（分区与 BLS）/ setup（目标机）
os/             Containerfile 与 rootfs 覆盖（systemd 单元、配置）
build/          构建脚本（镜像、安装器、staging、i915 补丁模块）
docs/           设计文档与已知问题台账
specs/          阶段性需求与任务拆解
```

## 构建

镜像构建需要 Linux + rootful podman：

```bash
./build/build-root-image.sh      # 构建 bootc 镜像
./build/build-installer.sh       # 构建安装器
./build/build-staging.sh         # 构建 staging 镜像（安装时写入 AOSSTAGE 分区）
```

合成器单独构建：

```bash
./build/build-shell.sh           # cargo build --workspace --release
```

## 上手

- [**AOS 使用手册**](docs/guide.md) —— 桌面构成、快捷键总表、每个功能配实际界面截图
- [**功能演示视频**](docs/guide/aos-features-demo.mp4) —— 18 个功能、1080p / 64 秒的真实界面演示
- [安装指南](docs/install.md) —— Windows 免 U 盘安装 / U 盘 ISO

## 已适配硬件

**华为 MateBook E 2023（DRR-WXX）** —— Intel Alder Lake-P + 2560×1600 DSI OLED（dual-link DSC + command mode）。

这块屏在标准 i915 上起不来，需要下游 DSI 补丁。完整排查过程（四层独立故障、源码级根因、验证数据）见：

- [让华为 MateBook E 2023 的内屏亮起来](docs/bringup-drr-wxx-dsi-oled.md)
- [已知问题台账](docs/known-issues.md)

## 许可

**非商业使用免费，商业使用需授权。**

采用 [PolyForm Noncommercial License 1.0.0](LICENSE)（附 Required Notice）。个人学习、研究、教学、非营利组织可自由使用与修改；公司或其他商业实体的任何使用（含内部使用）需事先取得书面授权，通过 GitHub 联系所有者。

中文速览见 [LICENSE.zh-CN.md](LICENSE.zh-CN.md)。2026-12-08 之前按 MIT 取得的代码副本，其授权仍然有效，见 [LICENSE-MIT](LICENSE-MIT)。

> 注意：限制商用的协议不属于 OSI 开源定义，本项目现在属于源码可见（source-available）授权，不再是 OSI 认证开源项目。
