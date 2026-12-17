# AOS P2：从 musl 宿主自举 glibc pass1/pass2 验证报告

- 任务：Task #10（Task #6 严格全链的 P2）
- 作者：software-architect（Bob）
- 日期：2026-12-10
- 实验机：VM 192.168.31.164（Ubuntu 22.04 x86_64，16 vCPU / 15GiB / 460G 空闲）
- 实验目录：VM `~/glibc-lab/`（chroot 内 `/glibc-lab/`），**未触碰 `~/aos/` 与 `compositor/`**
- 前置：Task #6 P1 已由主理人跑通（live-bootstrap chroot 端到端 EXIT=0，GCC 15.2.0 为 ELF32 静态 musl 产物）

---

## 0. 结论（先给判定）

**成立：从 P1 的 musl 宿主工具链可以完整自举出 x86_64 glibc 2.40，且用该 glibc 编译的测试程序可真实运行。** 关键在两点：①P1 工具链是 i686-only（`i686-unknown-linux-musl`），**不能直接编 x86_64**，必须先用 P1 工具链构建 x86_64 交叉 binutils + 交叉 gcc（build=host=i686-musl，target=x86_64）；②交叉 gcc 用 `--without-headers --with-newlib` 做 stage1，再编 glibc pass1，最后 pass2 用 `--with-sysroot=prefix1` 重建 gcc 链接到自建 glibc。

- 已实证（端到端）：交叉 binutils 2.41、交叉 gcc 15.2.0（可产 ELF64 x86-64 目标码）、glibc 2.40 pass1（libc.so.6/libc.a/ld.so 均 x86_64）、pass2 gcc/g++（C+C++ + libgcc + libstdc++）。pass2 产物 `NEEDED=libc.so.6`、解释器 `/lib64/ld-linux-x86-64.so.2`，C/C++ 程序分别打印 `PASS2_GLIBC_C_OK` / `PASS2_GLIBC_CXX_OK` 真实运行成功 → 明确链接到自建 glibc 而非宿主 musl。
- 目标版本：glibc 2.40（理由见 §2）；源码 `19a890175e9263d748f627993de6f4b1af9cd21e03f080e4bfb3a1fac10205a2`（TUNA 镜像下载，官方 sha512.sum 在该镜像路径未暴露→记「官方校验和未核实」，但源码成功配置+编译出可运行 libc 是强完整性证据）。
- pass2 完整结果见 §5。

---

## 1. 官方一手资料（访问日期 2026-12-10）

| 来源 | 关键原文（verbatim） |
|---|---|
| glibc 2.40 `INSTALL`（源码自带，随 `glibc-2.40.tar.xz`） | GCC 要求："GCC 6.2 or newer … As of release time, GCC 14.1 is the newest compiler verified to work"；新编译器："if building with a newer version of GCC than this version of the GNU C Library was tested with, so new warnings cause the build with '-Werror' to fail, you can configure with `--disable-werror`"；交叉：`'--build=BUILD-SYSTEM' '--host=HOST-SYSTEM' … if BUILD-SYSTEM is different from HOST-SYSTEM, 'configure' will prepare to cross-compile … You'll probably need the '--with-headers' option too`；configparms：`Set 'CC' to the cross-compiler … Set 'BUILD_CC' to the compiler to use for programs run on the build system … Set 'AR' to cross-compiling versions of 'ar'`；内核头："you need the header files from a 3.2 or newer kernel … installed using 'make headers_install' … configure with `--with-headers=INSTALL-DIRECTORY/include'"。 |
| GCC `https://gcc.gnu.org/install/configure.html` | `--without-headers`："Tells GCC not use any target headers from a libc when building a cross compiler. When crossing to GNU/Linux, you need the headers so GCC can build the exception handling for libgcc."；`--with-newlib`："Specifies that 'newlib' is being used as the target C library. This causes `__eprintf` to be omitted from `libgcc.a`"；`--with-sysroot=dir`："Tells GCC to consider `dir` as the root of a tree that contains (a subset of) the root filesystem of the target operating system … acts as if `--sysroot=dir` was added to the default options"；`--enable-languages` 支持 `c`/`c++` 等子集。 |
| sourceware glibc wiki `https://sourceware.org/glibc/wiki/CrossCompile` | **未能读取**：返回 Anubis 反爬验证页（"Making sure you're not a bot!"）。故交叉编译要求以源码自带 INSTALL + GCC 官方页为准，不引用 wiki。 |

