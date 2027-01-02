#pragma once

// AOS 严格链单二进制推理引擎 — OpenCode HTTP/SSE 协议构造器与 SHA256 自校封装。
//
// 契约来源：
//   compositor/crates/aos-agent-chat/src/engine.rs  —— 11 个 HTTP 端点与请求体
//   compositor/crates/aos-agent-chat/src/bridge.rs  —— belongs() 过滤、part() 三条件
//   build/real-machine/aos-opencode-bridge.py       —— 仅作事件字段语义参考（不进严格链）
//
// 硬约束：
//   * 所有会话级 SSE 事件必须带 properties.sessionID（bridge.rs::belongs）
//   * message.part.updated 的 part 必须含 type:"text"、messageID（属已声明 assistant
//     message）、text 非空、time.end 存在（bridge.rs::part 三条件）
//   * cost 恒 0.0（本机推理零费用，预算账本不退化）
//   * 命名规范 ses_/msg_/prt_<16hex>

#include <nlohmann/json.hpp>
#include <hash/hash.h>

extern "C" {
#include <hash/sha256/sha256.h>
}

#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <functional>
#include <iomanip>
#include <memory>
#include <mutex>
#include <random>
#include <sstream>
#include <string>
#include <unordered_map>
#include <vector>

namespace aos {
namespace strict {

using Json = nlohmann::json;

inline constexpr const char *kProviderId = "aos-strict";
inline constexpr const char *kListenAddr = "127.0.0.1";
inline constexpr int kListenPort = 4096;
inline constexpr const char *kDefaultModelId = "Qwen3-0.6B-Q3_K_M";
inline constexpr const char *kDefaultModelFile = "Qwen3-0.6B-Q3_K_M.gguf";
inline constexpr const char *kDefaultModelPath = "/aos/models/Qwen3-0.6B-Q3_K_M.gguf";
inline constexpr const char *kDefaultManifestPath = "/etc/aos/inference/model-manifest.json";
inline constexpr const char *kDefaultSessionPath = "/var/lib/aos/inference/sessions.json";
inline constexpr int kSseHeartbeatSec = 15;

// ------------------------------ 时间与 ID --------------------------------

inline int64_t now_ms() {
  using namespace std::chrono;
  return duration_cast<milliseconds>(steady_clock::now().time_since_epoch()).count();
}

inline int64_t now_unix_ms() {
  using namespace std::chrono;
  return duration_cast<milliseconds>(system_clock::now().time_since_epoch()).count();
}

/// 生成 <prefix>_<16hex>（与宿主桥 uuid4().hex[:16] 命名口径一致）
inline std::string new_id(const std::string &prefix) {
  static std::mutex mu;
  static std::mt19937_64 rng([] {
    std::random_device rd;
    return (static_cast<uint64_t>(rd()) << 32) ^ static_cast<uint64_t>(rd()) ^
           static_cast<uint64_t>(now_unix_ms());
  }());
  uint64_t value = 0;
  {
    std::lock_guard<std::mutex> lock(mu);
    value = rng();
  }
  std::ostringstream oss;
  oss << prefix << '_' << std::hex << std::nouppercase << std::setw(16)
      << std::setfill('0') << value;
  return oss.str();
}

inline bool is_valid_session_id(const std::string &id) {
  if (id.size() < 4 || id.size() > 64) {
    return false;
  }
  for (char c : id) {
    const bool ok = (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') ||
                    (c >= '0' && c <= '9') || c == '_' || c == '-';
    if (!ok) {
      return false;
    }
  }
  return true;
}

// ------------------------------ SHA256 自校 -------------------------------

/// 复用 llama.cpp vendor/hash/sha256（流式，避免整份 GGUF 一次性读入内存）
class Sha256Util {
 public:
  static std::string hex_of_digest(const unsigned char *digest, size_t len) {
    static const char kHex[] = "0123456789abcdef";
    std::string out;
    out.reserve(len * 2);
    for (size_t i = 0; i < len; ++i) {
      out += kHex[digest[i] >> 4];
      out += kHex[digest[i] & 0x0f];
    }
    return out;
  }

  static std::string sha256_hex(const void *data, size_t len) {
    return hash_sha256_hex(data, len);
  }

  static std::string sha256_file(const std::string &path, int64_t *bytes_out = nullptr) {
    if (bytes_out != nullptr) {
      *bytes_out = 0;
    }
    std::ifstream in(path, std::ios::binary);
    if (!in.is_open()) {
      return "";
    }
    sha256_t ctx;
    sha256_init(&ctx);
    std::vector<unsigned char> buffer(64 * 1024);
    int64_t total = 0;
    while (in.good()) {
      in.read(reinterpret_cast<char *>(buffer.data()),
              static_cast<std::streamsize>(buffer.size()));
      const std::streamsize got = in.gcount();
      if (got > 0) {
        sha256_update(&ctx, buffer.data(), static_cast<size_t>(got));
        total += static_cast<int64_t>(got);
      }
      if (got < static_cast<std::streamsize>(buffer.size())) {
        break;
      }
    }
    if (in.bad()) {
      return "";
    }
    unsigned char digest[SHA256_DIGEST_SIZE];
    sha256_final(&ctx, digest);
    if (bytes_out != nullptr) {
      *bytes_out = total;
    }
    return hex_of_digest(digest, SHA256_DIGEST_SIZE);
  }
};

// ------------------------------ 会话数据 ----------------------------------

/// 一轮对话消息（role 取 user / assistant；system 单独由请求携带不落历史）
struct ChatMessage {
  std::string role;
  std::string content;

  Json to_json() const { return Json{{"role", role}, {"content", content}}; }

  static ChatMessage from_json(const Json &j) {
    ChatMessage m;
    if (!j.is_object()) {
      return m;
    }
    m.role = j.value("role", "user");
    m.content = j.value("content", std::string());
    return m;
  }
};

struct Session {
  std::string id;
  int64_t created_ms = 0;
  std::string status = "idle";
  std::string provider_id = kProviderId;
  std::string model_id = kDefaultModelId;
  int64_t tokens_input = 0;
  int64_t tokens_output = 0;
  double cost = 0.0;
  /// 多轮对话历史（user/assistant 交替；上限由 SessionStore 维护）
  std::vector<ChatMessage> messages;

  Json to_json() const {
    Json history = Json::array();
    for (const auto &m : messages) {
      history.push_back(m.to_json());
    }
    return Json{
        {"id", id},
        {"created", created_ms},
        {"model", {{"providerID", provider_id}, {"id", model_id}}},
        {"status", status},
        {"tokens", {{"input", tokens_input}, {"output", tokens_output}}},
        {"cost", cost},
        {"messages", history},
    };
  }

  static Session from_json(const Json &j) {
    Session s;
    s.id = j.value("id", "");
    s.created_ms = j.value("created", now_ms());
    s.status = j.value("status", "idle");
    if (j.contains("model") && j["model"].is_object()) {
      s.provider_id = j["model"].value("providerID", std::string(kProviderId));
      s.model_id = j["model"].value("id", std::string(kDefaultModelId));
    }
    if (j.contains("tokens") && j["tokens"].is_object()) {
      s.tokens_input = j["tokens"].value("input", static_cast<int64_t>(0));
      s.tokens_output = j["tokens"].value("output", static_cast<int64_t>(0));
    }
    if (j.contains("messages") && j["messages"].is_array()) {
      for (const auto &item : j["messages"]) {
        ChatMessage m = ChatMessage::from_json(item);
        if ((m.role == "user" || m.role == "assistant") && !m.content.empty()) {
          s.messages.push_back(std::move(m));
        }
      }
    }
    s.cost = 0.0;  // 本机推理恒零费用
    return s;
  }
};

// ------------------------------ 事件构造器 --------------------------------

/// 严格对齐 engine.rs / bridge.rs 的 OpenCode SSE 事件构造器
class OpenCodeProtocol {
 public:
  explicit OpenCodeProtocol(std::string provider_id = kProviderId,
                            std::string model_id = kDefaultModelId)
      : provider_id_(std::move(provider_id)), model_id_(std::move(model_id)) {}

  const std::string &provider_id() const { return provider_id_; }
  const std::string &model_id() const { return model_id_; }
  std::string model_ref() const { return provider_id_ + "/" + model_id_; }

  static Json event(const std::string &type, Json properties) {
    return Json{{"type", type}, {"properties", std::move(properties)}};
  }

  static Json server_connected() { return event("server.connected", Json::object()); }

  static Json session_status(const std::string &sid, const std::string &type) {
    return event("session.status",
                 Json{{"sessionID", sid}, {"status", {{"type", type}}}});
  }

  static Json message_updated(const std::string &sid, const std::string &msg_id,
                              const std::string &role = "assistant") {
    return event("message.updated",
                 Json{{"sessionID", sid},
                      {"info", {{"id", msg_id}, {"role", role}, {"sessionID", sid}}}});
  }

  Json session_updated(const std::string &sid, int64_t input_tokens = 0,
                       int64_t output_tokens = 0) const {
    return event("session.updated",
                 Json{{"sessionID", sid},
                      {"info",
                       {{"id", sid},
                        {"model", {{"providerID", provider_id_}, {"id", model_id_}}},
                        {"tokens", {{"input", input_tokens}, {"output", output_tokens}}},
                        {"cost", 0.0}}}});
  }

  static Json message_part_delta(const std::string &sid, const std::string &part_id,
                                 const std::string &delta) {
    return event("message.part.delta",
                 Json{{"sessionID", sid},
                      {"partID", part_id},
                      {"field", "text"},
                      {"delta", delta}});
  }

  /// bridge.rs::part() 三条件硬满足：time.end 存在、messageID 属 assistant、text 非空
  static Json message_part_updated(const std::string &sid, const std::string &part_id,
                                   const std::string &msg_id, const std::string &text,
                                   int64_t start_ms, int64_t end_ms) {
    return event("message.part.updated",
                 Json{{"sessionID", sid},
                      {"part",
                       {{"id", part_id},
                        {"type", "text"},
                        {"messageID", msg_id},
                        {"text", text},
                        {"time", {{"start", start_ms}, {"end", end_ms}}}}}});
  }

  static Json session_idle(const std::string &sid) {
    return event("session.idle", Json{{"sessionID", sid}});
  }

  static Json session_error(const std::string &sid, const std::string &detail) {
    return event("session.error",
                 Json{{"sessionID", sid},
                      {"error", {{"name", "InferenceError"}, {"message", detail}}}});
  }

  static Json permission_asked(const std::string &sid, const std::string &id,
                               const std::string &title) {
    return event("permission.asked",
                 Json{{"sessionID", sid}, {"id", id}, {"permission", title}});
  }

  static std::string to_sse_frame(const Json &ev) {
    return "data: " +
           ev.dump(-1, ' ', false, Json::error_handler_t::replace) + "\n\n";
  }

 private:
  std::string provider_id_;
  std::string model_id_;
};

// ------------------------------ 通用常量 ----------------------------------

inline Json health_json(const std::string &model_ref) {
  return Json{{"healthy", true},
              {"version", "aos-strict-inference"},
              {"model", model_ref},
              {"ready", true}};
}

inline Json config_json(const std::string &model_ref) {
  return Json{{"model", model_ref}};
}

inline Json providers_json(const std::string &provider_id, const std::string &model_id,
                           const std::string &model_ref) {
  // settings.rs::test() 读取 providers 为数组并匹配 item["id"]；
  // 同时给 default 对象以兼容按对象消费的客户端。
  return Json{
      {"providers",
       Json::array({Json{{"id", provider_id},
                         {"name", provider_id},
                         {"env", {provider_id + "_API_KEY"}},
                         {"models", Json::array({Json{{"id", model_id},
                                                      {"name", model_id}}})}}})},
      {"default",
       {{"model", {{"providerID", provider_id}, {"modelID", model_id}}},
        {"model_ref", model_ref}}}};
}

inline Json openai_models_json(const std::string &model_ref) {
  return Json{{"object", "list"},
              {"data", Json::array({Json{{"id", model_ref}, {"object", "model"}}})}};
}

}  // namespace strict
}  // namespace aos
