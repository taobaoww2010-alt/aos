/*
 * aos-ipc-probe —— G5 真机端到端 QA 用的最小 NDJSON IPC 注入器。
 *
 * 严格链纯 libc（cross2 GCC 15.2.0 + sysroot-p6，NEEDED 仅 libc.so.6），
 * 由 build-ipc-probe.sh 编译。只在测试时上传到真机 /tmp 执行，
 * **不进 rootfs 清单**（AOS_TUI_NETWORK_PATHS.txt / EXPECTED_PATHS 不变）。
 *
 * 用法：aos-ipc-probe <unix-socket> <json-line> [wait-secs]
 *  1) 连 <unix-socket>；
 *  2) 先发 {"type":"Subscribe","name":"qa-probe"} 订阅广播；
 *  3) 再发 <json-line>（一行一个 JSON 对象，与 aos-ipc client.rs::send 同口径）；
 *  4) 读 wait-secs 秒广播，逐行打印 PROBE_EVENT，便于门禁断言 AgentReply/CopilotState。
 *
 * 典型：<sock=/run/aos/aos/ipc.sock>
 *   {"type":"AgentPrompt","text":"先提醒我 巡检开始，然后提醒我 巡检完成"}
 */
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/select.h>
#include <unistd.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int send_line(int fd, const char *s) {
    size_t n = strlen(s);
    if (write(fd, s, n) != (ssize_t)n) return -1;
    return write(fd, "\n", 1) == 1 ? 0 : -1;
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: aos-ipc-probe <sock> <json-line> [wait-secs]\n");
        return 2;
    }
    int wait = argc > 3 ? atoi(argv[3]) : 5;
    if (wait < 0 || wait > 60) wait = 5;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) { perror("socket"); return 1; }
    struct sockaddr_un a;
    memset(&a, 0, sizeof(a));
    a.sun_family = AF_UNIX;
    strncpy(a.sun_path, argv[1], sizeof(a.sun_path) - 1);
    if (connect(fd, (struct sockaddr *)&a, sizeof(a)) < 0) { perror("connect"); return 1; }
    if (send_line(fd, "{\"type\":\"Subscribe\",\"name\":\"qa-probe\"}") < 0) {
        perror("subscribe"); return 1;
    }
    if (send_line(fd, argv[2]) < 0) { perror("send"); return 1; }
    printf("PROBE_SENT %s\n", argv[2]);
    fflush(stdout);
    char buf[4096];
    size_t used = 0;
    for (int elapsed = 0; elapsed < wait; elapsed++) {
        fd_set rf;
        FD_ZERO(&rf);
        FD_SET(fd, &rf);
        struct timeval tv = {1, 0};
        if (select(fd + 1, &rf, NULL, NULL, &tv) > 0) {
            if (used >= sizeof(buf) - 1) used = 0;
            ssize_t n = read(fd, buf + used, sizeof(buf) - used - 1);
            if (n <= 0) break;
            used += (size_t)n;
            buf[used] = 0;
            size_t start = 0;
            for (size_t i = 0; i < used; i++) {
                if (buf[i] == '\n') {
                    buf[i] = 0;
                    printf("PROBE_EVENT %s\n", buf + start);
                    fflush(stdout);
                    start = i + 1;
                }
            }
            if (start > 0) {
                memmove(buf, buf + start, used - start);
                used -= start;
            }
        }
    }
    close(fd);
    return 0;
}
