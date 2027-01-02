// AOS 严格链单二进制 OpenCode 协议推理引擎
//
// 启动流程（fail-closed）：
//   1. ManifestVerifier 用 llama.cpp vendor/hash/sha256 自校 /aos/models/<pinned>.gguf
//      与 /etc/aos/inference/model-manifest.json（不符立即退出，绝不连宿主）
//   2. LlamaContext 加载 GGUF（mmap、2048ctx、AOS_MODEL_THREADS 线程）
//   3. HttpServer 仅 bind 127.0.0.1:4096，复刻 engine.rs 的 11 端点 +
//      bridge.rs 的 SSE 事件序列（belongs() / part() 三条件）
//
// 运行期零 Python / curl / sha256sum / OpenSSL / libstdc++.so.6 / libgcc_s.so.1 依赖。
// 诊断模式：--status（模型/就绪/资源占用）、--quality-gate（模型质量门）。

#include "aos_strict_protocol.hpp"

#include <cpp-httplib/httplib.h>
#include <llama.h>

#include <algorithm>
#include <cctype>
#include <cstddef>
#include <condition_variable>
#include <deque>
#include <exception>
#include <iostream>
#include <limits>
#include <set>
#include <sstream>
#include <thread>

namespace aos {
namespace strict {

namespace {

std::string trim_copy(const std::string &s) {
  const auto first = s.find_first_not_of(" \t\r\n");
  if (first == std::string::npos) {
    return "";
  }
  const auto last = s.find_last_not_of(" \t\r\n");
  return s.substr(first, last - first + 1);
}

std::string to_lower(std::string s) {
  std::transform(s.begin(), s.end(), s.begin(),
                 [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
  return s;
}

int env_int(const char *name, int fallback, int min_value, int max_value) {
  const char *raw = std::getenv(name);
  if (raw == nullptr || *raw == '\0') {
    return fallback;
  }
  try {
    const int value = std::stoi(raw);
    return std::min(max_value, std::max(min_value, value));
  } catch (const std::exception &) {
    return fallback;
  }
}

int64_t rss_kb() {
  std::ifstream in("/proc/self/status");
  std::string line;
  while (std::getline(in, line)) {
    if (line.rfind("VmRSS:", 0) == 0) {
      std::istringstream iss(line.substr(6));
      int64_t kb = 0;
      iss >> kb;
      return kb;
    }
  }
  return 0;
}

std::string read_file_text(const std::string &path) {
  std::ifstream in(path, std::ios::binary);
  if (!in.is_open()) {
    return "";
  }
  std::ostringstream oss;
  oss << in.rdbuf();
  return oss.str();
}

bool write_file_atomic(const std::string &path, const std::string &content) {
  const std::string tmp = path + ".tmp";
  {
    std::ofstream out(tmp, std::ios::binary | std::ios::trunc);
    if (!out.is_open()) {
      return false;
    }
    out << content;
    out.flush();
    if (!out.good()) {
      return false;
    }
  }
  return std::rename(tmp.c_str(), path.c_str()) == 0;
}

/// 按 UTF-8 字符边界截断到不超过 max_bytes 字节（绝不切出半个多字节字符）
std::string truncate_utf8(const std::string &text, size_t max_bytes) {
  if (text.size() <= max_bytes) {
    return text;
  }
  size_t cut = max_bytes;
  while (cut > 0 &&
         (static_cast<unsigned char>(text[cut]) & 0xC0u) == 0x80u) {
    --cut;
  }
  return text.substr(0, cut);
}

}  // namespace

// ------------------------------ 清单自校 ----------------------------------

struct CheckResult {
  bool ok = false;
  std::string detail;
};

struct Manifest {
  int schema = 1;
  std::string provider_id = kProviderId;
  std::string model_id = kDefaultModelId;
  std::string model_path = kDefaultModelPath;
  int64_t model_bytes = 0;
  std::string model_sha256;
  std::string binary_sha256;
  std::string llama_commit;
  std::string license = "apache-2.0";
  std::string origin;
};

/// 严格链运行期清单/模型 SHA 自校（fail-closed，绝不回落宿主）
class ManifestVerifier {
 public:
  explicit ManifestVerifier(std::string manifest_path)
      : manifest_path_(std::move(manifest_path)) {}

  CheckResult load_manifest(Manifest *out) const {
    if (out == nullptr) {
      return {false, "null manifest output"};
    }
    const std::string text = read_file_text(manifest_path_);
    if (text.empty()) {
      return {false, "manifest missing or empty: " + manifest_path_};
    }
    Json j = Json::parse(text, nullptr, false);
    if (j.is_discarded() || !j.is_object()) {
      return {false, "manifest is not valid JSON: " + manifest_path_};
    }
    out->schema = j.value("schema", 1);
    out->provider_id = j.value("provider_id", std::string(kProviderId));
    out->model_id = j.value("model_id", std::string(kDefaultModelId));
    out->model_path = j.value("model_path", std::string(kDefaultModelPath));
    out->model_bytes = j.value("model_bytes", static_cast<int64_t>(0));
    out->model_sha256 = to_lower(j.value("model_sha256", std::string()));
    out->binary_sha256 = to_lower(j.value("binary_sha256", std::string()));
    out->llama_commit = j.value("llama_commit", std::string());
    out->license = j.value("license", std::string("apache-2.0"));
    out->origin = j.value("origin", std::string());
    if (out->model_sha256.size() != 64 || out->model_path.empty()) {
      return {false, "manifest missing model_sha256 or model_path"};
    }
    return {true, "manifest loaded"};
  }

  CheckResult verify_model(const Manifest &m, const std::string &model_override) const {
    const std::string path = model_override.empty() ? m.model_path : model_override;
    int64_t actual_bytes = 0;
    const std::string actual_sha = Sha256Util::sha256_file(path, &actual_bytes);
    if (actual_sha.empty()) {
      return {false, "model file unreadable: " + path};
    }
    if (m.model_bytes > 0 && actual_bytes != m.model_bytes) {
      return {false, "model bytes mismatch: got " + std::to_string(actual_bytes) +
                         " expected " + std::to_string(m.model_bytes)};
    }
    if (actual_sha != m.model_sha256) {
      return {false, "MODEL_SHA_FAIL: got " + actual_sha + " expected " + m.model_sha256};
    }
    return {true, "MODEL_SHA_OK " + actual_sha};
  }

  /// 仅当二进制已安装在正式路径 /usr/bin/aos-strict-inference 时校验自身 SHA，
  /// 避免开发/测试路径下误报，同时确保正式运行时二进制与清单逐字节一致。
  CheckResult verify_binary(const Manifest &m) const {
    if (m.binary_sha256.size() != 64) {
      return {true, "binary_sha256 not set"};
    }
    char exe_path[4096] = {0};
    const ssize_t n = ::readlink("/proc/self/exe", exe_path, sizeof(exe_path) - 1);
    if (n <= 0) {
      return {false, "cannot resolve /proc/self/exe"};
    }
    exe_path[n] = '\0';
    if (std::string(exe_path) != "/usr/bin/aos-strict-inference") {
      return {true, "non-installed binary path, skipped: " + std::string(exe_path)};
    }
    const std::string actual = Sha256Util::sha256_file(exe_path);
    if (actual != m.binary_sha256) {
      return {false, "BINARY_SHA_FAIL: got " + actual + " expected " + m.binary_sha256};
    }
    return {true, "BINARY_SHA_OK " + actual};
  }

 private:
  std::string manifest_path_;
};

// ------------------------------ llama.cpp 封装 -----------------------------

struct GenerationResult {
  std::string text;
  int prompt_tokens = 0;
  int completion_tokens = 0;
  int64_t elapsed_ms = 0;
  bool aborted = false;
};

class LlamaContext {
 public:
  LlamaContext() = default;
  ~LlamaContext() { free(); }
  LlamaContext(const LlamaContext &) = delete;
  LlamaContext &operator=(const LlamaContext &) = delete;

  CheckResult init_from_gguf(const std::string &gguf_path, int ctx_size, int n_threads) {
    if (model_ != nullptr) {
      return {true, "already initialized"};
    }
    llama_backend_init();
    initialized_backend_ = true;
    llama_model_params mparams = llama_model_default_params();
    mparams.n_gpu_layers = 0;  // 严格链 CPU 后端，无 GPU 依赖
    model_ = llama_model_load_from_file(gguf_path.c_str(), mparams);
    if (model_ == nullptr) {
      llama_backend_free();
      return {false, "llama_model_load_from_file failed: " + gguf_path};
    }
    vocab_ = llama_model_get_vocab(model_);
    {
      char desc[256] = {0};
      llama_model_desc(model_, desc, sizeof(desc));
      const std::string probe = to_lower(std::string(desc) + " " + gguf_path);
      qwen3_ = probe.find("qwen3") != std::string::npos;
    }
    const int train_ctx = llama_model_n_ctx_train(model_);
    ctx_size_ = std::min(ctx_size, train_ctx > 0 ? train_ctx : ctx_size);
    n_threads_ = std::max(1, n_threads);

    llama_context_params cparams = llama_context_default_params();
    cparams.n_ctx = static_cast<uint32_t>(ctx_size_);
    cparams.n_batch = 512;
    cparams.n_threads = n_threads_;
    cparams.n_threads_batch = n_threads_;
    cparams.n_seq_max = 1;
    ctx_ = llama_init_from_model(model_, cparams);
    if (ctx_ == nullptr) {
      llama_model_free(model_);
      model_ = nullptr;
      llama_backend_free();
      return {false, "llama_init_from_model failed"};
    }
    llama_sampler_chain_params sparams = llama_sampler_chain_default_params();
    sparams.no_perf = true;
    sampler_ = llama_sampler_chain_init(sparams);
    if (sampler_ == nullptr) {
      free();
      return {false, "llama_sampler_chain_init failed"};
    }
    // 135M 级模型算术优先：贪心解码最大化确定性
    llama_sampler_chain_add(sampler_, llama_sampler_init_greedy());
    return {true, "GGUF loaded: ctx=" + std::to_string(ctx_size_) +
                      " threads=" + std::to_string(n_threads_)};
  }

  bool ready() const { return model_ != nullptr && ctx_ != nullptr && sampler_ != nullptr; }
  int ctx_size() const { return ctx_size_; }
  int threads() const { return n_threads_; }

  /// 默认系统提示（agent-chat 未给 system 时使用；也是 --quality-gate 的口径）
  static const char *default_system_prompt() {
    return "You are AOS, a concise assistant. For arithmetic, compute the sum "
           "exactly and give the number only. For code or text, answer briefly "
           "and directly.";
  }

  /// 提示词 token 数（与 generate 同一 tokenize 口径：add_special=false, parse_special=true）
  int count_tokens(const std::string &text) const {
    if (text.empty() || vocab_ == nullptr) {
      return 0;
    }
    const int32_t count = llama_tokenize(vocab_, text.c_str(),
                                         static_cast<int32_t>(text.size()), nullptr, 0,
                                         false, true);
    if (count == std::numeric_limits<int32_t>::min()) {
      return std::numeric_limits<int32_t>::max();
    }
    return count > 0 ? count : -count;
  }

  /// ChatML 提示词：system（独立消息）+ 多轮历史 + 本轮 user + assistant 起始标记。
  ///
  /// Qwen3 系模型追加空的思考块 prefill（` thinking\n\n</think>\n\n`）关闭思考模式，
  /// 只输出正式回答；其它模型（SmolLM2 等）不追加。
  std::string build_prompt(const std::string &system,
                           const std::vector<ChatMessage> &history,
                           const std::string &question) const {
    const std::string sys = system.empty() ? std::string(default_system_prompt()) : system;
    std::string out;
    out.reserve(256 + sys.size() + question.size());
    out += "<|im_start|>system\n";
    out += sys;
    out += "<|im_end|>\n";
    for (const auto &m : history) {
      if ((m.role != "user" && m.role != "assistant") || m.content.empty()) {
        continue;
      }
      out += "<|im_start|>";
      out += m.role;
      out += "\n";
      out += m.content;
      out += "<|im_end|>\n";
    }
    out += "<|im_start|>user\n";
    out += question;
    out += "<|im_end|>\n<|im_start|>assistant\n";
    if (qwen3_) {
      out += " thinking\n\n</think>\n\n";
    }
    return out;
  }

  /// 单轮快捷构造（默认 system、无历史）
  std::string build_prompt(const std::string &question) const {
    return build_prompt("", {}, question);
  }

  /// 在 `max_prompt_tokens` 预算内构造提示词：先丢最旧的历史消息，再按 UTF-8
  /// 边界缩短当前问题（system 不动）。保证 assistant 起始标记与 Qwen3 思考块
  /// prefill 永远保留——旧实现在 generate 里从尾部截 token 会把它们切掉。
  std::string build_prompt_within_budget(const std::string &system,
                                         std::vector<ChatMessage> history,
                                         const std::string &question,
                                         int max_prompt_tokens) const {
    std::string prompt = build_prompt(system, history, question);
    while (!history.empty() && count_tokens(prompt) > max_prompt_tokens) {
      history.erase(history.begin());
      prompt = build_prompt(system, history, question);
    }
    if (count_tokens(prompt) > max_prompt_tokens) {
      std::string trimmed = question;
      while (!trimmed.empty() && count_tokens(prompt) > max_prompt_tokens) {
        const size_t keep = trimmed.size() > 64 ? trimmed.size() * 3 / 4 : 0;
        trimmed = truncate_utf8(trimmed, keep);
        prompt = build_prompt(system, history, trimmed);
      }
    }
    return prompt;
  }

  GenerationResult generate(const std::string &prompt, int max_tokens,
                            const std::function<void(const std::string &)> &on_token,
                            const std::atomic<bool> *abort_flag) {
    GenerationResult result;
    if (!ready()) {
      throw std::runtime_error("LlamaContext not initialized");
    }
    const int64_t t0 = now_ms();
    // 单 ctx 串行保护：prompt_async 并发请求不会踩踏 KV cache
    std::lock_guard<std::mutex> lock(mu_);

    const int32_t count = llama_tokenize(vocab_, prompt.c_str(),
                                         static_cast<int32_t>(prompt.size()),
                                         nullptr, 0, false, true);
    // n_tokens_max=0 时 llama_tokenize 返回 -needed（ Needed 为正数）
    if (count == std::numeric_limits<int32_t>::min() || count == 0) {
      throw std::runtime_error("llama_tokenize(prompt) failed");
    }
    const int32_t needed = count > 0 ? count : -count;
    const int max_prompt = std::max(1, ctx_size_ - max_tokens - 8);
    std::vector<llama_token> tokens(static_cast<size_t>(needed));
    const int32_t n_tok = llama_tokenize(vocab_, prompt.c_str(),
                                         static_cast<int32_t>(prompt.size()),
                                         tokens.data(), static_cast<int32_t>(tokens.size()),
                                         false, true);
    if (n_tok <= 0) {
      throw std::runtime_error("llama_tokenize(prompt) write failed");
    }
    if (n_tok > max_prompt) {
      // 不静默截断（旧实现会切掉末尾 assistant 起始标记/思考块 prefill）；
      // build_prompt_within_budget 负责把提示词压进预算，这里只做 fail-closed 兜底。
      throw std::runtime_error("prompt exceeds context budget: " + std::to_string(n_tok) +
                               " > " + std::to_string(max_prompt));
    }
    result.prompt_tokens = static_cast<int>(tokens.size());

    llama_memory_clear(llama_get_memory(ctx_), true);
    llama_sampler_reset(sampler_);

    const int n_prompt = static_cast<int>(tokens.size());
    std::vector<llama_pos> positions(static_cast<size_t>(n_prompt));
    std::vector<int32_t> seq_ids(static_cast<size_t>(n_prompt), 0);
    std::vector<llama_seq_id> seq_ids_data(static_cast<size_t>(n_prompt), 0);
    std::vector<llama_seq_id *> seq_id_ptrs(static_cast<size_t>(n_prompt), nullptr);
    std::vector<int8_t> logits(static_cast<size_t>(n_prompt), 0);
    for (int i = 0; i < n_prompt; ++i) {
      positions[static_cast<size_t>(i)] = i;
      seq_ids[static_cast<size_t>(i)] = 1;
      seq_id_ptrs[static_cast<size_t>(i)] = &seq_ids_data[static_cast<size_t>(i)];
    }
    logits.back() = 1;

    for (int offset = 0; offset < n_prompt; offset += 512) {
      const int chunk = std::min(512, n_prompt - offset);
      llama_batch batch{};
      batch.n_tokens = chunk;
      batch.token = tokens.data() + offset;
      batch.pos = positions.data() + offset;
      batch.n_seq_id = seq_ids.data() + offset;
      batch.seq_id = seq_id_ptrs.data() + offset;
      batch.logits = logits.data() + offset;
      if (llama_decode(ctx_, batch) != 0) {
        throw std::runtime_error("llama_decode(prompt) failed");
      }
    }
    if (abort_flag != nullptr && abort_flag->load()) {
      result.aborted = true;
      result.elapsed_ms = now_ms() - t0;
      return result;
    }

    std::string text;
    char piece[256];
    for (int step = 0; step < max_tokens; ++step) {
      if (abort_flag != nullptr && abort_flag->load()) {
        result.aborted = true;
        break;
      }
      const llama_token next = llama_sampler_sample(sampler_, ctx_, -1);
      if (llama_vocab_is_eog(vocab_, next)) {
        break;
      }
      const int32_t n_piece = llama_token_to_piece(vocab_, next, piece,
                                                   static_cast<int32_t>(sizeof(piece)),
                                                   0, false);
      if (n_piece > 0) {
        const std::string chunk(piece, static_cast<size_t>(n_piece));
        text += chunk;
        if (on_token) {
          on_token(chunk);
        }
      }
      if (step + 1 >= max_tokens) {
        break;
      }
      llama_token next_token = next;
      llama_pos pos = static_cast<llama_pos>(n_prompt + step);
      int32_t n_seq = 1;
      llama_seq_id s_id = 0;
      llama_seq_id *s_ptr = &s_id;
      int8_t want_logits = 1;
      llama_batch batch{};
      batch.n_tokens = 1;
      batch.token = &next_token;
      batch.pos = &pos;
      batch.n_seq_id = &n_seq;
      batch.seq_id = &s_ptr;
      batch.logits = &want_logits;
      if (llama_decode(ctx_, batch) != 0) {
        break;
      }
    }
    result.text = text;
    result.completion_tokens = static_cast<int>(text.size());
    result.elapsed_ms = now_ms() - t0;
    return result;
  }

  void free() {
    if (sampler_ != nullptr) {
      llama_sampler_free(sampler_);
      sampler_ = nullptr;
    }
    if (ctx_ != nullptr) {
      llama_free(ctx_);
      ctx_ = nullptr;
    }
    if (model_ != nullptr) {
      llama_model_free(model_);
      model_ = nullptr;
    }
    vocab_ = nullptr;
    if (initialized_backend_) {
      llama_backend_free();
      initialized_backend_ = false;
    }
  }

 private:
  llama_model *model_ = nullptr;
  const llama_vocab *vocab_ = nullptr;
  llama_context *ctx_ = nullptr;
  llama_sampler *sampler_ = nullptr;
  bool initialized_backend_ = false;
  bool qwen3_ = false;
  int ctx_size_ = 2048;
  int n_threads_ = 8;
  std::mutex mu_;
};

// ------------------------------ 会话存储 ----------------------------------

struct AbortFlag {
  std::atomic<bool> stopped{false};
};

class SessionStore {
 public:
  explicit SessionStore(std::string persist_path, std::string provider_id, std::string model_id)
      : persist_path_(std::move(persist_path)),
        provider_id_(std::move(provider_id)),
        model_id_(std::move(model_id)) {
    restore();
  }

  Session create() {
    std::lock_guard<std::mutex> lock(mu_);
    Session s;
    s.id = new_id("ses");
    s.created_ms = now_ms();
    s.provider_id = provider_id_;
    s.model_id = model_id_;
    sessions_[s.id] = s;
    save_atomic_locked();
    return s;
  }

  /// 未知但合法 id 按需补建（agent-chat 恢复持久会话时避免卡死）
  Session get_or_restore(const std::string &id) {
    std::lock_guard<std::mutex> lock(mu_);
    auto it = sessions_.find(id);
    if (it != sessions_.end()) {
      return it->second;
    }
    Session s;
    s.id = id;
    s.created_ms = now_ms();
    s.provider_id = provider_id_;
    s.model_id = model_id_;
    sessions_[id] = s;
    save_atomic_locked();
    return s;
  }

  bool exists(const std::string &id) const {
    std::lock_guard<std::mutex> lock(mu_);
    return sessions_.find(id) != sessions_.end();
  }

  std::vector<Session> list() const {
    std::lock_guard<std::mutex> lock(mu_);
    std::vector<Session> out;
    out.reserve(sessions_.size());
    for (const auto &kv : sessions_) {
      out.push_back(kv.second);
    }
    return out;
  }

  void set_status(const std::string &id, const std::string &status) {
    std::lock_guard<std::mutex> lock(mu_);
    auto it = sessions_.find(id);
    if (it != sessions_.end()) {
      it->second.status = status;
      save_atomic_locked();
    }
  }

  void add_tokens(const std::string &id, int64_t input, int64_t output) {
    std::lock_guard<std::mutex> lock(mu_);
    auto it = sessions_.find(id);
    if (it != sessions_.end()) {
      it->second.tokens_input += input;
      it->second.tokens_output += output;
      it->second.cost = 0.0;
      save_atomic_locked();
    }
  }

  /// 会话历史快照（副本，不持锁调用生成）
  std::vector<ChatMessage> messages(const std::string &id) const {
    std::lock_guard<std::mutex> lock(mu_);
    auto it = sessions_.find(id);
    return it == sessions_.end() ? std::vector<ChatMessage>() : it->second.messages;
  }

  /// 追加一轮 user/assistant（保留最近 16 条 = 8 轮），并原子落盘
  void append_turn(const std::string &id, const std::string &user_text,
                   const std::string &assistant_text) {
    std::lock_guard<std::mutex> lock(mu_);
    auto it = sessions_.find(id);
    if (it == sessions_.end()) {
      return;
    }
    auto &messages = it->second.messages;
    messages.push_back({"user", user_text});
    messages.push_back({"assistant", assistant_text});
    constexpr size_t kMaxMessages = 16;
    if (messages.size() > kMaxMessages) {
      messages.erase(messages.begin(),
                     messages.begin() + static_cast<std::ptrdiff_t>(messages.size() - kMaxMessages));
    }
    save_atomic_locked();
  }

  std::shared_ptr<AbortFlag> new_abort_flag(const std::string &id) {
    auto flag = std::make_shared<AbortFlag>();
    std::lock_guard<std::mutex> lock(mu_);
    aborts_[id] = flag;
    return flag;
  }

  std::shared_ptr<AbortFlag> abort_flag(const std::string &id) const {
    std::lock_guard<std::mutex> lock(mu_);
    auto it = aborts_.find(id);
    return it == aborts_.end() ? nullptr : it->second;
  }

  void set_abort(const std::string &id) {
    auto flag = abort_flag(id);
    if (flag != nullptr) {
      flag->stopped.store(true);
    }
    set_status(id, "idle");
  }

 private:
  void restore() {
    const std::string text = read_file_text(persist_path_);
    if (text.empty()) {
      return;
    }
    Json j = Json::parse(text, nullptr, false);
    if (j.is_discarded() || !j.is_object() || !j.contains("sessions") ||
        !j["sessions"].is_array()) {
      return;
    }
    std::lock_guard<std::mutex> lock(mu_);
    for (const auto &item : j["sessions"]) {
      if (!item.is_object()) {
        continue;
      }
      Session s = Session::from_json(item);
      if (is_valid_session_id(s.id)) {
        s.provider_id = provider_id_;
        s.model_id = model_id_;
        sessions_[s.id] = s;
      }
    }
  }

  void save_atomic_locked() {
    Json arr = Json::array();
    for (const auto &kv : sessions_) {
      arr.push_back(kv.second.to_json());
    }
    write_file_atomic(persist_path_, Json{{"sessions", arr}}.dump());
  }

  std::string persist_path_;
  std::string provider_id_;
  std::string model_id_;
  mutable std::mutex mu_;
  std::unordered_map<std::string, Session> sessions_;
  std::unordered_map<std::string, std::shared_ptr<AbortFlag>> aborts_;
};

// ------------------------------ SSE 广播 ----------------------------------

class SseBroadcaster {
 public:
  struct Subscriber {
    std::mutex mu;
    std::condition_variable cv;
    std::deque<std::string> queue;
    bool closed = false;

    bool wait_pop(std::string &out, std::chrono::seconds timeout) {
      std::unique_lock<std::mutex> lock(mu);
      cv.wait_for(lock, timeout, [this] { return closed || !queue.empty(); });
      if (queue.empty()) {
        return false;
      }
      out = std::move(queue.front());
      queue.pop_front();
      return true;
    }

    void push(const std::string &frame) {
      std::lock_guard<std::mutex> lock(mu);
      if (closed) {
        return;
      }
      if (queue.size() >= 1024) {
        queue.pop_front();  // 慢客户端丢弃最旧事件，不拖垮推理线程
      }
      queue.push_back(frame);
      cv.notify_one();
    }

    void close() {
      std::lock_guard<std::mutex> lock(mu);
      closed = true;
      cv.notify_all();
    }
  };

  std::shared_ptr<Subscriber> subscribe() {
    auto sub = std::make_shared<Subscriber>();
    std::lock_guard<std::mutex> lock(mu_);
    subscribers_.insert(sub);
    return sub;
  }

  void unsubscribe(const std::shared_ptr<Subscriber> &sub) {
    if (!sub) {
      return;
    }
    sub->close();
    std::lock_guard<std::mutex> lock(mu_);
    subscribers_.erase(sub);
  }

  void broadcast(const std::string &frame) {
    std::vector<std::shared_ptr<Subscriber>> snapshot;
    {
      std::lock_guard<std::mutex> lock(mu_);
      snapshot.assign(subscribers_.begin(), subscribers_.end());
    }
    for (const auto &sub : snapshot) {
      sub->push(frame);
    }
  }

  void send_to(const std::shared_ptr<Subscriber> &sub, const std::string &frame) {
    if (sub != nullptr) {
      sub->push(frame);
    }
  }

  void broadcast(const Json &event) { broadcast(OpenCodeProtocol::to_sse_frame(event)); }

  size_t subscriber_count() const {
    std::lock_guard<std::mutex> lock(mu_);
    return subscribers_.size();
  }

  void unsubscribe_all() {
    std::vector<std::shared_ptr<Subscriber>> snapshot;
    {
      std::lock_guard<std::mutex> lock(mu_);
      snapshot.assign(subscribers_.begin(), subscribers_.end());
    }
    for (const auto &sub : snapshot) {
      unsubscribe(sub);
    }
  }

 private:
  mutable std::mutex mu_;
  std::set<std::shared_ptr<Subscriber>> subscribers_;
};

// ------------------------------ 推理 worker -------------------------------

class InferenceWorker {
 public:
  InferenceWorker(SessionStore &store, LlamaContext &llama, SseBroadcaster &sse,
                  const OpenCodeProtocol &proto, int max_tokens)
      : store_(store), llama_(llama), sse_(sse), proto_(proto), max_tokens_(max_tokens) {}

  void run(const std::string &sid, const std::string &system,
           const std::string &prompt, std::shared_ptr<AbortFlag> abort_flag) {
    const int64_t t_start = now_ms();
    const std::string msg_id = new_id("msg");
    const std::string part_id = new_id("prt");
    store_.set_status(sid, "busy");

    // 1-3. 严格按 engine.rs / bridge.rs 顺序广播 busy / assistant / model
    sse_.broadcast(OpenCodeProtocol::session_status(sid, "busy"));
    sse_.broadcast(OpenCodeProtocol::message_updated(sid, msg_id, "assistant"));
    sse_.broadcast(proto_.session_updated(sid, 0, 0));

    GenerationResult gen;
    try {
      // 提示词在预算内构造：system 独立消息 + 该会话历史 + 本轮 user；超预算先丢最旧历史
      const int max_prompt = std::max(1, llama_.ctx_size() - max_tokens_ - 8);
      const std::vector<ChatMessage> history = store_.messages(sid);
      const std::string built = llama_.build_prompt_within_budget(system, history, prompt, max_prompt);
      gen = llama_.generate(
          built, max_tokens_,
          [this, &sid, &part_id](const std::string &piece) {
            sse_.broadcast(OpenCodeProtocol::message_part_delta(sid, part_id, piece));
          },
          abort_flag != nullptr ? &abort_flag->stopped : nullptr);
    } catch (const std::exception &exc) {
      if (abort_flag && abort_flag->stopped.load()) {
        sse_.broadcast(OpenCodeProtocol::session_idle(sid));
        return;
      }
      sse_.broadcast(OpenCodeProtocol::session_error(sid, exc.what()));
      store_.set_status(sid, "idle");
      return;
    }

    if (abort_flag && abort_flag->stopped.load()) {
      sse_.broadcast(OpenCodeProtocol::session_idle(sid));
      return;
    }
    const std::string text = trim_copy(gen.text);
    if (text.empty()) {
      sse_.broadcast(OpenCodeProtocol::session_error(sid, "empty inference output"));
      store_.set_status(sid, "idle");
      return;
    }
    // 把本轮 user/assistant 记进会话历史（下一轮带上下文），再广播结果
    store_.append_turn(sid, prompt, text);
    const int64_t t_end = std::max(now_ms(), t_start + 1);
    // 4. part() 三条件硬满足 -> AgentReply
    sse_.broadcast(OpenCodeProtocol::message_part_updated(sid, part_id, msg_id, text,
                                                           t_start, t_end));
    // 5-7. tokens/cost=0.0 -> idle
    sse_.broadcast(proto_.session_updated(sid, gen.prompt_tokens, gen.completion_tokens));
    store_.add_tokens(sid, gen.prompt_tokens, gen.completion_tokens);
    sse_.broadcast(OpenCodeProtocol::session_idle(sid));
    sse_.broadcast(OpenCodeProtocol::session_status(sid, "idle"));
    store_.set_status(sid, "idle");
  }

 private:
  SessionStore &store_;
  LlamaContext &llama_;
  SseBroadcaster &sse_;
  OpenCodeProtocol proto_;
  int max_tokens_;
};

// ------------------------------ 主守护进程 --------------------------------

class StrictInferenceDaemon {
 public:
  StrictInferenceDaemon(std::string manifest_path, std::string model_override,
                        int threads, int ctx_size, int port, int max_tokens)
      : verifier_(std::move(manifest_path)),
        model_override_(std::move(model_override)),
        threads_(threads),
        ctx_size_(ctx_size),
        port_(port),
        max_tokens_(max_tokens) {}

  int startup_self_check() {
    const CheckResult loaded = verifier_.load_manifest(&manifest_);
    if (!loaded.ok) {
      std::cerr << "STRICT_INFERENCE_FAIL_CLOSED: " << loaded.detail << std::endl;
      return 1;
    }
    const CheckResult model_ok = verifier_.verify_model(manifest_, model_override_);
    std::cout << model_ok.detail << std::endl;
    if (!model_ok.ok) {
      std::cerr << "STRICT_INFERENCE_FAIL_CLOSED: model SHA/bytes check failed, "
                   "refusing to start or contact any external backend"
                << std::endl;
      return 1;
    }
    const CheckResult bin_ok = verifier_.verify_binary(manifest_);
    std::cout << bin_ok.detail << std::endl;
    if (!bin_ok.ok) {
      std::cerr << "STRICT_INFERENCE_FAIL_CLOSED: " << bin_ok.detail << std::endl;
      return 1;
    }
    return 0;
  }

  int status_mode() {
    if (startup_self_check() != 0) {
      std::cout << "READY=0" << std::endl;
      return 1;
    }
    const std::string path = effective_model_path();
    int64_t bytes = 0;
    const std::string sha = Sha256Util::sha256_file(path, &bytes);
    const bool ready = !sha.empty() && sha == manifest_.model_sha256;
    std::cout << "MODEL_SHA_" << (ready ? "OK" : "FAIL") << std::endl;
    std::cout << "MODEL=" << manifest_.provider_id << "/" << manifest_.model_id << std::endl;
    std::cout << "MODEL_PATH=" << path << std::endl;
    std::cout << "MODEL_BYTES=" << bytes << std::endl;
    std::cout << "MODEL_SHA256=" << sha << std::endl;
    std::cout << "LLAMA_COMMIT=" << manifest_.llama_commit << std::endl;
    std::cout << "READY=" << (ready ? 1 : 0) << std::endl;
    std::cout << "LISTEN=" << kListenAddr << ":" << port_ << std::endl;
    std::cout << "CTX=" << ctx_size_ << std::endl;
    std::cout << "THREADS=" << threads_ << std::endl;
    std::cout << "RSS_KB=" << rss_kb() << std::endl;
    return ready ? 0 : 1;
  }

  /// T02 模型质量门：8 道随机化算术（≥6 正确）+ 2 道代码/文本非固定串。
  /// 每题带唯一 nonce 隔离知识库回放；直接调用真实 LlamaContext 生成。
  int quality_gate() {
    if (startup_self_check() != 0) {
      std::cout << "QUALITY_GATE_FAIL startup_self_check" << std::endl;
      return 1;
    }
    const CheckResult init = llama_.init_from_gguf(effective_model_path(), ctx_size_, threads_);
    std::cout << init.detail << std::endl;
    if (!init.ok) {
      std::cout << "QUALITY_GATE_FAIL llama_init" << std::endl;
      return 1;
    }
    const char *nonce_env = std::getenv("AOS_GATE_NONCE");
    const std::string nonce =
        (nonce_env != nullptr && *nonce_env != '\0') ? std::string(nonce_env) : new_id("gate");
    std::mt19937 rng(static_cast<uint32_t>(now_unix_ms() & 0xffffffffULL));
    std::uniform_int_distribution<int> dist(11, 98);
    std::atomic<bool> no_abort{false};

    int arith_ok = 0;
    for (int i = 0; i < 8; ++i) {
      const int a = dist(rng);
      const int b = dist(rng);
      const int expected = a + b;
      const std::string question = "Compute " + std::to_string(a) + " + " +
                                   std::to_string(b) +
                                   ". Reply with the number only. [nonce " +
                                   nonce + "-" + std::to_string(i) + "]";
      const GenerationResult gen =
          llama_.generate(llama_.build_prompt(question), 48, nullptr, &no_abort);
      const int extracted = answer_integer(gen.text);
      const bool pass = extracted == expected;
      if (pass) {
        ++arith_ok;
      }
      std::cout << "GATE_ARITH q=" << a << "+" << b << "=" << expected
                << " got=" << extracted << " raw=\"" << escape_one_line(gen.text) << "\" "
                << (pass ? "PASS" : "FAIL") << std::endl;
    }

    const std::string code_q = "用 Python 写一个函数 add(a, b) 返回两数之和，只给代码（校验码" +
                               nonce + "-code）";
    const std::string text_q = "用一句话解释什么是操作系统内核（校验码" + nonce + "-text）";
    const GenerationResult code_gen =
        llama_.generate(llama_.build_prompt(code_q), 128, nullptr, &no_abort);
    const GenerationResult text_gen =
        llama_.generate(llama_.build_prompt(text_q), 128, nullptr, &no_abort);
    const std::string code_low = to_lower(code_gen.text);
    const std::string text_low = to_lower(text_gen.text);
    const bool code_ok = code_low.find("def") != std::string::npos &&
                         code_low.find("return") != std::string::npos &&
                         code_gen.text.size() >= 10;
    const bool text_ok = text_gen.text.size() >= 12 &&
                         (text_low.find("内核") != std::string::npos ||
                          text_low.find("kernel") != std::string::npos ||
                          text_low.find("操作") != std::string::npos ||
                          text_low.find("系统") != std::string::npos ||
                          text_low.find("operating") != std::string::npos ||
                          text_low.find("system") != std::string::npos ||
                          text_low.find("hardware") != std::string::npos ||
                          text_low.find("resource") != std::string::npos ||
                          text_low.find("os") != std::string::npos ||
                          text_low.find("硬件") != std::string::npos ||
                          text_low.find("资源") != std::string::npos) &&
                         code_gen.text != text_gen.text;
    std::cout << "GATE_TEXT code=" << (code_ok ? "PASS" : "FAIL") << " raw=\""
              << escape_one_line(code_gen.text) << "\"" << std::endl;
    std::cout << "GATE_TEXT prose=" << (text_ok ? "PASS" : "FAIL") << " raw=\""
              << escape_one_line(text_gen.text) << "\"" << std::endl;
    std::cout << "QUALITY_GATE_SCORE arith=" << arith_ok << "/8 text="
              << ((code_ok ? 1 : 0) + (text_ok ? 1 : 0)) << "/2" << std::endl;
    const bool pass = arith_ok >= 6 && code_ok && text_ok;
    std::cout << (pass ? "QUALITY_GATE_PASS" : "QUALITY_GATE_FAIL")
              << " model=" << manifest_.model_id << " nonce=" << nonce << std::endl;
    llama_.free();
    return pass ? 0 : 1;
  }

  int serve() {
    if (startup_self_check() != 0) {
      return 1;
    }
    const CheckResult init = llama_.init_from_gguf(effective_model_path(), ctx_size_, threads_);
    std::cout << init.detail << std::endl;
    if (!init.ok) {
      std::cerr << "STRICT_INFERENCE_FAIL_CLOSED: " << init.detail << std::endl;
      return 1;
    }

    const std::string persist = env_or_default(
        "AOS_INFERENCE_SESSION_FILE", kDefaultSessionPath);
    SessionStore store(persist, manifest_.provider_id, manifest_.model_id);
    SseBroadcaster sse;
    OpenCodeProtocol proto(manifest_.provider_id, manifest_.model_id);
    InferenceWorker worker(store, llama_, sse, proto, max_tokens_);
    const std::string model_ref = proto.model_ref();
    const std::string provider_id = manifest_.provider_id;
    const std::string model_id = manifest_.model_id;

    httplib::Server svr;
    svr.set_read_timeout(120, 0);
    svr.set_write_timeout(120, 0);
    svr.set_keep_alive_timeout(120);
    svr.set_payload_max_length(4 * 1024 * 1024);
    svr.set_exception_handler([](const httplib::Request &, httplib::Response &res,
                                 std::exception_ptr ep) {
      std::string detail = "internal error";
      try {
        std::rethrow_exception(ep);
      } catch (const std::exception &e) {
        detail = e.what();
      }
      res.status = 500;
      res.set_content(Json{{"error", detail}}.dump(), "application/json; charset=utf-8");
    });

    auto json_response = [](httplib::Response &res, int code, const Json &body) {
      res.status = code;
      res.set_content(body.dump(-1, ' ', false, Json::error_handler_t::replace),
                      "application/json; charset=utf-8");
    };
    auto parse_body = [](const httplib::Request &req) -> Json {
      Json j = Json::parse(req.body, nullptr, false);
      return j.is_discarded() || !j.is_object() ? Json::object() : j;
    };

    // 1) GET /global/health
    svr.Get("/global/health", [&](const httplib::Request &, httplib::Response &res) {
      json_response(res, 200, health_json(model_ref));
    });
    // 2) GET /config
    svr.Get("/config", [&](const httplib::Request &, httplib::Response &res) {
      json_response(res, 200, config_json(model_ref));
    });
    // 3) GET /config/providers
    svr.Get("/config/providers", [&](const httplib::Request &, httplib::Response &res) {
      json_response(res, 200, providers_json(provider_id, model_id, model_ref));
    });
    // 3b) GET /v1/models + /models（settings.rs::test 的 probe_openai 用）
    auto models_handler = [&](const httplib::Request &, httplib::Response &res) {
      json_response(res, 200, openai_models_json(model_ref));
    };
    svr.Get("/v1/models", models_handler);
    svr.Get("/models", models_handler);
    // 4) GET /session
    svr.Get("/session", [&](const httplib::Request &, httplib::Response &res) {
      Json arr = Json::array();
      for (const auto &s : store.list()) {
        arr.push_back(s.to_json());
      }
      json_response(res, 200, arr);
    });
    // 5) POST /session
    svr.Post("/session", [&](const httplib::Request &, httplib::Response &res) {
      json_response(res, 200, Json{{"id", store.create().id}});
    });
    // 6) GET /session/{id}
    svr.Get(R"(/session/([^/]+))",
            [&](const httplib::Request &req, httplib::Response &res) {
              const std::string sid = req.matches[1].str();
              if (!is_valid_session_id(sid)) {
                json_response(res, 404, Json{{"error", "session not found"}});
                return;
              }
              json_response(res, 200, store.get_or_restore(sid).to_json());
            });
    // 7) POST /session/{id}/prompt_async —— 立即 202，推理在后台线程
    svr.Post(R"(/session/([^/]+)/prompt_async)",
             [&](const httplib::Request &req, httplib::Response &res) {
               const std::string sid = req.matches[1].str();
               if (!is_valid_session_id(sid) || !store.exists(sid)) {
                 json_response(res, 404, Json{{"error", "session not found"}});
                 return;
               }
               const Json body = parse_body(req);
               std::string prompt;
               if (body.contains("parts") && body["parts"].is_array()) {
                 for (const auto &part : body["parts"]) {
                   if (part.is_object() && part.value("type", "") == "text") {
                     if (!prompt.empty()) {
                       prompt += "\n";
                     }
                     prompt += part.value("text", std::string());
                   }
                 }
               }
               // system：agent-chat 把身份/机器状态/知识切片放在独立 system 字段（上限 8KB）
               std::string system;
               if (body.contains("system") && body["system"].is_string()) {
                 system = truncate_utf8(body.value("system", std::string()), 8192);
               }
               auto flag = store.new_abort_flag(sid);
               std::thread([&worker, sid, system, prompt, flag]() {
                 worker.run(sid, system, prompt, flag);
               }).detach();
               // engine.rs 15s 总超时：此处必须无阻塞立即回 202
               json_response(res, 202,
                             Json{{"sessionID", sid}, {"status", "busy"}});
             });
    // 8) POST /session/{id}/abort
    svr.Post(R"(/session/([^/]+)/abort)",
             [&](const httplib::Request &req, httplib::Response &res) {
               const std::string sid = req.matches[1].str();
               if (!is_valid_session_id(sid) || !store.exists(sid)) {
                 json_response(res, 404, Json{{"error", "session not found"}});
                 return;
               }
               store.set_abort(sid);
               sse.broadcast(OpenCodeProtocol::session_idle(sid));
               json_response(res, 200,
                             Json{{"sessionID", sid}, {"status", "idle"}});
             });
    // 9) POST /permission/{id}/reply（契约占位，不触发真实权限）
    svr.Post(R"(/permission/([^/]+)/reply)",
             [&](const httplib::Request &, httplib::Response &res) {
               json_response(res, 200, Json{{"ok", true}});
             });
    // 10) PUT /auth/{provider}（本机推理无需 key，接受但不落盘）
    svr.Put(R"(/auth/([^/]+))",
            [&](const httplib::Request &, httplib::Response &res) {
              json_response(res, 200, Json{{"ok", true}});
            });
    // 11) GET /event（SSE，先发 server.connected，每 15s : ping）
    svr.Get("/event", [&](const httplib::Request &, httplib::Response &res) {
      auto sub = sse.subscribe();
      sse.send_to(sub, OpenCodeProtocol::to_sse_frame(OpenCodeProtocol::server_connected()));
      res.set_header("Cache-Control", "no-cache");
      res.set_header("Connection", "keep-alive");
      res.set_header("X-Accel-Buffering", "no");
      res.set_chunked_content_provider(
          "text/event-stream; charset=utf-8",
          [sub](size_t /*offset*/, httplib::DataSink &sink) -> bool {
            for (;;) {
              std::string frame;
              if (!sub->wait_pop(frame, std::chrono::seconds(kSseHeartbeatSec))) {
                frame = ": ping\n\n";
              }
              if (!sink.write(frame.data(), frame.size())) {
                return false;
              }
            }
          },
          [&sse, sub](bool /*success*/) { sse.unsubscribe(sub); });
    });

    // 严格链纪律：仅监听回环，禁止 0.0.0.0 与任何外部地址
    if (!svr.bind_to_port(kListenAddr, port_)) {
      std::cerr << "STRICT_INFERENCE_FAIL: cannot bind " << kListenAddr << ":" << port_
                << std::endl;
      llama_.free();
      return 1;
    }
    std::cout << "AOS_STRICT_INFERENCE_READY model=" << model_ref
              << " listen=" << kListenAddr << ":" << port_ << " ctx=" << ctx_size_
              << " threads=" << threads_ << " rss_kb=" << rss_kb() << std::endl;
    svr.listen_after_bind();
    sse.unsubscribe_all();
    llama_.free();
    return 0;
  }

 private:
  static std::string env_or_default(const char *name, const std::string &fallback) {
    const char *v = std::getenv(name);
    return (v != nullptr && *v != '\0') ? std::string(v) : fallback;
  }

  /// 提取模型给出的算式结果：优先取第一个 '=' 之后的第一个整数，
  /// 其次退回整段回复最后一个整数。口径固定、不依赖期望值，避免把
  /// 复述算式的操作数或后续自由发挥文本里的数字误判为答案。
  static int answer_integer(const std::string &s) {
    auto first_int_from = [](const std::string &text, size_t start) -> int {
      for (size_t i = start; i < text.size(); ++i) {
        int sign = 1;
        if (text[i] == '-' && i + 1 < text.size() &&
            std::isdigit(static_cast<unsigned char>(text[i + 1]))) {
          sign = -1;
          ++i;
        }
        if (std::isdigit(static_cast<unsigned char>(text[i]))) {
          long long v = 0;
          while (i < text.size() && std::isdigit(static_cast<unsigned char>(text[i]))) {
            v = v * 10 + (text[i] - '0');
            ++i;
          }
          return static_cast<int>(sign * v);
        }
      }
      return std::numeric_limits<int>::min();
    };
    const size_t eq = s.find('=');
    if (eq != std::string::npos) {
      const int after_eq = first_int_from(s, eq + 1);
      if (after_eq != std::numeric_limits<int>::min()) {
        return after_eq;
      }
    }
    int last = std::numeric_limits<int>::min();
    for (size_t i = 0; i < s.size(); ++i) {
      if (std::isdigit(static_cast<unsigned char>(s[i]))) {
        const int v = first_int_from(s, i);
        if (v != std::numeric_limits<int>::min()) {
          last = v;
          while (i < s.size() && std::isdigit(static_cast<unsigned char>(s[i]))) {
            ++i;
          }
        }
      }
    }
    return last;
  }

  static std::string escape_one_line(const std::string &s) {
    std::string out;
    for (char c : s) {
      if (c == '\n') {
        out += "\\n";
      } else if (c == '\r') {
        out += "\\r";
      } else {
        out += c;
      }
    }
    return out.substr(0, 300);
  }

  std::string effective_model_path() const {
    return model_override_.empty() ? manifest_.model_path : model_override_;
  }

  ManifestVerifier verifier_;
  Manifest manifest_;
  std::string model_override_;
  int threads_;
  int ctx_size_;
  int port_;
  int max_tokens_;
  LlamaContext llama_;
};

}  // namespace strict
}  // namespace aos

int main(int argc, char **argv) {
  using namespace aos::strict;
  std::string manifest_path = kDefaultManifestPath;
  std::string model_override;
  bool status_mode = false;
  bool quality_gate = false;
  int threads = env_int("AOS_MODEL_THREADS", 8, 1, 64);
  int ctx_size = env_int("AOS_MODEL_CTX", 2048, 256, 32768);
  int port = kListenPort;
  int max_tokens = env_int("AOS_MODEL_MAX_TOKENS", 256, 16, 512);

  for (int i = 1; i < argc; ++i) {
    const std::string arg = argv[i];
    auto next_value = [&](const char *flag) -> std::string {
      if (i + 1 >= argc) {
        std::cerr << "missing value after " << flag << std::endl;
        std::exit(2);
      }
      return argv[++i];
    };
    if (arg == "--status") {
      status_mode = true;
    } else if (arg == "--quality-gate") {
      quality_gate = true;
    } else if (arg == "--manifest") {
      manifest_path = next_value("--manifest");
    } else if (arg == "--model") {
      model_override = next_value("--model");
    } else if (arg == "--threads") {
      threads = std::min(64, std::max(1, std::stoi(next_value("--threads"))));
    } else if (arg == "--ctx") {
      ctx_size = std::min(32768, std::max(256, std::stoi(next_value("--ctx"))));
    } else if (arg == "--port") {
      port = std::min(65535, std::max(1, std::stoi(next_value("--port"))));
    } else if (arg == "--help" || arg == "-h") {
      std::cout << "aos-strict-inference [--status] [--quality-gate] [--manifest PATH] "
                   "[--model PATH] [--threads N] [--ctx N] [--port N]\n"
                << "  listen: " << kListenAddr << ":" << kListenPort
                << " (loopback only)\n";
      return 0;
    } else {
      std::cerr << "unknown option: " << arg << std::endl;
      return 2;
    }
  }

  StrictInferenceDaemon daemon(manifest_path, model_override, threads, ctx_size, port,
                               max_tokens);
  if (status_mode) {
    return daemon.status_mode();
  }
  if (quality_gate) {
    return daemon.quality_gate();
  }
  return daemon.serve();
}