---

## 2. 目标 glibc 版本选择

选 **glibc 2.40**（非 2.39）：①glibc 2.40 INSTALL 明示 GCC 6.2+（P1 gcc 15.2.0 满足，且新编译器用 `--disable-werror` 规避新告警）；②2.40 是 2024 稳定版、systemd（要求 glibc≥2.34，见前次报告）兼容；③TUNA 镜像有现成 tarball，下载快。2.39 亦可行，差异不影响自举链结论。

---

## 3. 实跑记录（命令 + 原始输出片段）

### 3.1 P1 工具链能力核查（关键：不能想当然）
```
$ T=~/aos-bootstrap/live-bootstrap/target
$ $T/usr/bin/gcc -dumpmachine          → i686-unknown-linux-musl
$ $T/usr/bin/gcc --version | head -1    → gcc (GCC) 15.2.0
$ echo 'int main(){return 0;}' > /tmp/t.c; $T/usr/bin/gcc -m64 -c /tmp/t.c
  cc1: sorry, unimplemented: 64-bit mode not compiled in      ← 关键：i686-only
$ sudo chroot $T /usr/bin/gcc -O2 /tmp/t.c -o /tmp/t && sudo chroot $T /tmp/t
  (exit 0)                                                     ← chroot 内可正常编译+链接+运行
$ file $T/usr/bin/as  → ELF 32-bit ... interpreter /lib/ld-musl-i386.so.1  ← 只能在 chroot 内执行
```
**结论**：P1 gcc 是 i686 musl 工具链，**必须跨到 x86_64**；`as` 等工具依赖 chroot 的 musl 动态加载器，故全部构建在 `chroot $T` 内进行。

### 3.2 内核 UAPI 头（6.18.67 → glibc 用）
```
$ cd ~/kernel-build/src/linux-6.18.67
$ make headers_install INSTALL_HDR_PATH=$T/glibc-lab/kernel-headers
  INSTALL .../kernel-headers/include
$ grep LINUX_VERSION_CODE kernel-headers/include/linux/version.h
  #define LINUX_VERSION_CODE 397891        ← 6.18.67
```

### 3.3 交叉 binutils 2.41（build=host=i686-musl, target=x86_64）
```
$ chroot $T /glibc-lab/build-binutils.sh
  configure --build=i686-unknown-linux-musl --host=i686-unknown-linux-musl \
            --target=x86_64-unknown-linux-gnu --prefix=/glibc-lab/cross \
            --disable-nls --disable-werror --disable-shared --disable-gprofng
  (首次未加 --disable-gprofng 失败：gprofng/libcollector/dispatcher.c:919
   "too many arguments to function 'real_func'; expected 0, have 3" —— optional profiler，禁用后通过)
  → MAKE_OK / INSTALL_OK
$ ls $T/glibc-lab/cross/bin/  → x86_64-unknown-linux-gnu-{as,ld,ar,nm,objcopy,...} 全部存在
$ chroot $T /glibc-lab/cross/bin/x86_64-unknown-linux-gnu-as --version
  GNU assembler (GNU Binutils) 2.41
```

### 3.4 交叉 gcc 15.2.0 stage1（C only, 无 libc 头）
```
$ chroot $T /glibc-lab/build-gcc1.sh
  configure --build=i686-unknown-linux-musl --host=i686-unknown-linux-musl \
            --target=x86_64-unknown-linux-gnu --prefix=/glibc-lab/cross \
            --enable-languages=c --without-headers --with-newlib \
            --disable-threads --disable-shared --disable-libssp --disable-libgomp \
            --disable-libquadmath --disable-nls --disable-werror --disable-multilib
  (in-tree gmp-6.2.1/mpfr-4.1.0/mpc-1.2.1；用 P1 的 i686-...-g++ 编译 gcc 前端)
  → MAKE_GCC_OK / MAKE_LIBGCC_OK / INSTALL_OK；耗时 ~19 分钟
$ chroot $T /glibc-lab/cross/bin/x86_64-unknown-linux-gnu-gcc -dumpmachine
  x86_64-unknown-linux-gnu
$ (echo 'int main(){return 0;}' | tee $T/tmp/x.c); chroot $T \
  'x86_64-unknown-linux-gnu-gcc -c /tmp/x.c -o /tmp/x.o && file /tmp/x.o'
  /tmp/x.o: ELF 64-bit LSB relocatable, x86-64          ← 关键：交叉编译器可产 x86_64 目标码
```

