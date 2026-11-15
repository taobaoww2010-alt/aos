//! 最小 PAM 客户端
//!
//! 通过 `dlopen("libpam.so.0")` 调用，构建期不需要 libpam 开发包，
//! 运行时若系统没有 PAM 会返回明确错误。
//!
//! 只使用 `pam_start` / `pam_authenticate` / `pam_end` 三个入口，
//! 认证服务名用 PAM 一定存在的 `login`，走发行版默认的认证栈。

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;

use libloading::Library;

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;

const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;

/// `struct pam_message`
#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

/// `struct pam_response`
#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

/// `struct pam_conv`
#[repr(C)]
struct PamConv {
    conv: Option<
        unsafe extern "C" fn(
            c_int,
            *mut *const PamMessage,
            *mut *mut PamResponse,
            *mut c_void,
        ) -> c_int,
    >,
    appdata_ptr: *mut c_void,
}

type PamStart = unsafe extern "C" fn(
    service: *const c_char,
    user: *const c_char,
    conv: *const PamConv,
    handle: *mut *mut c_void,
) -> c_int;
type PamAuthenticate = unsafe extern "C" fn(handle: *mut c_void, flags: c_int) -> c_int;
type PamEnd = unsafe extern "C" fn(handle: *mut c_void, status: c_int) -> c_int;
type PamStrerror = unsafe extern "C" fn(handle: *mut c_void, errnum: c_int) -> *const c_char;

/// 会话回调需要的凭据
struct Credentials {
    user: CString,
    password: CString,
}

/// 认证当前用户；成功返回 `Ok(())`
pub fn authenticate(user: &str, password: &str) -> Result<(), String> {
    let creds = Credentials {
        user: CString::new(user).map_err(|_| "用户名包含空字节".to_string())?,
        password: CString::new(password).map_err(|_| "密码包含空字节".to_string())?,
    };

    // SAFETY: 所有符号签名与 Linux-PAM 的公开 ABI 一致，回调只在
    // `pam_authenticate` 调用期间使用 `creds`，其生命周期覆盖整个调用。
    unsafe {
        let library =
            Library::new("libpam.so.0").map_err(|error| format!("加载 PAM 失败：{error}"))?;
        let start: libloading::Symbol<PamStart> = library
            .get(b"pam_start\0")
            .map_err(|error| format!("PAM 缺少 pam_start：{error}"))?;
        let authenticate: libloading::Symbol<PamAuthenticate> = library
            .get(b"pam_authenticate\0")
            .map_err(|error| format!("PAM 缺少 pam_authenticate：{error}"))?;
        let end: libloading::Symbol<PamEnd> = library
            .get(b"pam_end\0")
            .map_err(|error| format!("PAM 缺少 pam_end：{error}"))?;
        let strerror: Option<libloading::Symbol<PamStrerror>> = library.get(b"pam_strerror\0").ok();

        let conv = PamConv {
            conv: Some(conversation),
            appdata_ptr: &creds as *const Credentials as *mut c_void,
        };
        let service = CString::new("login").expect("服务名固定");

        let mut handle: *mut c_void = ptr::null_mut();
        let status = start(service.as_ptr(), creds.user.as_ptr(), &conv, &mut handle);
        if status != PAM_SUCCESS {
            return Err(describe(strerror.as_ref(), ptr::null_mut(), status));
        }

        let status = authenticate(handle, 0);
        let text = if status == PAM_SUCCESS {
            Ok(())
        } else {
            Err(describe(strerror.as_ref(), handle, status))
        };
        end(handle, status);
        text
    }
}

/// 把 PAM 错误码翻译成可读文本
fn describe(
    strerror: Option<&libloading::Symbol<PamStrerror>>,
    handle: *mut c_void,
    code: c_int,
) -> String {
    match strerror {
        Some(strerror) => {
            // SAFETY: pam_strerror 返回静态字符串或请求上下文的文本
            let message = unsafe { CStr::from_ptr(strerror(handle, code)) };
            format!("认证失败：{}", message.to_string_lossy())
        }
        None => format!("认证失败（PAM 错误码 {code}）"),
    }
}

/// PAM 会话回调
///
/// 密码提示返回预先输入的密码；用户名提示返回当前用户名；
/// 信息类消息返回空响应。
unsafe extern "C" fn conversation(
    num_msg: c_int,
    msg: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata: *mut c_void,
) -> c_int {
    if num_msg <= 0 || msg.is_null() || resp.is_null() || appdata.is_null() {
        return PAM_CONV_ERR;
    }
    let creds = &*(appdata as *const Credentials);
    let count = num_msg as usize;

    let responses = libc::calloc(count, std::mem::size_of::<PamResponse>()) as *mut PamResponse;
    if responses.is_null() {
        return PAM_BUF_ERR;
    }

    for index in 0..count {
        let message = *msg.add(index);
        if message.is_null() {
            libc::free(responses as *mut c_void);
            return PAM_CONV_ERR;
        }

        let answer = match (*message).msg_style {
            PAM_PROMPT_ECHO_OFF => creds.password.as_ptr(),
            PAM_PROMPT_ECHO_ON => creds.user.as_ptr(),
            PAM_ERROR_MSG | PAM_TEXT_INFO => ptr::null(),
            _ => {
                libc::free(responses as *mut c_void);
                return PAM_CONV_ERR;
            }
        };

        // PAM 会在用完后 free 掉响应字符串，所以必须复制一份
        let duplicated = if answer.is_null() {
            ptr::null_mut()
        } else {
            libc::strdup(answer)
        };
        (*responses.add(index)).resp = duplicated;
        (*responses.add(index)).resp_retcode = 0;
    }

    *resp = responses;
    PAM_SUCCESS
}

/// 当前登录用户名
pub fn current_user() -> String {
    // SAFETY: getpwuid 返回的指针在后续调用前一直有效，这里立即复制出用户名
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() {
            return std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        }
        CStr::from_ptr((*entry).pw_name)
            .to_string_lossy()
            .into_owned()
    }
}
