//! /dev/fb0（efifb，32bpp 直写）+ /dev/tty1 的 KD_GRAPHICS 互斥。
//!
//! * `Framebuffer::open` 用 `FBIOGET_VSCREENINFO` / `FBIOGET_FSCREENINFO` 读取几何与行距，
//!   只接受 32bpp（其它 bpp fail-closed 返回 Err，由调用方报错退出并在日志留痕）；
//! * `write_frame` 把 RGB24 画布写入 mmap 的帧缓冲（支持 stride / xoffset / yoffset，按
//!   `fb_var_screeninfo` 的 red/green/blue 位域偏移打包；x86_64 布局：grayscale@28、
//!   red.offset@32/len@36、green@44/48、blue@56/60，只接受每通道 8 位且 offset+len ≤ 32；
//!   画布尺寸与 fb 不一致时最近邻缩放，正常路径同尺寸直拷）；
//! * `TtyMode` 用 `KDSETMODE` 切 `KD_GRAPHICS` / `KD_TEXT`（fbcon 与桌面互斥）；
//! * 全局 `emergency_restore()` 供 panic hook / 信号退出尽力恢复 KD_TEXT 并释放 EVIOCGRAB。

use crate::canvas::Canvas;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;

/// 当前需要恢复的 tty fd（-1 表示无）；panic hook 里据此切回 KD_TEXT
static TTY_FD: AtomicI32 = AtomicI32::new(-1);
/// 已 EVIOCGRAB 的输入设备 fd（panic hook 里释放 grab）
static GRABBED_FDS: Mutex<Vec<i32>> = Mutex::new(Vec::new());

const KDSETMODE: u32 = 0x4B3A;
const KD_TEXT: i32 = 0x00;
const KD_GRAPHICS: i32 = 0x01;
const FBIOGET_VSCREENINFO: u32 = 0x4600;
const FBIOGET_FSCREENINFO: u32 = 0x4602;
const EVIOCGRAB: u32 = 0x4004_4590;

/// 紧急恢复：切回 KD_TEXT 并释放所有 EVIOCGRAB（幂等；panic hook 与正常退出都调用）
pub fn emergency_restore() {
    let fd = TTY_FD.swap(-1, Ordering::SeqCst);
    if fd >= 0 {
        unsafe {
            libc::ioctl(fd as libc::c_int, KDSETMODE as libc::c_ulong, KD_TEXT as libc::c_int);
        }
    }
    if let Ok(fds) = GRABBED_FDS.lock() {
        for &ifd in fds.iter() {
            if ifd >= 0 {
                unsafe {
                    libc::ioctl(ifd as libc::c_int, EVIOCGRAB as libc::c_ulong, 0 as libc::c_int);
                }
            }
        }
    }
}

/// 记录一个已 grab 的输入 fd（供 panic 恢复）
#[allow(dead_code)]
pub fn register_grabbed_fd(fd: i32) {
    if let Ok(mut fds) = GRABBED_FDS.lock() {
        fds.push(fd);
    }
}

#[allow(dead_code)]
pub fn clear_grabbed_fds() {
    if let Ok(mut fds) = GRABBED_FDS.lock() {
        fds.clear();
    }
}

fn rd_u32_at(buf: &[u8], off: usize) -> u32 {
    let mut b = [0u8; 4];
    if let Some(slice) = buf.get(off..off + 4) {
        b.copy_from_slice(slice);
    }
    u32::from_ne_bytes(b)
}

#[derive(Debug, Clone, Copy)]
pub struct FbInfo {
    pub w: usize,
    pub h: usize,
    pub stride: usize,
    pub bpp: u32,
    pub xoffset: usize,
    pub yoffset: usize,
    pub red_off: u32,
    pub red_len: u32,
    pub green_off: u32,
    pub green_len: u32,
    pub blue_off: u32,
    pub blue_len: u32,
}

