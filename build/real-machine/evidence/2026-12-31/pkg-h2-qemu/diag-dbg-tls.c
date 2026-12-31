#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <sys/socket.h>
#include <openssl/ssl.h>
#include <openssl/err.h>
#include <openssl/x509v3.h>

static void dump_err(const char *tag) {
    unsigned long e;
    fprintf(stderr, "%s errq:\n", tag);
    while ((e = ERR_get_error()) != 0) {
        char b[256];
        ERR_error_string_n(e, b, sizeof(b));
        fprintf(stderr, "  %s\n", b);
    }
}

int main(int argc, char **argv) {
    if (argc < 4) { fprintf(stderr, "usage: %s host port cafile\n", argv[0]); return 2; }
    const char *host = argv[1];
    int port = atoi(argv[2]);
    const char *cafile = argv[3];
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_port = htons((uint16_t)port);
    inet_pton(AF_INET, host, &a.sin_addr);
    if (connect(fd, (struct sockaddr *)&a, sizeof(a)) != 0) { perror("connect"); return 3; }
    SSL_CTX *ctx = SSL_CTX_new(TLS_client_method());
    SSL_CTX_set_min_proto_version(ctx, TLS1_2_VERSION);
    SSL_CTX_set_verify(ctx, SSL_VERIFY_PEER, NULL);
    if (SSL_CTX_load_verify_locations(ctx, cafile, NULL) != 1) { dump_err("load_verify"); return 4; }
    SSL *ssl = SSL_new(ctx);
    X509_VERIFY_PARAM *p = SSL_get0_param(ssl);
    if (X509_VERIFY_PARAM_set1_ip_asc(p, host) != 1) { fprintf(stderr, "set1_ip_asc failed\n"); return 5; }
    SSL_set_fd(ssl, fd);
    SSL_set_connect_state(ssl);
    int r = SSL_do_handshake(ssl);
    fprintf(stderr, "SSL_do_handshake r=%d ssl_err=%d verify=%ld\n", r, SSL_get_error(ssl, r), (long)SSL_get_verify_result(ssl));
    if (r == 1) {
        fprintf(stderr, "OK proto=%s cipher=%s\n", SSL_get_version(ssl), SSL_get_cipher(ssl));
        SSL_shutdown(ssl);
    } else {
        dump_err("handshake");
    }
    return r == 1 ? 0 : 1;
}
