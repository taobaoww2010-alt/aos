/*
 * aos-tls-fixture — 包 H2 TLS 门禁最小服务端（**测试 fixture，不进 rootfs tar**）
 *
 * 用法（严格）：
 *   aos-tls-fixture --port <N> --cert <pem> --key <pem> --body <file>
 *
 * 语义：
 *   * 只 bind 127.0.0.1:<N>（拒绝 0.0.0.0）；监听就绪后 stdout 打印一行
 *     `TLS_FIXTURE_READY port=<N>` 并 fflush；
 *   * 顺序 accept；每条连接做 TLS 握手（服务端 SSL_VERIFY_NONE：只出示证书，不验客户端）；
 *     握手失败写 stderr `TLS_FIXTURE_HANDSHAKE_FAILED` 并继续接受下一条（不退出）；
 *   * 握手后读请求头直到空行（上限 64 KiB，忽略路径），回固定响应：
 *       HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: <len>\r\nConnection: close\r\n\r\n<body bytes>
 *   * SIGTERM / SIGINT：退出。
 *
 * 编译：build/agent-core/build-tls-fixture.sh（cross2 GCC 15.2.0 严格链 + OpenSSL 3.5.10 静态件）。
 * 本文件只依赖 libc + 严格链自编 OpenSSL 静态件 + POSIX。
 */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

#include <openssl/err.h>
#include <openssl/ssl.h>

#define FIX_HDR_MAX 65536
#define FIX_IO_TIMEOUT_S 5

static volatile sig_atomic_t g_stop = 0;

static void on_signal(int sig)
{
    (void)sig;
    g_stop = 1;
}

static void die(const char *msg)
{
    fprintf(stderr, "TLS_FIXTURE_FAIL: %s\n", msg);
    exit(1);
}

static void usage(void)
{
    fprintf(stderr, "usage: aos-tls-fixture --port <N> --cert <pem> --key <pem> --body <file>\n");
}

static unsigned char *read_all(const char *path, size_t *out_len)
{
    FILE *f = fopen(path, "rb");
    unsigned char *buf;
    long sz;
    if (f == NULL) return NULL;
    if (fseek(f, 0, SEEK_END) != 0) { fclose(f); return NULL; }
    sz = ftell(f);
    if (sz < 0 || sz > 64L * 1024L * 1024L) { fclose(f); return NULL; }
    rewind(f);
    buf = malloc((size_t)sz + 1u);
    if (buf == NULL) { fclose(f); return NULL; }
    if (sz > 0 && fread(buf, 1, (size_t)sz, f) != (size_t)sz) { free(buf); fclose(f); return NULL; }
    fclose(f);
    buf[sz] = '\0';
    *out_len = (size_t)sz;
    return buf;
}

static int write_all_ssl(SSL *ssl, const void *buf, size_t len)
{
    const unsigned char *p = buf;
    size_t done = 0;
    while (done < len) {
        int r = SSL_write(ssl, p + done, (int)(len - done > 16384u ? 16384u : (len - done)));
        if (r <= 0) {
            int e = SSL_get_error(ssl, r);
            if (e == SSL_ERROR_WANT_READ || e == SSL_ERROR_WANT_WRITE) continue;
            if (e == SSL_ERROR_SYSCALL && errno == EINTR) continue;
            return -1;
        }
        done += (size_t)r;
    }
    return 0;
}

