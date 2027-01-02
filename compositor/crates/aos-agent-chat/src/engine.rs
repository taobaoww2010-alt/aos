//! OpenCode 引擎 HTTP / SSE 客户端
//!
//! 只连本机回环地址，不引入 TLS 与异步运行时。事件流在独立线程里读取，
//! 通过 mpsc 交给主循环；断线后指数退避重连（1s 起、上限 30s），
//! 读到事件即重置退避，不阻塞对话。

use std::io::{BufRead, BufReader};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};

/// 引擎地址，默认 127.0.0.1:4096
fn base_url() -> String {
    std::env::var("AOS_OPENCODE_URL").unwrap_or_else(|_| "http://127.0.0.1:4096".to_string())
}

#[derive(Clone)]
pub struct Engine {
    base: String,
    /// 普通请求：连接 2s、整体 15s
    agent: ureq::Agent,
    /// SSE：只限制连接阶段，读流不设总超时
    stream: ureq::Agent,
}

impl Engine {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(2))
            .timeout(Duration::from_secs(15))
            .build();
        let stream = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(2))
            .build();
        Self {
            base: base_url(),
            agent,
            stream,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    fn json_call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        let url = self.url(path);
        let request = match method {
            "GET" => self.agent.get(&url),
            "POST" => self.agent.post(&url),
            "PUT" => self.agent.put(&url),
            other => return Err(anyhow!("不支持的 HTTP 方法 {other}")),
        };
        let response = match body {
            Some(body) => {
                let text = serde_json::to_string(&body).context("序列化请求体")?;
                request
                    .set("content-type", "application/json")
                    .send_string(&text)
            }
            None => request.call(),
        };
        match response {
            Ok(response) => {
                let text = response.into_string().unwrap_or_default();
                if text.trim().is_empty() {
                    Ok(Value::Null)
                } else {
                    serde_json::from_str(&text)
                        .with_context(|| format!("解析 {path} 响应失败：{text:.200}"))
                }
            }
            Err(ureq::Error::Status(code, response)) => {
                let detail = response.into_string().unwrap_or_default();
                Err(anyhow!(
                    "引擎 {path} 返回 {code}：{}",
                    detail.chars().take(200).collect::<String>()
                ))
            }
            Err(error) => Err(anyhow!("请求引擎 {path} 失败：{error}")),
        }
    }

    pub fn health(&self) -> bool {
        self.agent
            .get(&self.url("/global/health"))
            .call()
            .is_ok()
    }

    /// 首次提示词前创建会话
    pub fn create_session(&self) -> Result<String> {
        let value = self.json_call("POST", "/session", Some(json!({})))?;
        value
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| anyhow!("引擎没有返回会话 id"))
    }

    /// 引擎里是否仍有该会话（用于桥重启后恢复）
    pub fn session_exists(&self, id: &str) -> bool {
        self.json_call("GET", &format!("/session/{id}"), None).is_ok()
    }

    pub fn session_count(&self) -> u32 {
        self.json_call("GET", "/session", None)
            .ok()
            .and_then(|value| value.as_array().map(Vec::len))
            .unwrap_or(0) as u32
    }

    pub fn prompt(
        &self,
        session: &str,
        model: Option<&(String, String)>,
        system: Option<&str>,
        text: &str,
    ) -> Result<()> {
        let mut body = json!({
            "parts": [{ "type": "text", "text": text }],
        });
        // 系统提示与用户文本分离：推理服务把它放进独立的 system 消息，用户文本保持原文
        if let Some(system) = system.filter(|value| !value.trim().is_empty()) {
            body["system"] = json!(system);
        }
        if let Some((provider, id)) = model {
            body["model"] = json!({ "providerID": provider, "modelID": id });
        }
        self.json_call(
            "POST",
            &format!("/session/{session}/prompt_async"),
            Some(body),
        )
        .map(|_| ())
    }

    pub fn abort(&self, session: &str) -> Result<()> {
        self.json_call("POST", &format!("/session/{session}/abort"), None)
            .map(|_| ())
    }

    pub fn reply_permission(&self, id: &str, response: &str) -> Result<()> {
        self.json_call(
            "POST",
            &format!("/permission/{id}/reply"),
            Some(json!({ "reply": response })),
        )
        .map(|_| ())
    }

    /// 当前生效的 `provider/model`
    pub fn config_model(&self) -> Option<String> {
        self.json_call("GET", "/config", None)
            .ok()
            .and_then(|value| value.get("model").and_then(Value::as_str).map(str::to_string))
    }

    pub fn providers(&self) -> Result<Value> {
        self.json_call("GET", "/config/providers", None)
    }

    /// 把 API Key 交给 OpenCode 自己保存（0600 auth.json）
    pub fn auth_set(&self, provider: &str, key: &str) -> Result<()> {
        self.json_call(
            "PUT",
            &format!("/auth/{provider}"),
            Some(json!({ "type": "api", "key": key })),
        )
        .map(|_| ())
    }

    /// 校验一个 OpenAI 兼容端点，不发送模型请求
    pub fn probe_openai(&self, base: &str, key: &str) -> Result<()> {
        let url = format!("{}/models", base.trim_end_matches('/'));
        let mut request = self.stream.get(&url);
        if !key.is_empty() {
            request = request.set("authorization", &format!("Bearer {key}"));
        }
        match request.call() {
            Ok(_) => Ok(()),
            Err(error) => Err(anyhow!("连接 {url} 失败：{error}")),
        }
    }

    /// SSE 重连退避：从 1s 起、每次翻倍、上限 30s
    fn backoff_delay(attempt: u32) -> Duration {
        let secs = 1u32.checked_shl(attempt).unwrap_or(u32::MAX).min(30);
        Duration::from_secs(secs as u64)
    }

    /// 事件流：后台线程持续读取，断线按指数退避重连
    pub fn subscribe(&self) -> Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        let engine = self.clone();
        thread::spawn(move || {
            // 退避状态只在本 SSE 线程内流转
            let mut attempt = 0u32;
            loop {
                let url = engine.url("/event");
                match engine.stream.get(&url).call() {
                    Ok(response) => {
                        let reader = BufReader::new(response.into_reader());
                        for line in reader.lines() {
                            let Ok(line) = line else { break };
                            let Some(payload) = line.strip_prefix("data: ") else {
                                continue;
                            };
                            if let Ok(value) = serde_json::from_str::<Value>(payload) {
                                if tx.send(value).is_err() {
                                    return;
                                }
                                // 成功读到事件：退避归零，下轮回到 1s
                                attempt = 0;
                            }
                        }
                        tracing::warn!("引擎事件流结束，准备重连");
                    }
                    Err(error) => tracing::debug!(%error, "引擎事件流连接失败"),
                }
                let delay = Self::backoff_delay(attempt);
                tracing::warn!(secs = delay.as_secs(), attempt, "SSE 重连退避");
                thread::sleep(delay);
                attempt = attempt.saturating_add(1);
            }
        });
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::Engine;
    use std::time::Duration;

    #[test]
    fn backoff_grows_and_caps_at_30s() {
        for (attempt, secs) in [1, 2, 4, 8, 16, 30, 30, 30].iter().enumerate() {
            assert_eq!(
                Engine::backoff_delay(attempt as u32),
                Duration::from_secs(*secs),
                "attempt={attempt} 的退避应为 {secs}s"
            );
        }
        assert_eq!(Engine::backoff_delay(u32::MAX), Duration::from_secs(30));
    }

    #[test]
    fn backoff_resets_after_success() {
        // 模拟 SSE 线程：连续失败递增，读到事件后 attempt 归零
        let mut attempt = 0u32;
        for _ in 0..6 {
            attempt = attempt.saturating_add(1);
        }
        assert_eq!(Engine::backoff_delay(attempt), Duration::from_secs(30));
        attempt = 0; // 成功读到 SSE 数据
        assert_eq!(Engine::backoff_delay(attempt), Duration::from_secs(1));
    }
}
