//! evdev 键盘输入（/dev/input/event*）+ US 键位映射。
//!
//! * 扫描具备 `EV_KEY` 且含 `KEY_A` / `KEY_ENTER` 的设备（过滤电源键等）；
//! * `EVIOCGRAB` 独占（避免按键同时进 fbcon/其它进程），退出/panic 时释放；
//! * 只处理按键按下（value==1）；Shift/Ctrl 按下/释放用于修饰；忽略自动重复（value==2）。
//! * Linux 下由独立后台线程 `poll(2)` + 排空各 evdev fd 并以 channel 推键给主循环，
//!   与渲染解耦（慢帧不会让内核 evdev 缓冲溢出丢键）；主循环每帧只做非阻塞 drain。
//! * 非 Linux 平台编译时退化为空实现（本机单测只用 `map_key` / `KeyDecoder`）。

use std::path::PathBuf;

// linux/input-event-codes.h 中本文件用到的键码（自包含，避免依赖内核头）
#[allow(dead_code)]
pub const EV_SYN: u16 = 0x00;
#[allow(dead_code)]
pub const EV_KEY: u16 = 0x01;

pub const KEY_ESC: u16 = 1;
#[allow(dead_code)]
pub const KEY_1: u16 = 2;
#[allow(dead_code)]
pub const KEY_0: u16 = 11;
pub const KEY_MINUS: u16 = 12;
pub const KEY_EQUAL: u16 = 13;
pub const KEY_BACKSPACE: u16 = 14;
pub const KEY_TAB: u16 = 15;
pub const KEY_Q: u16 = 16;
#[allow(dead_code)]
pub const KEY_P: u16 = 25;
pub const KEY_LEFTBRACE: u16 = 26;
pub const KEY_RIGHTBRACE: u16 = 27;
pub const KEY_ENTER: u16 = 28;
pub const KEY_LEFTCTRL: u16 = 29;
pub const KEY_A: u16 = 30;
#[allow(dead_code)]
pub const KEY_L: u16 = 38;
pub const KEY_SEMICOLON: u16 = 39;
pub const KEY_APOSTROPHE: u16 = 40;
pub const KEY_GRAVE: u16 = 41;
pub const KEY_LEFTSHIFT: u16 = 42;
pub const KEY_BACKSLASH: u16 = 43;
pub const KEY_Z: u16 = 44;
#[allow(dead_code)]
pub const KEY_M: u16 = 50;
pub const KEY_COMMA: u16 = 51;
pub const KEY_DOT: u16 = 52;
pub const KEY_SLASH: u16 = 53;
pub const KEY_RIGHTSHIFT: u16 = 54;
pub const KEY_SPACE: u16 = 57;
pub const KEY_CAPSLOCK: u16 = 58;
pub const KEY_F1: u16 = 59;
pub const KEY_F10: u16 = 68;
pub const KEY_RIGHTCTRL: u16 = 97;
pub const KEY_HOME: u16 = 102;
pub const KEY_UP: u16 = 103;
pub const KEY_PAGEUP: u16 = 104;
pub const KEY_LEFT: u16 = 105;
pub const KEY_RIGHT: u16 = 106;
pub const KEY_END: u16 = 107;
pub const KEY_DOWN: u16 = 108;
pub const KEY_PAGEDOWN: u16 = 109;
pub const KEY_DELETE: u16 = 111;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Enter,
    Esc,
    F(u8),
    PgUp,
    PgDn,
    Up,
    Down,
    Left,
    Right,
    Tab,
    Home,
    End,
    CtrlC,
}

