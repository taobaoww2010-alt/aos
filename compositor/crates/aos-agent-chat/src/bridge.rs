//! OpenCode 事件 → AOS IPC 的纯函数映射
//!
//! 所有字段都按「缺失就跳过」处理：上游事件属于内部实现，升级改名时
//! 只丢一次展示，不影响对话主链路。

use std::collections::HashSet;

use aos_ipc::{AgentTraceItem, Request};
use serde_json::Value;

#[derive(Default)]
pub struct BridgeState {
    pub session: Option<String>,
    pub sessions: u32,
    pub model: Option<(String, String)>,
    /// 引擎侧的 user / assistant 消息 id
    user_messages: HashSet<String>,
    assistant_messages: HashSet<String>,
    /// 已发过最终文本的 part
    finalized: HashSet<String>,
    /// 最近的步骤开始时间（毫秒）
    step_started: Option<u64>,
    totals_input: u64,
    totals_output: u64,
    totals_cost: f64,
    /// 当前提示词，用于 CopilotState
    pub prompt: String,
    /// 当前提示词全文，用于把「问题 → 回答」沉淀成知识
    pub question: String,
    pub busy: bool,
    pub just_idled: bool,
    /// 用户暂停/接管：抑制 abort 之后的 idle/busy 回写，避免状态被覆盖
    pub paused: bool,
    pub trace: Vec<AgentTraceItem>,
    trace_dirty: bool,
}

