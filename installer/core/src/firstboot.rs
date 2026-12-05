//! 首启配置：owner.conf（格式与 aos-firstboot 消费端保持一致）、
//! firstboot.done 清理、SSH 加固启用、NetworkManager 连接文件。

use crate::cmd::Cmd;
use crate::model::{Account, Network};

/// owner.conf 内容。v1 格式：单引号包裹用户与哈希。
pub fn owner_conf(acc: &Account, hash: &str) -> String {
    format!(
        "AOS_LANG={}\nAOS_KEYBOARD={}\nAOS_TIMEZONE={}\nAOS_OWNER_USER='{}'\nAOS_OWNER_HASH='{}'\n",
        acc.lang, acc.keyboard, acc.timezone, acc.user, hash
    )
}

/// 口令哈希：openssl passwd -6 -stdin（暂存根已带 openssl）。
pub fn hash_cmd(password: &str) -> Cmd {
    Cmd::new(&["openssl", "passwd", "-6", "-stdin"], "生成 SHA-512 口令哈希")
        .with_stdin(Cmd::password_stdin(password))
}

/// 删除镜像残留的首启完成标记，确保 owner.conf 被消费（v1 华为回退演示账号教训）。
pub fn clean_firstboot_done_cmd(target_mnt: &str) -> Cmd {
    Cmd::sh(
        format!("rm -f {target_mnt}/ostree/deploy/*/var/lib/aos/firstboot.done"),
        "清理 firstboot.done",
    )
}

/// SSH 启用序列（chroot 前缀内执行）：主机密钥 → 服务自启 → 防火墙持久放行。
/// 全部来自 v1 真机教训：缺主机密钥 sshd 直接退出；默认防火墙拒绝入站。
/// 防火墙必须用 `firewall-offline-cmd`：`firewall-cmd` 是 D-Bus 客户端，chroot 里
/// firewalld 没运行，必然报 DBUS_ERROR（既不能 --reload 也不能 --permanent）。
/// 两条命令都缺失时只告警不中断安装——Fedora 默认 public 区本就放行 ssh。
pub fn enable_ssh_cmds(chroot_prefix: &str) -> Vec<Cmd> {
    vec![
        Cmd::new(&["chroot", chroot_prefix, "ssh-keygen", "-A"], "生成 sshd 主机密钥"),
        // 2026-12-05 真机 audit 实证：chroot 里 ssh-keygen 生成的主机密钥
        // 不带正确 SELinux 标签（ls -lZ 第三列为 ?），sshd_t 读时被拒
        // （avc: denied { read } name="ssh_host_rsa_key" exit=-13），sshd 无限重启刷屏、
        // 22 端口 refused。这里在 chroot 里 restorecon 打回 sshd_key_t。
        //
        // 注意（2026-12-05 二次取证）：这一步是「辅助保险」，不是根治。
        // 真机密钥 mtime 晚于安装阶段——ostree 首启把可写 /etc 里的密钥重新落位，
        // chroot 阶段打的标签会被覆盖。根治由镜像内 aos-ssh-relabel.service
        // （After=ssh-keygen.target Before=sshd.service，系统域 restorecon -RF /etc/ssh）
        // 在每次启动时完成，见 os/rootfs/usr/lib/systemd/system/。
        // 保留本步：能让「安装后立即 chroot 验证」以及非 ostree 场景直接受益，
        // 缺工具时告警不中断（与防火墙同样的降级策略）。
        Cmd::sh(
            format!(
                "if chroot {chroot_prefix} test -x /usr/sbin/restorecon; then\n\
                 \x20 chroot {chroot_prefix} /usr/sbin/restorecon -RF /etc/ssh\n\
                 else\n\
                 \x20 echo 'warning: 无 restorecon，ssh 主机密钥 SELinux 标签可能不正确'\n\
                 fi\n\
                 exit 0"
            ),
            "修复 ssh 主机密钥 SELinux 标签",
        ),
        Cmd::new(&["chroot", chroot_prefix, "systemctl", "enable", "sshd.service"], "启用 sshd"),
        Cmd::sh(
            format!(
                "if chroot {chroot_prefix} test -x /usr/bin/firewall-offline-cmd; then\n\
                 \x20 chroot {chroot_prefix} firewall-offline-cmd --zone=public --add-service=ssh\n\
                 else\n\
                 \x20 echo 'warning: 无 firewall-offline-cmd，依赖默认放行 ssh'\n\
                 fi\n\
                 exit 0"
            ),
            "防火墙持久放行 SSH（离线）",
        ),
    ]
}