/// 字母键（US QWERTY）：(evdev code, 小写, 大写)
const LETTER_KEYS: &[(u16, char, char)] = &[
    (KEY_Q, 'q', 'Q'),
    (KEY_Q + 1, 'w', 'W'),
    (KEY_Q + 2, 'e', 'E'),
    (KEY_Q + 3, 'r', 'R'),
    (KEY_Q + 4, 't', 'T'),
    (KEY_Q + 5, 'y', 'Y'),
    (KEY_Q + 6, 'u', 'U'),
    (KEY_Q + 7, 'i', 'I'),
    (KEY_Q + 8, 'o', 'O'),
    (KEY_Q + 9, 'p', 'P'),
    (KEY_A, 'a', 'A'),
    (KEY_A + 1, 's', 'S'),
    (KEY_A + 2, 'd', 'D'),
    (KEY_A + 3, 'f', 'F'),
    (KEY_A + 4, 'g', 'G'),
    (KEY_A + 5, 'h', 'H'),
    (KEY_A + 6, 'j', 'J'),
    (KEY_A + 7, 'k', 'K'),
    (KEY_A + 8, 'l', 'L'),
    (KEY_Z, 'z', 'Z'),
    (KEY_Z + 1, 'x', 'X'),
    (KEY_Z + 2, 'c', 'C'),
    (KEY_Z + 3, 'v', 'V'),
    (KEY_Z + 4, 'b', 'B'),
    (KEY_Z + 5, 'n', 'N'),
    (KEY_Z + 6, 'm', 'M'),
];

/// US 键位映射（含 Shift 大小写与符号；够 `:caps` / `goal-x` 等全部 ASCII 输入）
pub fn map_key(code: u16, shift: bool, ctrl: bool) -> Option<Key> {
    if ctrl {
        // Ctrl 组合键不作为文本输入（Ctrl+C 由 KeyDecoder 单独映射为 CtrlC）
        return None;
    }
    if let Some((_, plain, shifted)) = LETTER_KEYS.iter().find(|(c, _, _)| *c == code) {
        return Some(Key::Char(if shift { *shifted } else { *plain }));
    }
    let ch = |plain: char, shifted: char| -> Option<Key> {
        Some(Key::Char(if shift { shifted } else { plain }))
    };
    match code {
        KEY_ESC => Some(Key::Esc),
        KEY_ENTER => Some(Key::Enter),
        KEY_BACKSPACE | KEY_DELETE => Some(Key::Backspace),
        KEY_TAB => Some(Key::Tab),
        KEY_SPACE => Some(Key::Char(' ')),
        2 => ch('1', '!'),
        3 => ch('2', '@'),
        4 => ch('3', '#'),
        5 => ch('4', '$'),
        6 => ch('5', '%'),
        7 => ch('6', '^'),
        8 => ch('7', '&'),
        9 => ch('8', '*'),
        10 => ch('9', '('),
        11 => ch('0', ')'),
        KEY_MINUS => ch('-', '_'),
        KEY_EQUAL => ch('=', '+'),
        KEY_LEFTBRACE => ch('[', '{'),
        KEY_RIGHTBRACE => ch(']', '}'),
        KEY_SEMICOLON => ch(';', ':'),
        KEY_APOSTROPHE => ch('\'', '"'),
        KEY_GRAVE => ch('`', '~'),
        KEY_BACKSLASH => ch('\\', '|'),
        KEY_COMMA => ch(',', '<'),
        KEY_DOT => ch('.', '>'),
        KEY_SLASH => ch('/', '?'),
        KEY_HOME => Some(Key::Home),
        KEY_END => Some(Key::End),
        KEY_UP => Some(Key::Up),
        KEY_DOWN => Some(Key::Down),
        KEY_LEFT => Some(Key::Left),
        KEY_RIGHT => Some(Key::Right),
        KEY_PAGEUP => Some(Key::PgUp),
        KEY_PAGEDOWN => Some(Key::PgDn),
        c if (KEY_F1..=KEY_F10).contains(&c) => Some(Key::F((c - KEY_F1 + 1) as u8)),
        _ => None,
    }
}

/// 带修饰键状态的按键解码器（Shift/Ctrl 跟踪按下与释放，其余只取按下）
pub struct KeyDecoder {
    pub shift: bool,
    pub ctrl: bool,
}

impl Default for KeyDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyDecoder {
    pub fn new() -> Self {
        KeyDecoder {
            shift: false,
            ctrl: false,
        }
    }