impl BridgeState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 开始一条新提示词
    pub fn note_prompt(&mut self, text: &str) {
        self.prompt = text.chars().take(60).collect();
        self.question = text.chars().take(2000).collect();
        self.busy = true;
        self.just_idled = false;
        self.paused = false;
    }

    pub fn usage(&self) -> Request {
        Request::AgentUsage {
            input: self.totals_input,
            output: self.totals_output,
            cost: self.totals_cost,
            sessions: self.sessions,
        }
    }

    /// 引擎累计花费（美元口径），预算账本按增量累加
    pub fn cost(&self) -> f64 {
        self.totals_cost
    }

    /// 事件是否属于当前会话
    fn belongs(&self, session_id: &str) -> bool {
        self.session
            .as_deref()
            .map(|current| current == session_id)
            .unwrap_or(true)
    }

    pub fn apply(&mut self, event: &Value, observe: bool) -> Vec<Request> {
        let mut out = Vec::new();
        let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
        let props = event.get("properties").cloned().unwrap_or(Value::Null);
        let session_id = props
            .get("sessionID")
            .and_then(Value::as_str)
            .unwrap_or("");

        // 会话级事件必须先过滤；server.connected 等没有 sessionID
        if !session_id.is_empty() && !self.belongs(session_id) {
            return out;
        }

        match kind {
            "server.connected" => {}
            "session.updated" => {
                if let Some(info) = props.get("info") {
                    if let Some(model) = info.get("model") {
                        let provider = model
                            .get("providerID")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let id = model.get("id").and_then(Value::as_str).unwrap_or("");
                        if !provider.is_empty() && !id.is_empty() {
                            self.model = Some((provider.to_string(), id.to_string()));
                        }
                    }
                    if let Some(tokens) = info.get("tokens") {
                        let input = tokens.get("input").and_then(Value::as_u64).unwrap_or(0);
                        let output = tokens.get("output").and_then(Value::as_u64).unwrap_or(0);
                        self.totals_input = self.totals_input.max(input);
                        self.totals_output = self.totals_output.max(output);
                    }
                    if let Some(cost) = info.get("cost").and_then(Value::as_f64) {
                        self.totals_cost = self.totals_cost.max(cost);
                    }
                    out.push(self.usage());
                }
            }
            "session.status" => {
                let status = props
                    .get("status")
                    .and_then(|status| status.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match status {
                    "busy" => {
                        // 暂停/接管后进行中的 abort 仍可能回放 busy，别覆盖用户态
                        if !self.paused {
                            self.busy = true;
                            out.push(Request::AgentStatus {
                                state: "BUSY".into(),
                                detail: "引擎执行中".into(),
                            });
                            out.push(Request::CopilotState {
                                mode: "busy".into(),
                                task: self.prompt.clone(),
                                detail: "opencode 正在处理…".into(),
                            });
                        }
                    }
                    "retry" => {
                        let message = props
                            .get("status")
                            .and_then(|status| status.get("message"))
                            .and_then(Value::as_str)
                            .unwrap_or("重试中");
                        out.push(Request::AgentStatus {
                            state: "BUSY".into(),
                            detail: message.chars().take(120).collect(),
                        });
                        out.push(Request::CopilotState {
                            mode: "retry".into(),
                            task: self.prompt.clone(),
                            detail: message.chars().take(120).collect(),
                        });
                    }
                    "idle" => self.idle(observe, &mut out),
                    _ => {}
                }
            }
            "session.idle" => self.idle(observe, &mut out),
            "session.error" => {
                let detail = props
                    .get("error")
                    .map(error_text)
                    .unwrap_or_else(|| "引擎返回错误".to_string());
                out.push(Request::AgentStatus {
                    state: "ERROR".into(),
                    detail: detail.chars().take(160).collect(),
                });
                out.push(Request::CopilotState {
                    mode: "error".into(),
                    task: self.prompt.clone(),
                    detail: detail.chars().take(160).collect(),
                });
                out.push(Request::AgentReply {
                    text: format!(":: 引擎错误：{detail}"),
                });
                self.busy = false;
                self.just_idled = true;
            }
            "message.updated" => {
                if let Some(info) = props.get("info") {
                    let id = info.get("id").and_then(Value::as_str).unwrap_or("");
                    let role = info.get("role").and_then(Value::as_str).unwrap_or("");
                    if !id.is_empty() {
                        if role == "user" {
                            self.user_messages.insert(id.to_string());
                        } else if role == "assistant" {
                            self.assistant_messages.insert(id.to_string());
                        }
                    }
                }
            }
            "message.part.delta" => {
                let field = props.get("field").and_then(Value::as_str).unwrap_or("");
                let id = props.get("partID").and_then(Value::as_str).unwrap_or("");
                let delta = props.get("delta").and_then(Value::as_str).unwrap_or("");
                if field == "text" && !id.is_empty() && !delta.is_empty() && !self.finalized.contains(id)
                {
                    out.push(Request::AgentDelta {
                        id: id.to_string(),
                        text: delta.to_string(),
                    });
                }
            }
            "message.part.updated" => {
                if let Some(part) = props.get("part") {
                    self.part(part, &mut out);
                }
            }
            "todo.updated" => {
                if let Some(todos) = props.get("todos").and_then(Value::as_array) {
                    self.todos(todos, &mut out);
                }
            }
            "permission.asked" => {
                let id = props.get("id").and_then(Value::as_str).unwrap_or("");
                let title = props
                    .get("permission")
                    .and_then(Value::as_str)
                    .unwrap_or("permission");
                let detail = permission_detail(&props);
                if !id.is_empty() {
                    out.push(Request::AgentPermission {
                        id: id.to_string(),
                        title: title.to_string(),
                        detail: detail.clone(),
                    });
                    out.push(Request::AgentStatus {
                        state: "WAITING".into(),
                        detail: "等待授权".into(),
                    });
                    out.push(Request::CopilotState {
                        mode: "waiting".into(),
                        task: self.prompt.clone(),
                        detail: format!("{title} · {detail}"),
                    });
                    self.trace_insert(AgentTraceItem {
                        id: format!("perm-{id}"),
                        kind: "permission".into(),
                        title: title.to_string(),
                        detail,
                        state: "pending".into(),
                        ms: 0,
                        tokens: 0,
                        cost: 0.0,
                    });
                }
            }
            "permission.replied" => {
                let reply = props.get("reply").and_then(Value::as_str).unwrap_or("once");
                let request_id = props
                    .get("requestID")
                    .or_else(|| props.get("id"))
                    .and_then(Value::as_str);
                if let Some(request_id) = request_id {
                    if let Some(item) = self
                        .trace
                        .iter_mut()
                        .find(|item| item.id == format!("perm-{request_id}"))
                    {
                        item.state = if reply == "reject" { "error" } else { "done" }.into();
                        item.detail = format!("{} · {reply}", item.detail);
                        self.trace_dirty = true;
                    }
                }
                out.push(Request::AgentPermission {
                    id: String::new(),
                    title: String::new(),
                    detail: String::new(),
                });
                out.push(Request::AgentStatus {
                    state: "BUSY".into(),
                    detail: format!("授权：{reply}"),
                });
                out.push(Request::CopilotState {
                    mode: "busy".into(),
                    task: self.prompt.clone(),
                    detail: "opencode 正在处理…".into(),
                });
            }
            _ => {}
        }

        if self.trace_dirty && !self.trace.is_empty() {
            self.trace_dirty = false;
            out.push(Request::AgentTrace {
                items: self.trace.clone(),
            });
        }
        out
    }

    fn idle(&mut self, observe: bool, out: &mut Vec<Request>) {
        self.busy = false;
        for item in self.trace.iter_mut() {
            if item.state == "running" {
                item.state = "done".into();
            }
        }
        self.trace_dirty = true;
        // 暂停/接管时 abort 会回放 idle，保留用户态，不重置为 READY/idle
        if self.paused {
            self.just_idled = false;
            return;
        }
        self.just_idled = true;
        out.push(Request::AgentStatus {
            state: "READY".into(),
            detail: "回复已返回".into(),
        });
        out.push(Request::CopilotState {
            mode: if observe { "observe" } else { "idle" }.into(),
            task: String::new(),
            detail: "回复已返回".into(),
        });
    }

    fn part(&mut self, part: &Value, out: &mut Vec<Request>) {
        let id = part.get("id").and_then(Value::as_str).unwrap_or("");
        let kind = part.get("type").and_then(Value::as_str).unwrap_or("");
        let message = part.get("messageID").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => {
                let finished = part
                    .get("time")
                    .and_then(|time| time.get("end"))
                    .is_some();
                if !finished
                    || !self.assistant_messages.contains(message)
                    || self.finalized.contains(id)
                {
                    return;
                }
                let text = part.get("text").and_then(Value::as_str).unwrap_or("");
                if text.trim().is_empty() {
                    return;
                }
                self.finalized.insert(id.to_string());
                out.push(Request::AgentReply {
                    text: text.to_string(),
                });
            }
            "step-start" => {
                self.step_started = part
                    .get("time")
                    .and_then(|time| time.get("start"))
                    .and_then(Value::as_u64);
                if id.is_empty() {
                    return;
                }
                let (index, total, done) = self.todo_progress();
                out.push(Request::AgentStep {
                    index,
                    total,
                    done,
                    title: "推理".into(),
                    state: "running".into(),
                });
                self.trace_insert(AgentTraceItem {
                    id: id.to_string(),
                    kind: "step".into(),
                    title: "推理".into(),
                    detail: String::new(),
                    state: "running".into(),
                    ms: 0,
                    tokens: 0,
                    cost: 0.0,
                });
            }
            "step-finish" => {
                let tokens = part.get("tokens");
                let input = tokens
                    .and_then(|tokens| tokens.get("input"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let output = tokens
                    .and_then(|tokens| tokens.get("output"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let cost = part.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
                self.totals_input = self.totals_input.saturating_add(input);
                self.totals_output = self.totals_output.saturating_add(output);
                self.totals_cost += cost;
                out.push(self.usage());
                let ms = part
                    .get("time")
                    .and_then(|time| time.get("end"))
                    .and_then(Value::as_u64)
                    .zip(self.step_started)
                    .map(|(end, start)| end.saturating_sub(start))
                    .unwrap_or(0);
                if let Some(item) = self
                    .trace
                    .iter_mut()
                    .rev()
                    .find(|item| item.kind == "step" && item.state == "running")
                {
                    item.state = "done".into();
                    item.ms = ms;
                    item.tokens = input + output;
                    item.cost = cost;
                    self.trace_dirty = true;
                }
                self.step_started = None;
            }
            "tool" => {
                self.tool(part, out);
            }
            _ => {}
        }
    }

    fn tool(&mut self, part: &Value, out: &mut Vec<Request>) {
        let id = part.get("id").and_then(Value::as_str).unwrap_or("");
        let tool = part.get("tool").and_then(Value::as_str).unwrap_or("tool");
        let state = part.get("state").cloned().unwrap_or(Value::Null);
        let status = state.get("status").and_then(Value::as_str).unwrap_or("pending");
        let detail = tool_detail(&state);
        let started = state
            .get("time")
            .and_then(|time| time.get("start"))
            .and_then(Value::as_u64);
        let ended = state
            .get("time")
            .and_then(|time| time.get("end"))
            .and_then(Value::as_u64);
        let ms = started
            .zip(ended)
            .map(|(start, end)| end.saturating_sub(start))
            .unwrap_or(0);

        let (index, total, done) = self.todo_progress();
        out.push(Request::AgentStep {
            index,
            total,
            done,
            title: format!("工具 · {tool}"),
            state: status.to_string(),
        });
        out.push(Request::CopilotState {
            mode: "busy".into(),
            task: self.prompt.clone(),
            detail: format!("{tool} · {detail}"),
        });
        self.trace_insert(AgentTraceItem {
            id: id.to_string(),
            kind: "tool".into(),
            title: tool.to_string(),
            detail,
            state: match status {
                "completed" => "done",
                "error" => "error",
                "running" => "running",
                _ => "pending",
            }
            .into(),
            ms,
            tokens: 0,
            cost: 0.0,
        });
    }

    fn todos(&mut self, todos: &[Value], out: &mut Vec<Request>) {
        let total = todos.len() as u32;
        let done = todos
            .iter()
            .filter(|todo| todo.get("status").and_then(Value::as_str) == Some("completed"))
            .count() as u32;
        let current = todos
            .iter()
            .enumerate()
            .find(|(_, todo)| {
                todo.get("status").and_then(Value::as_str) == Some("in_progress")
            })
            .or_else(|| {
                todos.iter().enumerate().find(|(_, todo)| {
                    todo.get("status").and_then(Value::as_str) == Some("pending")
                })
            });
        let (index, title, state) = match current {
            Some((position, todo)) => (
                position as u32 + 1,
                todo.get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("步骤")
                    .to_string(),
                match todo.get("status").and_then(Value::as_str) {
                    Some("completed") => "done",
                    Some("in_progress") => "running",
                    Some("cancelled") => "error",
                    _ => "pending",
                }
                .to_string(),
            ),
            None if total > 0 => (total, "全部完成".to_string(), "done".to_string()),
            None => (0, String::new(), "pending".to_string()),
        };
        if total > 0 {
            out.push(Request::AgentStep {
                index,
                total,
                done,
                title: title.clone(),
                state: state.clone(),
            });
        }
        for (position, todo) in todos.iter().enumerate() {
            let content = todo.get("content").and_then(Value::as_str).unwrap_or("");
            if content.is_empty() {
                continue;
            }
            let state = match todo.get("status").and_then(Value::as_str) {
                Some("completed") => "done",
                Some("in_progress") => "running",
                Some("cancelled") => "error",
                _ => "pending",
            };
            self.trace_insert(AgentTraceItem {
                id: format!("todo-{position}"),
                kind: "step".into(),
                title: content.to_string(),
                detail: todo
                    .get("priority")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                state: state.into(),
                ms: 0,
                tokens: 0,
                cost: 0.0,
            });
        }
    }

    fn todo_progress(&self) -> (u32, u32, u32) {
        let items: Vec<&AgentTraceItem> = self
            .trace
            .iter()
            .filter(|item| item.id.starts_with("todo-"))
            .collect();
        let total = items.len() as u32;
        let done = items.iter().filter(|item| item.state == "done").count() as u32;
        let index = items
            .iter()
            .position(|item| item.state == "running")
            .map(|position| position as u32 + 1)
            .unwrap_or_else(|| done + 1)
            .min(total.max(1));
        (index, total, done)
    }

    fn trace_insert(&mut self, item: AgentTraceItem) {
        self.trace_dirty = true;
        if let Some(existing) = self.trace.iter_mut().find(|entry| entry.id == item.id) {
            *existing = item;
        } else {
            self.trace.push(item);
            if self.trace.len() > 200 {
                self.trace.remove(0);
            }
        }
    }
}

/// 权限内容：优先命令/路径，其次 patterns
fn permission_detail(props: &Value) -> String {
    let patterns = props
        .get("patterns")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let metadata = props.get("metadata").cloned().unwrap_or(Value::Null);
    let command = text_in(&metadata, &["command", "cmd", "path", "filePath", "file"]);
    if !command.is_empty() {
        command
    } else if !patterns.is_empty() {
        patterns.chars().take(120).collect()
    } else {
        "请求执行操作".to_string()
    }
}

fn tool_detail(state: &Value) -> String {
    if let Some(input) = state.get("input") {
        let value = text_in(input, &["command", "cmd", "path", "filePath", "file", "pattern"]);
        if !value.is_empty() {
            return value.chars().take(120).collect();
        }
    }
    if let Some(title) = state.get("title").and_then(Value::as_str) {
        if !title.is_empty() {
            return title.chars().take(120).collect();
        }
    }
    state
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(120)
        .collect()
}

fn text_in(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(text) = value.get(key).and_then(Value::as_str) {
            if !text.is_empty() {
                return text.to_string();
            }
        }
    }
    String::new()
}

/// 把引擎错误压成一行可读文本
fn error_text(error: &Value) -> String {
    for key in ["message", "data", "name"] {
        if let Some(value) = error.get(key) {
            if let Some(text) = value.as_str() {
                if !text.is_empty() {
                    return text.chars().take(160).collect();
                }
            }
            if value.is_object() {
                if let Some(text) = value.get("message").and_then(Value::as_str) {
                    return text.chars().take(160).collect();
                }
            }
        }
    }
    serde_json::to_string(error)
        .unwrap_or_else(|_| "未知错误".into())
        .chars()
        .take(160)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state_with_session() -> BridgeState {
        let mut state = BridgeState::new();
        state.session = Some("ses_1".into());
        state.note_prompt("列目录");
        state
    }

    #[test]
    fn text_delta_and_final_are_deduplicated() {
        let mut state = state_with_session();
        state.assistant_messages.insert("msg_1".into());

        let delta = json!({
            "type": "message.part.delta",
            "properties": {
                "sessionID": "ses_1",
                "partID": "prt_1",
                "field": "text",
                "delta": "OK"
            }
        });
        let out = state.apply(&delta, false);
        assert!(out
            .iter()
            .any(|request| matches!(request, Request::AgentDelta { id, text } if id == "prt_1" && text == "OK")));

        let final_part = json!({
            "type": "message.part.updated",
            "properties": {
                "sessionID": "ses_1",
                "part": {
                    "id": "prt_1",
                    "messageID": "msg_1",
                    "type": "text",
                    "text": "OK",
                    "time": { "start": 1, "end": 2 }
                }
            }
        });
        let out = state.apply(&final_part, false);
        assert!(out
            .iter()
            .any(|request| matches!(request, Request::AgentReply { text } if text == "OK")));

        let out = state.apply(&final_part, false);
        assert!(!out
            .iter()
            .any(|request| matches!(request, Request::AgentReply { .. })));
    }

    #[test]
    fn todos_become_steps() {
        let mut state = state_with_session();
        let event = json!({
            "type": "todo.updated",
            "properties": {
                "sessionID": "ses_1",
                "todos": [
                    { "content": "读取仓库", "status": "completed", "priority": "high" },
                    { "content": "修复构建", "status": "in_progress", "priority": "high" },
                    { "content": "写报告", "status": "pending", "priority": "low" }
                ]
            }
        });
        let out = state.apply(&event, false);
        assert!(out.iter().any(|request| matches!(
            request,
            Request::AgentStep { index: 2, total: 3, done: 1, title, .. } if title == "修复构建"
        )));
    }

    #[test]
    fn permission_asks_and_replies() {
        let mut state = state_with_session();
        let asked = json!({
            "type": "permission.asked",
            "properties": {
                "sessionID": "ses_1",
                "id": "per_1",
                "permission": "bash",
                "patterns": ["mkdir -p ~/AOS"],
                "metadata": { "command": "mkdir -p ~/AOS" }
            }
        });
        let out = state.apply(&asked, false);
        assert!(out.iter().any(|request| matches!(
            request,
            Request::AgentPermission { id, title, detail } if id == "per_1" && title == "bash" && detail.contains("mkdir")
        )));

        let replied = json!({
            "type": "permission.replied",
            "properties": { "sessionID": "ses_1", "requestID": "per_1", "reply": "once" }
        });
        let out = state.apply(&replied, false);
        assert!(out
            .iter()
            .any(|request| matches!(request, Request::AgentPermission { id, .. } if id.is_empty())));
    }

    #[test]
    fn permission_reject_marks_trace_error() {
        let mut state = state_with_session();
        let asked = json!({
            "type": "permission.asked",
            "properties": {
                "sessionID": "ses_1",
                "id": "per_2",
                "permission": "bash",
                "patterns": ["rm -rf /tmp/x"],
                "metadata": { "command": "rm -rf /tmp/x" }
            }
        });
        state.apply(&asked, false);

        // 兼容只带 id 的实现
        let replied = json!({
            "type": "permission.replied",
            "properties": { "sessionID": "ses_1", "id": "per_2", "reply": "reject" }
        });
        let out = state.apply(&replied, false);
        assert!(out.iter().any(|request| matches!(
            request,
            Request::AgentTrace { items }
                if items.iter().any(|item| item.kind == "permission" && item.state == "error")
        )));
        assert!(out.iter().any(|request| matches!(
            request,
            Request::AgentStatus { state, .. } if state == "BUSY"
        )));
    }

    #[test]
    fn paused_suppresses_idle_and_busy() {
        let mut state = state_with_session();
        state.paused = true;

        let busy = json!({
            "type": "session.status",
            "properties": { "sessionID": "ses_1", "status": { "type": "busy" } }
        });
        let out = state.apply(&busy, false);
        assert!(!out
            .iter()
            .any(|request| matches!(request, Request::AgentStatus { .. } | Request::CopilotState { .. })));

        let idle = json!({
            "type": "session.idle",
            "properties": { "sessionID": "ses_1" }
        });
        let out = state.apply(&idle, false);
        assert!(!out
            .iter()
            .any(|request| matches!(request, Request::AgentStatus { .. } | Request::CopilotState { .. })));
        assert!(!state.just_idled, "暂停时 idle 不应触发队列派发");
        assert!(!state.busy);

        state.note_prompt("继续");
        assert!(!state.paused, "新提示词应解除暂停");
    }

    #[test]
    fn idle_reports_ready_and_usage() {
        let mut state = state_with_session();
        let event = json!({
            "type": "session.idle",
            "properties": { "sessionID": "ses_1" }
        });
        let out = state.apply(&event, true);
        assert!(state.just_idled);
        assert!(out
            .iter()
            .any(|request| matches!(request, Request::AgentStatus { state, .. } if state == "READY")));
        assert!(out.iter().any(|request| matches!(
            request,
            Request::CopilotState { mode, .. } if mode == "observe"
        )));
    }

    #[test]
    fn other_sessions_are_ignored() {
        let mut state = state_with_session();
        let event = json!({
            "type": "message.part.delta",
            "properties": {
                "sessionID": "ses_other",
                "partID": "prt_9",
                "field": "text",
                "delta": "X"
            }
        });
        assert!(state.apply(&event, false).is_empty());
    }
}
