# h2-certs — 包 H2 TLS 门禁测试证书（**test-only, never reuse**）

**警告：这些私钥与证书是公开入库的测试资产，只用于 host 单测与 QEMU 门禁的本地回环 fixture。
绝不可用于任何生产/真机服务、绝不可复用于其它系统、绝不可把对应 CA 加入系统信任库。**

- 用途：`build/agent-core/test-aos-net.sh`（python3 ssl fixture 与 `aos-tls-fixture`）验证
  `aos-net` 的 HTTPS 校验语义：`verify=20`（信错 CA/缺 CA）、`verify=62`（DNS 主机名不符，`set1_host` 路径，
  如 `https://localhost:PORT` 打 `leaf-wronghost`）、`verify=64`（IP 字面量不符，`set1_ip_asc` 路径，
  如 `https://127.0.0.1:PORT` 打 `leaf-wronghost`）、`verify=10`（过期）、EC/RSA 叶证成功、SNI / IP SAN 校验。
- 算法/窗口：
  - `ca.pem`/`ca.key`、`other-ca.pem`/`other-ca.key`：自签根（EC P-256，`CA:TRUE`，`2026-01-01`–`2046-01-01`）。
  - `leaf-ok.pem`/`.key`：EC P-256，SAN `DNS:aos.test,DNS:localhost,IP:127.0.0.1`，`ca.pem` 签发，同窗口。
  - `leaf-wronghost.pem`/`.key`：EC P-256，SAN 仅 `DNS:other.test`，`ca.pem` 签发，同窗口
    （用 `https://localhost` 打它 → 62；用 `https://127.0.0.1` 打它 → 64）。
  - `leaf-expired.pem`/`.key`：EC P-256，SAN 同 `leaf-ok`，`ca.pem` 签发，窗口 `2020-01-01`–`2021-01-01`（已过期）。
  - `leaf-ok-rsa.pem`/`.key`：RSA-2048，SAN 同 `leaf-ok`，`ca.pem` 签发，同窗口。
- 复现：`OPENSSL=openssl bash gen-h2-certs.sh`（需 OpenSSL >= 3.4；脚本强制 `OPENSSL_CONF=/dev/null`）。
  构建机上可用严格链自编 `/glibc-lab/p8-formal/prefix/bin/openssl`（3.5.10）：
  `OPENSSL=/glibc-lab/p8-formal/prefix/bin/openssl bash gen-h2-certs.sh`.
  注意 ECDSA/RSA 签名与密钥每次生成都不同，重跑后 `SHA256SUMS` 会变（语义不变）。
- 完整性：`SHA256SUMS` 为目录内除自身外全部文件的 sha256（`sha256sum -c SHA256SUMS` 自校）。