    pub fn feed(&mut self, code: u16, value: i32) -> Option<Key> {
        match code {
            KEY_LEFTSHIFT | KEY_RIGHTSHIFT => {
                self.shift = value != 0;
                return None;
            }
            KEY_LEFTCTRL | KEY_RIGHTCTRL => {
                self.ctrl = value != 0;
                return None;
            }
            KEY_CAPSLOCK => return None,
            _ => {}
        }
        if value != 1 {
            // 忽略释放(0)与自动重复(2)
            return None;
        }
        if self.ctrl && code == KEY_Z + 2 {
            return Some(Key::CtrlC);
        }
        map_key(code, self.shift, self.ctrl)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::fs::File;
    use std::os::unix::io::{AsRawFd, RawFd};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::Duration;

    pub struct InputDevice {
        pub path: String,
        // 主线程（grab/ungrab）与后台读线程共享同一打开的 evdev fd；fd 生命周期跟随 InputReader。
        file: Arc<File>,
    }

    /// ioctl 号：`_IOC(dir, type, nr, size)`（Linux asm-generic）
    const fn ioc(dir: u32, ty: u8, nr: u8, size: u32) -> u32 {
        (dir << 30) | (size << 16) | ((ty as u32) << 8) | (nr as u32)
    }
    const IOC_READ: u32 = 2;
    const IOC_WRITE: u32 = 1;

    fn eviocgbit(ev: u8, len: u32) -> u32 {
        ioc(IOC_READ, b'E', 0x20 + ev, len)
    }
    const EVIOCGRAB: u32 = ioc(IOC_WRITE, b'E', 0x90, 4);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct InputEvent {
        tv_sec: libc::time_t,
        tv_usec: libc::suseconds_t,
        type_: u16,
        code: u16,
        value: i32,
    }

    fn ioctl_ptr(fd: RawFd, req: u32, ptr: *mut u8) -> i32 {
        unsafe { libc::ioctl(fd as libc::c_int, req as libc::c_ulong, ptr) }
    }

    fn is_keyboard_fd(fd: RawFd) -> bool {
        // EV 类型位图（EV_MAX=0x1f → 4 字节；留 8 字节缓冲）
        let mut ev_bits = [0u8; 8];
        if ioctl_ptr(fd, eviocgbit(0, 8), ev_bits.as_mut_ptr()) < 0 {
            return false;
        }
        // 需要 EV_KEY(bit 1)
        if ev_bits[0] & (1 << EV_KEY) == 0 {
            return false;
        }
        // KEY 位图（KEY_MAX=0x2ff → 96 字节）
        let mut key_bits = [0u8; 96];
        if ioctl_ptr(fd, eviocgbit(EV_KEY as u8, 96), key_bits.as_mut_ptr()) < 0 {
            return false;
        }
        let has = |code: u16| -> bool {
            let byte = (code / 8) as usize;
            let bit = (code % 8) as u8;
            byte < key_bits.len() && (key_bits[byte] & (1 << bit)) != 0
        };
        has(KEY_A) && has(KEY_ENTER) && has(KEY_SPACE)
    }

    fn open_device(path: &PathBuf) -> Option<InputDevice> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .ok()?;
        Some(InputDevice {
            path: path.display().to_string(),
            file: Arc::new(file),
        })
    }

    /// 把一段 evdev 原始字节（整数个 input_event）解码成按键（纯函数，便于单测）
    fn decode_events(bytes: &[u8], decoder: &mut KeyDecoder, out: &mut Vec<Key>) {
        let event_size = std::mem::size_of::<InputEvent>();
        for chunk in bytes.chunks_exact(event_size) {
            let ev: InputEvent =
                unsafe { std::ptr::read_unaligned(chunk.as_ptr() as *const InputEvent) };
            if ev.type_ == EV_KEY {
                if let Some(key) = decoder.feed(ev.code, ev.value) {
                    out.push(key);
                }
            } else if ev.type_ == EV_SYN {
                // 同步事件：无需处理
            }
        }
    }