impl FbInfo {
    pub fn parse(var: &[u8; 256], fix: &[u8; 256]) -> Result<FbInfo, String> {
        // struct fb_var_screeninfo（x86_64 linux/fb.h 实测，sizeof = 160 B，读进 256 B 缓冲足够；
        // 按字节偏移读取，避免 ABI 结构体对齐风险）：
        //   xres@0 yres@4 xres_virtual@8 yres_virtual@12 xoffset@16 yoffset@20
        //   bits_per_pixel@24 grayscale@28
        //   red   = offset@32 length@36 msb_right@40
        //   green = offset@44 length@48 msb_right@52
        //   blue  = offset@56 length@60 msb_right@64
        // 注意：28 是 grayscale 不是 red.offset；green/blue 各自是 12 字节的 fb_bitfield。
        let xres = rd_u32_at(var, 0) as usize;
        let yres = rd_u32_at(var, 4) as usize;
        let xoffset = rd_u32_at(var, 16) as usize;
        let yoffset = rd_u32_at(var, 20) as usize;
        let bpp = rd_u32_at(var, 24);
        let red_off = rd_u32_at(var, 32);
        let red_len = rd_u32_at(var, 36);
        let green_off = rd_u32_at(var, 44);
        let green_len = rd_u32_at(var, 48);
        let blue_off = rd_u32_at(var, 56);
        let blue_len = rd_u32_at(var, 60);
        // struct fb_fix_screeninfo（sizeof = 80 B）: id[16], smem_start(8), smem_len(4), type(4), type_aux(4),
        // visual(4), xpanstep(2), ypanstep(2), ywrapstep(2), pad(2), line_length(4)@48
        let line_length = rd_u32_at(fix, 48) as usize;
        if xres == 0 || yres == 0 {
            return Err(format!("fb: invalid geometry {xres}x{yres}"));
        }
        if bpp != 32 {
            return Err(format!("fb: unsupported bpp={bpp} (only 32bpp XRGB8888 supported)"));
        }
        // 只接受每通道 8 位且位域落在 32bpp 内的布局（efifb/QEMU 均为 red@16/8、green@8/8、blue@0/8）；
        // 其它位域 fail-closed，避免再次把通道打包到错误位置（整屏单色）。
        for (name, off, len) in [
            ("red", red_off, red_len),
            ("green", green_off, green_len),
            ("blue", blue_off, blue_len),
        ] {
            if len != 8 {
                return Err(format!(
                    "fb: unsupported {name} bitfield length={len} at off={off} (only 8-bit channels supported)"
                ));
            }
            if off + len > 32 {
                return Err(format!(
                    "fb: invalid {name} bitfield offset={off} length={len} (exceeds 32bpp)"
                ));
            }
        }
        let stride = if line_length >= xres * 4 {
            line_length
        } else {
            xres * 4
        };
        Ok(FbInfo {
            w: xres,
            h: yres,
            stride,
            bpp,
            xoffset,
            yoffset,
            red_off,
            red_len,
            green_off,
            green_len,
            blue_off,
            blue_len,
        })
    }

    #[inline]
    fn pack(&self, r: u8, g: u8, b: u8) -> u32 {
        let chan = |v: u8, off: u32, len: u32| -> u32 {
            let mask = if len >= 32 { u32::MAX } else { (1u32 << len) - 1 };
            ((v as u32) & mask) << off
        };
        chan(r, self.red_off, self.red_len)
            | chan(g, self.green_off, self.green_len)
            | chan(b, self.blue_off, self.blue_len)
    }
}

pub struct Framebuffer {
    fd: libc::c_int,
    ptr: *mut u8,
    len: usize,
    pub info: FbInfo,
}