/// 校验镜像内 aos-ssh-relabel.service 的关键契约（纯函数，便于单测）。
/// 该文件随 os/rootfs 进入正式镜像并在 Containerfile 里 enable；它才是 ssh
/// 主机密钥标签的根治手段（chroot restorecon 只是辅助保险，见 enable_ssh_cmds）。
/// 缺任何一条都会让真机在 enforcing 模式下 22 端口 refused。
pub fn validate_ssh_relabel_unit(text: &str) -> Result<(), String> {
    let must = [
        ("Before=sshd.service", "必须在 sshd 前打标签"),
        ("After=ssh-keygen.target", "必须在密钥生成后打标签"),
        ("restorecon -RF /etc/ssh", "必须以系统域递归修复 /etc/ssh 标签"),
        ("[Install]", "必须可被 systemctl enable"),
        ("WantedBy=multi-user.target", "必须挂进 multi-user.target"),
    ];
    for (needle, why) in must {
        if !text.contains(needle) {
            return Err(format!("aos-ssh-relabel.service 缺少 {needle:?}：{why}"));
        }
    }
    Ok(())
}

/// Wi-Fi 连接文件（NetworkManager keyfile 格式，权限须 0600）。
/// 返回 (相对 deployment /etc 的路径, 内容)。
pub fn nm_connection(net: &Network) -> Option<(String, String)> {
    match net {
        Network::Wifi { ssid, password } => Some((
            format!("NetworkManager/system-connections/aos-{ssid}.nmconnection"),
            format!(
                "[connection]\nid=aos-{ssid}\ntype=wifi\nssid={ssid}\n\n\
                 [wifi-security]\nkey-mgmt=wpa-psk\npsk={password}\n\n[wifi]\nmode=infrastructure\nssid={ssid}\n"
            ),
        )),
        _ => None,
    }
}

/// 主机名写入
pub fn hostname_cmd(chroot_prefix: &str, hostname: &str) -> Cmd {
    Cmd::sh(
        format!("echo {hostname} > {chroot_prefix}/etc/hostname"),
        "写入主机名",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Account;

    #[test]
    fn owner_format_matches_v1() {
        let acc = Account {
            user: "amy".into(),
            password: "x".into(),
            hostname: "h".into(),
            lang: "zh_CN.UTF-8".into(),
            keyboard: "us".into(),
            timezone: "Asia/Shanghai".into(),
        };
        let s = owner_conf(&acc, "$6$abc");
        assert_eq!(
            s,
            "AOS_LANG=zh_CN.UTF-8\nAOS_KEYBOARD=us\nAOS_TIMEZONE=Asia/Shanghai\nAOS_OWNER_USER='amy'\nAOS_OWNER_HASH='$6$abc'\n"
        );
    }

    #[test]
    fn ssh_sequence() {
        let cmds = enable_ssh_cmds("/mnt/os");
        assert_eq!(cmds.len(), 4);
        assert!(cmds[0].argv.join(" ").contains("ssh-keygen -A"));
        let rc = &cmds[1].argv[2];
        assert!(rc.contains("restorecon -RF /etc/ssh"), "密钥生成后必须 restorecon: {rc}");
        assert!(rc.contains("exit 0"), "缺 restorecon 时应告警而非中断: {rc}");
        let fw = &cmds[3].argv[2];
        assert!(fw.contains("firewall-offline-cmd --zone=public --add-service=ssh"));
        // chroot 内无 dbus：firewall-cmd 必然 DBUS_ERROR，--reload 更不可能
        assert!(!fw.contains("firewall-cmd --"), "不得调用 D-Bus 客户端: {fw}");
        assert!(!fw.contains("--reload"), "不应在 chroot 内 reload: {fw}");
        assert!(fw.contains("exit 0"), "缺离线工具时应告警而非中断安装");
    }

    #[test]
    fn ssh_relabel_unit_contract() {
        // include_str! 路径相对本文件（installer/core/src）。镜像内真实单元被改动、
        // 删行或放错目录时，这里编译期或运行期即失败，防止根治手段悄悄失效。
        const UNIT: &str = include_str!(
            "../../../os/rootfs/usr/lib/systemd/system/aos-ssh-relabel.service"
        );
        validate_ssh_relabel_unit(UNIT).expect("镜像内 ssh relabel 单元必须满足契约");
        // 负向：缺关键行必须报错
        assert!(validate_ssh_relabel_unit("[Unit]\n Description=bad\n").is_err());
    }

    #[test]
    fn wifi_keyfile() {
        let (path, content) = nm_connection(&Network::Wifi { ssid: "home".into(), password: "p1".into() }).unwrap();
        assert!(path.ends_with("aos-home.nmconnection"));
        assert!(content.contains("psk=p1"));
        assert!(nm_connection(&Network::Wired).is_none());
    }

    #[test]
    fn hash_stdin_no_newline() {
        assert_eq!(hash_cmd("pw\n").stdin.as_deref().unwrap(), b"pw");
    }
}