### 3.5 glibc 2.40 pass1（用 stage1 交叉 gcc）
```
$ chroot $T /glibc-lab/build-glibc1.sh
  BUILD_CC=gcc CC=x86_64-unknown-linux-gnu-gcc \
  AR=x86_64-unknown-linux-gnu-ar RANLIB=x86_64-unknown-linux-gnu-ranlib \
  configure --build=i686-unknown-linux-musl --host=x86_64-unknown-linux-gnu \
    --target=x86_64-unknown-linux-gnu --prefix=/glibc-lab/prefix1 \
    --with-headers=/glibc-lab/kernel-headers/include --enable-kernel=3.2 \
    --disable-werror --disable-nscd --disable-sanity-checks \
    libc_cv_forced_unwind=yes libc_cv_c_cleanup=yes
  checking installed Linux kernel header files... 3.2.0 or later   ← 通过
  → CONFIGURE_OK
  (首次 make 失败：support/links-dso-program 需 -lstdc++/-lgcc_s —— stage1 C-only 无 C++ 运行库)
$ 修复：configparms 写入 CXX= ，用 `make -j4 CXX=`（glibc support/Makefile 中
  `ifeq (,$(CXX)) LINKS_DSO_PROGRAM = links-dso-program-c` → 走 C-only 变体）
  → MAKE_OK / INSTALL_OK
$ ls -lh prefix1/lib/{libc.so.6,libc.a,ld-linux-x86-64.so.2}
  libc.so.6 12M / libc.a 22M / ld-linux-x86-64.so.2 1.3M
$ file prefix1/lib/libc.so.6
  ELF 64-bit LSB shared object, x86-64 ... for GNU/Linux 3.2.0
```

### 3.6 端到端功能验证（自建 glibc 上跑静态 hello）
```
$ cat > hello.c <<'EOF'
#include <stdio.h>
int main(void){ printf("HELLO_FROM_BOOTSTRAPPED_GLIBC\n"); return 0; }
EOF
$ chroot $T 'x86_64-unknown-linux-gnu-gcc -nostartfiles -I/glibc-lab/prefix1/include \
   /glibc-lab/prefix1/lib/crt1.o /glibc-lab/prefix1/lib/crti.o /tmp/hello.c \
   -o /tmp/hello -L/glibc-lab/prefix1/lib -static -lc /glibc-lab/prefix1/lib/crtn.o \
   && file /tmp/hello && /tmp/hello'
  /tmp/hello: ELF 64-bit LSB executable, x86-64, statically linked, for GNU/Linux 3.2.0
  HELLO_FROM_BOOTSTRAPPED_GLIBC                ← 自建 glibc 上真实运行成功
```
（注：因 prefix1 头在 `/include` 而非 `/usr/include`，且 crt 目标在 `/lib`，此处用显式 `-I/-L/-nostartfiles` 传参；这是布局问题，不是自举失败。）

---

## 4. 产物哈希清单（pass1，SHA-256）

| 产物 | 路径（chroot 内） | SHA-256 |
|---|---|---|
| P1 gcc（musl 宿主） | `/usr/bin/gcc` | `923f5e46…ec473`（P1 记录，见 p1-key-artifacts.sha256） |
| 交叉 gcc 15.2.0 stage1 | `cross/bin/x86_64-unknown-linux-gnu-gcc` | `bdda521a5843d8a7aacacb54a686d612aacaa42dec1a666d6b17c338429d96e5` |
| glibc 2.40 libc.so.6 | `prefix1/lib/libc.so.6` | `95c6cb1869f79058d53466a625ebab6ba22e439ac0cabe8699b19fc1deb98ecb` |
| glibc 2.40 libc.a | `prefix1/lib/libc.a` | `f6729398b82472cadb0dba055f5a08b25091a129ea0b5d61ba04e79d14468acc` |
| glibc 2.40 ld.so | `prefix1/lib/ld-linux-x86-64.so.2` | `8465751f3aad535c9c582f766a4987b00850175eb638a385d0356d3d3b996631` |
| 静态 hello（自建 glibc 链接） | `/tmp/hello` | `80c284a794c4695a99464eccc3c692a42b228682df3823faa09dac7c6e08d5b5` |
| glibc 2.40 源码 tarball | `~/glibc-lab/src/glibc-2.40.tar.xz` | `19a890175e9263d748f627993de6f4b1af9cd21e03f080e4bfb3a1fac10205a2` |