impl Framebuffer {
    pub fn open(path: &str) -> Result<Framebuffer, String> {
        let c_path = std::ffi::CString::new(path).map_err(|_| "fb: bad path".to_string())?;
        let fd = unsafe {
            libc::open(
                c_path.as_ptr(),
                libc::O_RDWR | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(format!(
                "fb: open {path} failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut var = [0u8; 256];
        let mut fix = [0u8; 256];
        let r1 = unsafe {
            libc::ioctl(
                fd,
                FBIOGET_VSCREENINFO as libc::c_ulong,
                var.as_mut_ptr(),
            )
        };
        let r2 = unsafe {
            libc::ioctl(
                fd,
                FBIOGET_FSCREENINFO as libc::c_ulong,
                fix.as_mut_ptr(),
            )
        };
        if r1 < 0 || r2 < 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(format!("fb: ioctl FBIOGET_* failed: {err}"));
        }
        let info = match FbInfo::parse(&var, &fix) {
            Ok(info) => info,
            Err(e) => {
                unsafe { libc::close(fd) };
                return Err(e);
            }
        };
        let len = info.stride.saturating_mul(info.h);
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(format!("fb: mmap {len} bytes failed: {err}"));
        }
        Ok(Framebuffer {
            fd,
            ptr: ptr as *mut u8,
            len,
            info,
        })
    }

    /// 把画布写入帧缓冲（同尺寸直拷；不同尺寸最近邻缩放）
    pub fn write_frame(&mut self, canvas: &Canvas) {
        if self.ptr.is_null() || self.len == 0 {
            return;
        }
        let info = self.info;
        let fb_w = info.w;
        let fb_h = info.h;
        let dst = unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) };
        let same = canvas.w == fb_w && canvas.h == fb_h;
        for y in 0..fb_h {
            let sy = if same { y } else { (y * canvas.h) / fb_h.max(1) };
            let sy = sy.min(canvas.h.saturating_sub(1));
            let row_off = (info.yoffset + y) * info.stride + info.xoffset * 4;
            if row_off + fb_w * 4 > dst.len() {
                break;
            }
            let src_row = sy * canvas.w * 3;
            for x in 0..fb_w {
                let sx = if same { x } else { (x * canvas.w) / fb_w.max(1) };
                let sx = sx.min(canvas.w.saturating_sub(1));
                let si = src_row + sx * 3;
                if si + 3 > canvas.px.len() {
                    break;
                }
                let px = info.pack(canvas.px[si], canvas.px[si + 1], canvas.px[si + 2]);
                let di = row_off + x * 4;
                dst[di..di + 4].copy_from_slice(&px.to_ne_bytes());
            }
        }
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            unsafe {
                libc::munmap(self.ptr as *mut libc::c_void, self.len);
            }
            self.ptr = std::ptr::null_mut();
        }
        if self.fd >= 0 {
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
    }
}

/// /dev/tty1 的 KD_GRAPHICS / KD_TEXT 互斥（Drop 时恢复 KD_TEXT）
pub struct TtyMode {
    fd: libc::c_int,
    graphics: bool,
}

