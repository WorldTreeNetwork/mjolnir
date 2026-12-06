/* Local spike only. Accept one fixed-size synthetic environment value. */
#include <arpa/inet.h>
#include <stdint.h>
#include <sys/socket.h>
#include <sys/time.h>

struct spike_sockaddr_vm {
    sa_family_t family;
    uint16_t reserved;
    uint32_t port, cid;
    unsigned char padding[4];
};

static int receive_fixture(void) {
    const char *mode = getenv("SPIKE_MODE");
    if (!mode || !strcmp(mode, "none")) return 0;

    int fd;
    if (!strcmp(mode, "vsock")) {
        struct spike_sockaddr_vm host = {.family = AF_VSOCK, .port = 5100, .cid = 2};
        struct timeval timeout = {.tv_sec = 1};
        fd = socket(AF_VSOCK, SOCK_STREAM | SOCK_CLOEXEC, 0);
        if (fd < 0 || setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout)) ||
            setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout)) ||
            connect(fd, (struct sockaddr *)&host, sizeof(host))) return -1;
    } else if (!strcmp(mode, "blk")) {
        fd = open("/dev/vda", O_RDONLY | O_CLOEXEC);
        if (fd < 0) return -1;
    } else return -1;

    /* Network-order length followed by 64 lowercase hex digits. */
    unsigned char frame[4 + 64];
    size_t off = 0;
    while (off < sizeof(frame)) {
        ssize_t n = read(fd, frame + off, sizeof(frame) - off);
        if (n <= 0) return -1;
        off += n;
    }
    close(fd);
    uint32_t len;
    memcpy(&len, frame, sizeof(len));
    if (ntohl(len) != 64) return -1;
    char value[65] = {0};
    memcpy(value, frame + 4, 64);
    if (strspn(value, "0123456789abcdef") != 64) return -1;
    return setenv("SPIKE_FIXTURE", value, 1);
}