    /// 非阻塞读尽一个 evdev fd 当前所有事件并追加到 `keys`（读到 EAGAIN / EOF 为止）
    fn drain_fd(fd: RawFd, decoder: &mut KeyDecoder, keys: &mut Vec<Key>) {
        let mut buf = [0u8; std::mem::size_of::<InputEvent>() * 64];
        loop {
            let n = unsafe {
                libc::read(
                    fd as libc::c_int,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n < 0 {
                // EINTR 重试；EAGAIN 表示已排空；其余错误放弃该 fd 本轮读取
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if n == 0 {
                break;
            }
            decode_events(&buf[..n as usize], decoder, keys);
            if (n as usize) < buf.len() {
                break;
            }
        }
    }

    /// 后台输入线程：`poll(2)` 等待任一 evdev 可读（10ms 超时以便检查退出标志），
    /// 立刻排空所有事件并经 channel 推给主循环。渲染再慢（TCG 下单帧数百 ms~数秒）
    /// 也不会让内核 evdev 客户端缓冲溢出丢键。
    fn reader_thread(files: Vec<Arc<File>>, tx: Sender<Key>, stop: Arc<AtomicBool>) {
        let mut pfds: Vec<libc::pollfd> = files
            .iter()
            .map(|f| libc::pollfd {
                fd: f.as_raw_fd() as libc::c_int,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        let mut decoder = KeyDecoder::new();
        while !stop.load(Ordering::Relaxed) {
            let r = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, 10) };
            if r < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            if r == 0 {
                continue;
            }
            let mut keys: Vec<Key> = Vec::new();
            for (i, p) in pfds.iter_mut().enumerate() {
                if p.revents != 0 {
                    drain_fd(files[i].as_raw_fd(), &mut decoder, &mut keys);
                    p.revents = 0;
                }
            }
            for key in keys {
                if tx.send(key).is_err() {
                    return; // 接收端已销毁
                }
            }
        }
    }

    /// 扫描 /dev/input/event*：具备 EV_KEY 且含 KEY_A/KEY_ENTER/KEY_SPACE 的键盘设备
    pub fn scan_event_devices() -> Vec<PathBuf> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir("/dev/input") else {
            return out;
        };
        let mut names: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("event"))
                    .unwrap_or(false)
            })
            .collect();
        names.sort();
        for path in names {
            if let Some(dev) = open_device(&path) {
                let fd = dev.file.as_raw_fd();
                if is_keyboard_fd(fd) {
                    out.push(path);
                }
            }
        }
        out
    }

    pub struct InputReader {
        devices: Vec<InputDevice>,
        #[allow(dead_code)]
        pub decoder: KeyDecoder,
        // 后台输入线程 → 主循环的按键通道（主循环每帧只做大致的非阻塞 drain）
        rx: Receiver<Key>,
        thread: Option<JoinHandle<()>>,
        stop: Arc<AtomicBool>,
    }

    impl InputReader {
        pub fn open(paths: &[PathBuf]) -> Self {
            let mut devices = Vec::new();
            for path in paths {
                if let Some(dev) = open_device(path) {
                    devices.push(dev);
                }
            }
            let (tx, rx) = mpsc::channel::<Key>();
            let stop = Arc::new(AtomicBool::new(false));
            let mut thread = None;
            if !devices.is_empty() {
                let files: Vec<Arc<File>> = devices.iter().map(|d| d.file.clone()).collect();
                let st = stop.clone();
                match std::thread::Builder::new()
                    .name("aos-input".to_string())
                    .spawn(move || reader_thread(files, tx, st))
                {
                    Ok(h) => thread = Some(h),
                    Err(e) => {
                        // 线程起不来时退回主循环直接非阻塞轮询（poll_keys 中处理）
                        eprintln!("aos-desktop: warn: input reader thread spawn failed: {e}");
                    }
                }
            }
            InputReader {
                devices,
                decoder: KeyDecoder::new(),
                rx,
                thread,
                stop,
            }
        }

        pub fn device_paths(&self) -> Vec<String> {
            self.devices.iter().map(|d| d.path.clone()).collect()
        }

        pub fn is_empty(&self) -> bool {
            self.devices.is_empty()
        }

        pub fn grab_all(&self) {
            for dev in &self.devices {
                let fd = dev.file.as_raw_fd();
                unsafe {
                    libc::ioctl(fd as libc::c_int, EVIOCGRAB as libc::c_ulong, 1 as libc::c_int);
                }
                crate::fb::register_grabbed_fd(fd);
            }
        }

        pub fn ungrab_all(&self) {
            for dev in &self.devices {
                let fd = dev.file.as_raw_fd();
                unsafe {
                    libc::ioctl(fd as libc::c_int, EVIOCGRAB as libc::c_ulong, 0 as libc::c_int);
                }
            }
            crate::fb::clear_grabbed_fds();
        }

        /// 非阻塞取出后台输入线程已排空的按键（无事件返回空）。
        /// 后台线程未启动（spawn 失败）时退回主循环直接非阻塞轮询 evdev fd。
        pub fn poll_keys(&mut self) -> Vec<Key> {
            let mut keys = Vec::new();
            loop {
                match self.rx.try_recv() {
                    Ok(k) => keys.push(k),
                    Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
                }
            }
            if self.thread.is_none() {
                for dev in &self.devices {
                    drain_fd(dev.file.as_raw_fd(), &mut self.decoder, &mut keys);
                }
            }
            keys
        }
    }

    impl Drop for InputReader {
        fn drop(&mut self) {
            // 先释放 grab（fd 仍由 self.devices 持有），再通知后台线程退出并 join
            self.ungrab_all();
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
            crate::fb::clear_grabbed_fds();
        }
    }

    #[cfg(test)]
    mod linux_tests {
        use super::*;

        fn ev_bytes(events: &[(u16, u16, i32)]) -> Vec<u8> {
            let mut v = Vec::new();
            for &(type_, code, value) in events {
                let ev = InputEvent {
                    tv_sec: 0,
                    tv_usec: 0,
                    type_,
                    code,
                    value,
                };
                let p = unsafe {
                    std::slice::from_raw_parts(
                        &ev as *const InputEvent as *const u8,
                        std::mem::size_of::<InputEvent>(),
                    )
                };
                v.extend_from_slice(p);
            }
            v
        }

        #[test]
        fn decode_events_handles_chunks_modifiers_and_partial_tail() {
            // Shift 按下、Shift+; → ':'、SYN、松开、; → ';'、Enter
            let bytes = ev_bytes(&[
                (EV_KEY, KEY_LEFTSHIFT, 1),
                (EV_KEY, KEY_SEMICOLON, 1),
                (EV_SYN, 0, 0),
                (EV_KEY, KEY_SEMICOLON, 0),
                (EV_KEY, KEY_LEFTSHIFT, 0),
                (EV_KEY, KEY_SEMICOLON, 1),
                (EV_KEY, KEY_ENTER, 1),
            ]);
            let mut d = KeyDecoder::new();
            let mut out = Vec::new();
            decode_events(&bytes, &mut d, &mut out);
            assert_eq!(out, vec![Key::Char(':'), Key::Char(';'), Key::Enter]);
            // 非整数倍尾部字节被忽略（半截事件不产生按键），空输入无副作用
            let mut more = Vec::new();
            decode_events(&bytes[..bytes.len() - 3], &mut d, &mut more);
            assert_eq!(more, vec![Key::Char(':'), Key::Char(';')]);
            let mut none = Vec::new();
            decode_events(&[], &mut d, &mut none);
            assert!(none.is_empty());
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;

    pub fn scan_event_devices() -> Vec<PathBuf> {
        Vec::new()
    }

    pub struct InputReader {
        #[allow(dead_code)]
        pub decoder: KeyDecoder,
    }

    impl InputReader {
        pub fn open(_paths: &[PathBuf]) -> Self {
            InputReader {
                decoder: KeyDecoder::new(),
            }
        }
        pub fn device_paths(&self) -> Vec<String> {
            Vec::new()
        }
        pub fn is_empty(&self) -> bool {
            true
        }
        pub fn grab_all(&self) {}
        pub fn ungrab_all(&self) {}
        pub fn poll_keys(&mut self) -> Vec<Key> {
            Vec::new()
        }
    }
}

pub use platform::{scan_event_devices, InputReader};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_letters_and_shift() {
        assert_eq!(map_key(KEY_A, false, false), Some(Key::Char('a')));
        assert_eq!(map_key(KEY_A, true, false), Some(Key::Char('A')));
        assert_eq!(map_key(KEY_Z + 2, false, false), Some(Key::Char('c')));
        assert_eq!(map_key(KEY_Z + 2, true, false), Some(Key::Char('C')));
        assert_eq!(map_key(KEY_M, true, false), Some(Key::Char('M')));
    }

    #[test]
    fn symbols_for_caps_and_goal_rules() {
        // :caps 需要 Shift+; 得到 ':'
        assert_eq!(map_key(KEY_SEMICOLON, false, false), Some(Key::Char(';')));
        assert_eq!(map_key(KEY_SEMICOLON, true, false), Some(Key::Char(':')));
        // goal-x 需要 '-'
        assert_eq!(map_key(KEY_MINUS, false, false), Some(Key::Char('-')));
        assert_eq!(map_key(KEY_MINUS, true, false), Some(Key::Char('_')));
        assert_eq!(map_key(KEY_SLASH, true, false), Some(Key::Char('?')));
        assert_eq!(map_key(KEY_DOT, false, false), Some(Key::Char('.')));
        assert_eq!(map_key(KEY_SPACE, false, false), Some(Key::Char(' ')));
        assert_eq!(map_key(KEY_1, true, false), Some(Key::Char('!')));
    }

    #[test]
    fn function_keys_and_navigation() {
        assert_eq!(map_key(KEY_F1, false, false), Some(Key::F(1)));
        assert_eq!(map_key(KEY_F1 + 5, false, false), Some(Key::F(6)));
        assert_eq!(map_key(KEY_F10, false, false), Some(Key::F(10)));
        assert_eq!(map_key(KEY_F1 + 10, false, false), None, "F11 未映射");
        assert_eq!(map_key(KEY_UP, false, false), Some(Key::Up));
        assert_eq!(map_key(KEY_DOWN, false, false), Some(Key::Down));
        assert_eq!(map_key(KEY_PAGEUP, false, false), Some(Key::PgUp));
        assert_eq!(map_key(KEY_PAGEDOWN, false, false), Some(Key::PgDn));
        assert_eq!(map_key(KEY_ENTER, false, false), Some(Key::Enter));
        assert_eq!(map_key(KEY_ESC, false, false), Some(Key::Esc));
        assert_eq!(map_key(KEY_BACKSPACE, false, false), Some(Key::Backspace));
    }

    #[test]
    fn decoder_tracks_shift_and_ignores_release_and_repeat() {
        let mut d = KeyDecoder::new();
        assert_eq!(d.feed(KEY_LEFTSHIFT, 1), None);
        assert_eq!(d.feed(KEY_SEMICOLON, 1), Some(Key::Char(':')));
        assert_eq!(d.feed(KEY_SEMICOLON, 2), None, "自动重复应忽略");
        assert_eq!(d.feed(KEY_SEMICOLON, 0), None, "释放应忽略");
        assert_eq!(d.feed(KEY_LEFTSHIFT, 0), None);
        assert_eq!(d.feed(KEY_SEMICOLON, 1), Some(Key::Char(';')));
        // Ctrl+C
        assert_eq!(d.feed(KEY_LEFTCTRL, 1), None);
        assert_eq!(d.feed(KEY_Z + 2, 1), Some(Key::CtrlC));
        assert_eq!(d.feed(KEY_LEFTCTRL, 0), None);
        assert_eq!(d.feed(KEY_Z + 2, 1), Some(Key::Char('c')));
    }

    #[test]
    fn decoder_typing_caps_command() {
        // Shift+; c a p s Enter → ":caps" + Enter
        let mut d = KeyDecoder::new();
        let mut got = Vec::new();
        for (code, val) in [
            (KEY_LEFTSHIFT, 1),
            (KEY_SEMICOLON, 1),
            (KEY_LEFTSHIFT, 0),
            (KEY_Z + 2, 1),
            (KEY_A, 1),
            (KEY_P, 1),
            (KEY_A + 1, 1),
            (KEY_ENTER, 1),
        ] {
            if let Some(k) = d.feed(code, val) {
                got.push(k);
            }
        }
        assert_eq!(
            got,
            vec![
                Key::Char(':'),
                Key::Char('c'),
                Key::Char('a'),
                Key::Char('p'),
                Key::Char('s'),
                Key::Enter
            ]
        );
    }
}