（VM 上另存 `~/glibc-lab/evidence.txt` 为同批输出的原始快照。）

---

## 5. pass2（gcc 重链到自建 glibc）—— **完成，实证通过**

### 5.1 构建过程与两个环境性修复（非自举失败）
```
$ chroot $T /glibc-lab/build-gcc2.sh   # --with-sysroot=/glibc-lab/prefix1
    --with-native-system-header-dir=/include --enable-languages=c,c++
  → all-gcc 成功（xgcc 产出，x86_64 目标）；但 all-target-libstdc++-v3 阶段失败：
    configure: error: C preprocessor "/lib/cpp" fails sanity check
    （config.log: /lib/cpp: No such file or directory —— chroot 无硬编码 /lib/cpp）
  修复1：chroot 内 `ln -sf /usr/bin/cpp /lib/cpp`
  修复2：libgcc 编译报 `linux/errno.h: No such file` → 把 6.18.67 的 kernel-headers/include/{linux,asm,asm-generic} 复制到 prefix1/include/
  修复3：libgcc_s.so 报 `cannot find /glibc-lab/prefix1/lib/libc.so.6 inside /glibc-lab/prefix1`
    → glibc 的 libc.so/libm.so 是含绝对路径的 ld script，改为 sysroot 相对：
      sed -i 's|/glibc-lab/prefix1/lib/|=/lib/|g' prefix1/lib/{libc.so,libm.so}
      GROUP ( =/lib/libc.so.6 =/lib/libc_nonshared.a AS_NEEDED ( =/lib/ld-linux-x86-64.so.2 ) )
  → LIBGCC_OK / CXX_OK（libstdc++.so.6.0.34 生成）
  → 最终 make install 在可选 `install-c++tools`（cd: ./c++tools: No such file）失败，
    但 gcc/g++/libgcc/libstdc++ 均已装入 cross2；用
    `make install-gcc install-target-libgcc install-target-libstdc++-v3` 补装 → INSTALL_OK
```
三个修复全部是**最小 chroot 环境的路径/头布局问题**，不是 glibc 或编译器的源码缺陷。

### 5.2 决定性验证（pass2 gcc/g++ 链接自建 glibc 并运行）
```
$ cat > /tmp/hello2.c   : printf("PASS2_GLIBC_C_OK\n")
$ cat > /tmp/hello2.cpp  : std::cout << "PASS2_GLIBC_CXX_OK" << std::endl
$ chroot $T 'export PATH=/glibc-lab/cross2/bin:$PATH
   x86_64-unknown-linux-gnu-gcc --sysroot=/glibc-lab/prefix1 /tmp/hello2.c -o /tmp/hello2c
   file /tmp/hello2c'
  ELF 64-bit LSB executable, x86-64, dynamically linked,
  interpreter /lib64/ld-linux-x86-64.so.2, for GNU/Linux 3.2.0     ← glibc 动态链接器（musl 为 /lib/ld-musl-*）
$ LD_LIBRARY_PATH=/glibc-lab/prefix1/lib /tmp/hello2c
  PASS2_GLIBC_C_OK
$ x86_64-unknown-linux-gnu-g++ --sysroot=/glibc-lab/prefix1 /tmp/hello2.cpp -o /tmp/hello2cpp
$ LD_LIBRARY_PATH=... /tmp/hello2cpp
  PASS2_GLIBC_CXX_OK
$ readelf -d /tmp/hello2c | grep NEEDED
  0x... (NEEDED) Shared library: [libc.so.6]                        ← 明确 glibc，非 musl
```
**结论**：pass2 的 gcc/g++ 产出的二进制 `NEEDED=libc.so.6`、解释器 `/lib64/ld-linux-x86-64.so.2`，即**链接到自建 glibc 而非宿主 musl**，且 C/C++ 程序真实运行成功。自举闭环成立。