impl TtyMode {
    pub fn open(path: &str) -> Result<TtyMode, String> {
        let c_path = std::ffi::CString::new(path).map_err(|_| "tty: bad path".to_string())?;
        let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(format!(
                "tty: open {path} failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        TTY_FD.store(fd, Ordering::SeqCst);
        Ok(TtyMode { fd, graphics: false })
    }

    pub fn set_graphics(&mut self) -> Result<(), String> {
        let r = unsafe {
            libc::ioctl(
                self.fd,
                KDSETMODE as libc::c_ulong,
                KD_GRAPHICS as libc::c_int,
            )
        };
        if r < 0 {
            return Err(format!(
                "tty: KDSETMODE KD_GRAPHICS failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        self.graphics = true;
        Ok(())
    }

    pub fn set_text(&mut self) {
        if self.graphics {
            unsafe {
                libc::ioctl(
                    self.fd,
                    KDSETMODE as libc::c_ulong,
                    KD_TEXT as libc::c_int,
                );
            }
            self.graphics = false;
        }
    }
}

impl Drop for TtyMode {
    fn drop(&mut self) {
        self.set_text();
        if self.fd >= 0 {
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
        TTY_FD.store(-1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 按真实 x86_64 `linux/fb.h` 布局构造 `fb_var_screeninfo`（sizeof=160）：
    /// grayscale@28，red = offset@32 length@36 msb_right@40，green@44/48/52，blue@56/60/64。
    fn write_bitfield(v: &mut [u8; 256], base: usize, off: u32, len: u32) {
        v[base..base + 4].copy_from_slice(&off.to_ne_bytes());
        v[base + 4..base + 8].copy_from_slice(&len.to_ne_bytes());
        v[base + 8..base + 12].copy_from_slice(&0u32.to_ne_bytes());
    }

    /// XRGB8888 典型布局：red off=16 len=8，green off=8 len=8，blue off=0 len=8
    fn fake_var(w: u32, h: u32, bpp: u32) -> [u8; 256] {
        let mut v = [0u8; 256];
        v[0..4].copy_from_slice(&w.to_ne_bytes());
        v[4..8].copy_from_slice(&h.to_ne_bytes());
        v[24..28].copy_from_slice(&bpp.to_ne_bytes());
        v[28..32].copy_from_slice(&0u32.to_ne_bytes()); // grayscale = 0
        write_bitfield(&mut v, 32, 16, 8); // red
        write_bitfield(&mut v, 44, 8, 8); // green
        write_bitfield(&mut v, 56, 0, 8); // blue
        v
    }

    fn fake_fix(line_length: u32) -> [u8; 256] {
        let mut f = [0u8; 256];
        f[48..52].copy_from_slice(&line_length.to_ne_bytes());
        f
    }

    #[test]
    fn fb_info_parses_32bpp_geometry() {
        let info = FbInfo::parse(&fake_var(2560, 1600, 32), &fake_fix(10240)).unwrap();
        assert_eq!(info.w, 2560);
        assert_eq!(info.h, 1600);
        assert_eq!(info.bpp, 32);
        assert_eq!(info.stride, 10240);
        assert_eq!(info.red_off, 16);
        assert_eq!(info.red_len, 8);
        assert_eq!(info.green_off, 8);
        assert_eq!(info.green_len, 8);
        assert_eq!(info.blue_off, 0);
        assert_eq!(info.blue_len, 8);
        // pack: XRGB8888 little-endian 内存布局 B,G,R,X
        assert_eq!(info.pack(0xff, 0xa0, 0x28), 0x00ff_a028);
        assert_eq!(info.pack(0x05, 0x08, 0x0b), 0x0005_080b);
    }

    #[test]
    fn fb_info_parses_real_efifb_layout_field_by_field() {
        // 用真实偏移手工写一遍（不复用 fake_var），模拟 efifb 1280×800（QEMU 门禁几何）：
        // grayscale=0；red off=16 len=8；green off=8 len=8；blue off=0 len=8；line_length=5120
        let mut var = [0u8; 256];
        var[0..4].copy_from_slice(&1280u32.to_ne_bytes()); // xres
        var[4..8].copy_from_slice(&800u32.to_ne_bytes()); // yres
        var[8..12].copy_from_slice(&1280u32.to_ne_bytes()); // xres_virtual
        var[12..16].copy_from_slice(&800u32.to_ne_bytes()); // yres_virtual
        var[16..20].copy_from_slice(&0u32.to_ne_bytes()); // xoffset
        var[20..24].copy_from_slice(&0u32.to_ne_bytes()); // yoffset
        var[24..28].copy_from_slice(&32u32.to_ne_bytes()); // bits_per_pixel
        var[28..32].copy_from_slice(&0u32.to_ne_bytes()); // grayscale
        var[32..36].copy_from_slice(&16u32.to_ne_bytes()); // red.offset
        var[36..40].copy_from_slice(&8u32.to_ne_bytes()); // red.length
        var[40..44].copy_from_slice(&0u32.to_ne_bytes()); // red.msb_right
        var[44..48].copy_from_slice(&8u32.to_ne_bytes()); // green.offset
        var[48..52].copy_from_slice(&8u32.to_ne_bytes()); // green.length
        var[52..56].copy_from_slice(&0u32.to_ne_bytes()); // green.msb_right
        var[56..60].copy_from_slice(&0u32.to_ne_bytes()); // blue.offset
        var[60..64].copy_from_slice(&8u32.to_ne_bytes()); // blue.length
        var[64..68].copy_from_slice(&0u32.to_ne_bytes()); // blue.msb_right
        let mut fix = [0u8; 256];
        fix[0..8].copy_from_slice(b"efi-fb\0\0"); // id[16]
        fix[48..52].copy_from_slice(&5120u32.to_ne_bytes()); // line_length
        let info = FbInfo::parse(&var, &fix).unwrap();
        assert_eq!((info.w, info.h, info.bpp), (1280, 800, 32));
        assert_eq!((info.xoffset, info.yoffset), (0, 0));
        assert_eq!(info.stride, 5120);
        assert_eq!((info.red_off, info.red_len), (16, 8));
        assert_eq!((info.green_off, info.green_len), (8, 8));
        assert_eq!((info.blue_off, info.blue_len), (0, 8));
        // 关键回归：efifb/QEMU 读成 XRGB8888 内存 [B,G,R,X]；旧 bug 打包成 [r|g|b,0,0,0] 会整屏蓝单色。
        let amber = info.pack(0xff, 0xa0, 0x28); // ACCENT #ffa028
        assert_eq!(amber, 0x00ff_a028);
        assert_eq!(amber.to_ne_bytes(), [0x28, 0xa0, 0xff, 0x00]);
        assert_eq!(info.pack(0x05, 0x08, 0x0b), 0x0005_080b);
        assert_eq!(info.pack(0x05, 0x08, 0x0b).to_ne_bytes(), [0x0b, 0x08, 0x05, 0x00]);
        // 深空底 #05080b 与白色都按通道就位
        assert_eq!(info.pack(0xd7, 0xe3, 0xe9).to_ne_bytes(), [0xe9, 0xe3, 0xd7, 0x00]);
    }

    #[test]
    fn fb_info_grayscale_field_is_not_mistaken_for_red_offset() {
        // 旧实现把 var@28 当 red.offset；这里把 grayscale 置 1，red.offset 仍在 @32=16，
        // 解析结果必须只认 @32，不受 @28 影响。
        let mut v = fake_var(1280, 800, 32);
        v[28..32].copy_from_slice(&1u32.to_ne_bytes()); // grayscale = 1
        let info = FbInfo::parse(&v, &fake_fix(5120)).unwrap();
        assert_eq!((info.red_off, info.green_off, info.blue_off), (16, 8, 0));
        assert_eq!(info.pack(0xff, 0xa0, 0x28), 0x00ff_a028);
    }

    #[test]
    fn fb_info_rejects_non_32bpp_and_bad_geometry() {
        let e = FbInfo::parse(&fake_var(800, 600, 16), &fake_fix(1600)).unwrap_err();
        assert!(e.contains("bpp=16"), "应 fail-closed 报 bpp: {e}");
        let e = FbInfo::parse(&fake_var(0, 0, 32), &fake_fix(0)).unwrap_err();
        assert!(e.contains("geometry"), "应拒绝零几何: {e}");
    }

    #[test]
    fn fb_info_rejects_unsupported_bitfield_length_or_offset() {
        // 非 8 位通道（如 RGB565 风格的 5/6/5）即使 bpp=32 也 fail-closed
        let mut v = fake_var(1280, 800, 32);
        write_bitfield(&mut v, 32, 16, 5); // red.length = 5
        let e = FbInfo::parse(&v, &fake_fix(5120)).unwrap_err();
        assert!(e.contains("red") && e.contains("length=5"), "应报 red 位宽: {e}");
        // 位域越过 32bpp（offset+length > 32）
        let mut v = fake_var(1280, 800, 32);
        write_bitfield(&mut v, 56, 28, 8); // blue offset 28 + 8 = 36 > 32
        let e = FbInfo::parse(&v, &fake_fix(5120)).unwrap_err();
        assert!(e.contains("blue") && e.contains("exceeds 32bpp"), "应拒绝越界位域: {e}");
        // 位域全 0（未初始化的 fb_var）也不应被当成合法 32bpp 布局
        let mut v = [0u8; 256];
        v[0..4].copy_from_slice(&1280u32.to_ne_bytes());
        v[4..8].copy_from_slice(&800u32.to_ne_bytes());
        v[24..28].copy_from_slice(&32u32.to_ne_bytes());
        let e = FbInfo::parse(&v, &fake_fix(5120)).unwrap_err();
        assert!(e.contains("bitfield length=0"), "全 0 位域应 fail-closed: {e}");
    }

    #[test]
    fn fb_info_falls_back_to_packed_stride_when_line_length_small() {
        let info = FbInfo::parse(&fake_var(1024, 768, 32), &fake_fix(0)).unwrap();
        assert_eq!(info.stride, 1024 * 4);
    }
}