int main(int argc, char **argv)
{
    long port = -1;
    const char *cert = NULL, *key = NULL, *body_path = NULL;
    unsigned char *body = NULL;
    size_t body_len = 0;
    SSL_CTX *ctx = NULL;
    int srv = -1, one = 1;
    struct sockaddr_in addr;
    struct sigaction sa;

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--port") == 0 && i + 1 < argc) {
            char *endp = NULL;
            port = strtol(argv[++i], &endp, 10);
            if (endp == argv[i] || *endp != '\0') { usage(); die("bad --port"); }
        } else if (strcmp(argv[i], "--cert") == 0 && i + 1 < argc) {
            cert = argv[++i];
        } else if (strcmp(argv[i], "--key") == 0 && i + 1 < argc) {
            key = argv[++i];
        } else if (strcmp(argv[i], "--body") == 0 && i + 1 < argc) {
            body_path = argv[++i];
        } else {
            usage();
            die("unknown or incomplete argument");
        }
    }
    if (port < 1 || port > 65535 || cert == NULL || key == NULL || body_path == NULL) {
        usage();
        die("missing required args");
    }

    body = read_all(body_path, &body_len);
    if (body == NULL) die("cannot read --body file");

    SSL_library_init();
    SSL_load_error_strings();
    ctx = SSL_CTX_new(TLS_server_method());
    if (ctx == NULL) die("SSL_CTX_new failed");
    if (SSL_CTX_set_min_proto_version(ctx, TLS1_2_VERSION) != 1) die("set_min_proto_version failed");
    SSL_CTX_set_verify(ctx, SSL_VERIFY_NONE, NULL); /* fixture：只出示证书，不验客户端 */
    if (SSL_CTX_use_certificate_chain_file(ctx, cert) != 1) die("load --cert failed");
    if (SSL_CTX_use_PrivateKey_file(ctx, key, SSL_FILETYPE_PEM) != 1) die("load --key failed");
    if (SSL_CTX_check_private_key(ctx) != 1) die("cert/key mismatch");

    srv = socket(AF_INET, SOCK_STREAM, 0);
    if (srv < 0) die("socket failed");
    setsockopt(srv, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons((uint16_t)port);
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK); /* 只绑 127.0.0.1 */
    if (bind(srv, (struct sockaddr *)&addr, sizeof(addr)) != 0) die("bind 127.0.0.1 failed");
    if (listen(srv, 32) != 0) die("listen failed");

    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = on_signal;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = 0; /* 不设 SA_RESTART：accept 被信号打断返回 EINTR */
    sigaction(SIGTERM, &sa, NULL);
    sigaction(SIGINT, &sa, NULL);
    signal(SIGPIPE, SIG_IGN);

    printf("TLS_FIXTURE_READY port=%ld\n", port);
    fflush(stdout);

    while (!g_stop) {
        int c = accept(srv, NULL, NULL);
        SSL *ssl;
        struct timeval tv;
        char hdr[FIX_HDR_MAX];
        size_t hlen = 0;
        int head_done = 0;
        char preset[512];
        int plen;

        if (c < 0) {
            if (errno == EINTR) continue;
            if (errno == ECONNABORTED) continue;
            break;
        }
        tv.tv_sec = FIX_IO_TIMEOUT_S;
        tv.tv_usec = 0;
        setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
        setsockopt(c, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
        ssl = SSL_new(ctx);
        if (ssl == NULL) { close(c); continue; }
        SSL_set_fd(ssl, c);
        if (SSL_accept(ssl) != 1) {
            fprintf(stderr, "TLS_FIXTURE_HANDSHAKE_FAILED\n");
            fflush(stderr);
            ERR_clear_error();
            SSL_free(ssl);
            close(c);
            continue; /* 握手失败继续循环，不退出 */
        }
        while (!head_done && hlen + 1 < sizeof(hdr)) {
            int r = SSL_read(ssl, hdr + hlen, (int)(sizeof(hdr) - 1 - hlen));
            if (r <= 0) {
                int e = SSL_get_error(ssl, r);
                if (e == SSL_ERROR_WANT_READ || e == SSL_ERROR_WANT_WRITE) continue;
                break;
            }
            hlen += (size_t)r;
            hdr[hlen] = '\0';
            if (strstr(hdr, "\r\n\r\n") != NULL || strstr(hdr, "\n\n") != NULL) head_done = 1;
        }
        plen = snprintf(preset, sizeof(preset),
                        "HTTP/1.1 200 OK\r\n"
                        "Content-Type: text/html; charset=utf-8\r\n"
                        "Content-Length: %zu\r\n"
                        "Connection: close\r\n"
                        "\r\n",
                        body_len);
        if (plen > 0 && (size_t)plen < sizeof(preset)) {
            if (write_all_ssl(ssl, preset, (size_t)plen) == 0) {
                (void)write_all_ssl(ssl, body, body_len);
            }
        }
        SSL_shutdown(ssl);
        SSL_free(ssl);
        close(c);
    }
    close(srv);
    SSL_CTX_free(ctx);
    free(body);
    return 0;
}