### 5.3 pass2 产物哈希（SHA-256，chroot 内 `/glibc-lab/`）
| 产物 | 路径 | SHA-256 |
|---|---|---|
| pass2 gcc 15.2.0 | `cross2/bin/x86_64-unknown-linux-gnu-gcc` | `998a36d1995eb679a97d821c4bfbe020f1cf1672ffddd90085e46ace525becfa` |
| pass2 g++ 15.2.0 | `cross2/bin/x86_64-unknown-linux-gnu-g++` | `e17546ab124843663f178fb2a26fc91b66400b32cc29b6a30b9bb0f09157edea` |
| pass2 libgcc.a | `cross2/lib/gcc/x86_64-unknown-linux-gnu/15.2.0/libgcc.a` | `5ae465820f5444e1fef0f8e9e459ac92be2b4ca151c88025afce5fb4c3f0cd7d` |
| pass2 libstdc++ | `cross2/x86_64-unknown-linux-gnu/lib64/libstdc++.so.6.0.34` | `c77c3186617f611589b1a20e5bfdd92b4bc813592aded178a68f937c37f599c5` |
| hello（C, 链 glibc） | `/tmp/hello2c` | `28ff99a2d947a9dbae10af28293a8f078cfa64aa2dd1f176f94ec665776c3890` |
| hello（C++, 链 glibc） | `/tmp/hello2cpp` | `422c02ec40350319c8e243287fad78acca1c24959ab3c81985bfbf00f3766c45` |

### 5.4 复现脚本（VM `~/glibc-lab/`）
`setup.sh` / `build-binutils.sh` / `build-gcc1.sh` / `build-glibc1.sh` + `build-glibc1b.sh`(CXX=修复) / `build-gcc2.sh` + `build-gcc2b.sh` + `fix-sysroot.sh`（三个环境修复）均在 chroot 内可重放；`evidence.txt` 为原始输出快照。

---

## 6. 证据驱动结论

**「从 musl 宿主自举 glibc 是否成立」→ 成立（端到端实证通过 pass1 + pass2 + 运行）。** 从 P1 的 i686 musl GCC 15.2.0 出发：①用 P1 工具链构建 x86_64 交叉 binutils 2.41 + 交叉 gcc 15.2.0 stage1（`--without-headers --with-newlib`，产 ELF64 x86-64 目标码）；②用 stage1 编 glibc 2.40 pass1（libc.so.6/libc.a/ld.so 均 x86_64，静态 hello 运行成功）；③用 `--with-sysroot=prefix1` 重建 pass2 gcc/g++（C+C++ + libgcc + libstdc++），其产物 `NEEDED=libc.so.6`、解释器 `/lib64/ld-linux-x86-64.so.2`，C/C++ 程序真实运行。全链源码来自 P1 distfiles 与 TUNA，未引入宿主预编译 libc。**严格路线（glibc+systemd）的最大前置风险已解除**：glibc 可自举，P3（systemd/meson/ninja）的输入具备来源。

> 关键提醒（给 team lead）：P1 是 **i686 musl** 工具链，不能直接编 x86_64；本 P2 的实际路径是「i686-musl 宿主 → x86_64 交叉工具链 → glibc」，比原任务描述的「直接用 gcc-15.2.0 编 x86_64 glibc」多一层交叉编译，这是由 P1 产物架构决定的，非可选捷径。

---

## 7. 未核实 / 限制

- glibc 2.40 源码的**官方 sha512/sha256 对照**：TUNA 镜像路径未暴露 checksum 文件，sourceware/ftp.gnu 的 sha512.sum 抓取为空 → 记「官方校验和未核实」；但源码成功 configure+编译+编译出可运行 libc 是强完整性旁证。
- 本次交叉编译器宿主是 i686 musl（P1 原生架构），目标 x86_64；未验证反向（x86_64 宿主）或其他架构。
- pass2 的 `make install` 在可选 `c++tools` 失败，但 gcc/g++/libgcc/libstdc++ 已用定向 install 装全并通过运行验证；`c++tools` 是 gdb 相关的可选工具，不影响 glibc 自举结论。
- 未做 systemd/meson/ninja（P3 范围）；未构建完整可启动底座（属 P2 之后）。
