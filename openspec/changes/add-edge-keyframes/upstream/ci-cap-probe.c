/* Two isolated child capset probes. Parent never drops its bounding set.
 * Child "subset": requested virtiofsd mask intersected with initial permitted.
 * Child "dac": that subset plus CAP_DAC_READ_SEARCH.
 * Each child alarms at 10s. No capability is granted by this program.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

#define CAP_VERSION_3 0x20080522
#define CAP_DAC_READ_SEARCH 2
/* Observed virtiofsd/libcap-ng drops: CAP_CHOWN (0) through CAP_CHECKPOINT_RESTORE (40). */
#define DROP_LAST 40
/* CHOWN|DAC_OVERRIDE|DAC_READ_SEARCH|FOWNER|FSETID|SETGID|SETUID|MKNOD|SETFCAP */
#define REQ_MASK ((1u<<0)|(1u<<1)|(1u<<2)|(1u<<3)|(1u<<4)|(1u<<6)|(1u<<7)|(1u<<27)|(1u<<31))

struct cap_header { uint32_t version; int pid; };
struct cap_data { uint32_t effective; uint32_t permitted; uint32_t inheritable; };

static void dump_status(const char *tag) {
    FILE *f = fopen("/proc/self/status", "r");
    char line[256];
    printf("STATUS %s pid=%d\n", tag, (int)getpid());
    if (!f) { printf("STATUS_OPEN_ERR %d\n", errno); return; }
    while (fgets(line, sizeof line, f)) {
        if (strncmp(line, "Cap", 3) == 0 || strncmp(line, "Uid:", 4) == 0 ||
            strncmp(line, "Gid:", 4) == 0 || strncmp(line, "NoNewPrivs:", 11) == 0 ||
            strncmp(line, "Seccomp:", 8) == 0)
            fputs(line, stdout);
    }
    fclose(f);
    fflush(stdout);
}

static int capget2(struct cap_data d[2]) {
    struct cap_header h = { .version = CAP_VERSION_3, .pid = 0 };
    memset(d, 0, sizeof(*d) * 2);
    return syscall(SYS_capget, &h, d);
}

static int capset2(const struct cap_data d[2]) {
    struct cap_header h = { .version = CAP_VERSION_3, .pid = 0 };
    return syscall(SYS_capset, &h, d);
}

static void drop_bounding(void) {
    int i;
    for (i = 0; i <= DROP_LAST; i++) {
        int rc = prctl(PR_CAPBSET_DROP, i, 0, 0, 0);
        printf("DROP i=%d rc=%d errno=%d\n", i, rc, rc == 0 ? 0 : errno);
    }
    fflush(stdout);
}

static int child_main(const char *which, int add_dac) {
    struct cap_data before[2], after[2], req[2];
    uint32_t initial, subset, mask;
    int rc;
    alarm(10);
    printf("CHILD_BEGIN %s pid=%d ppid=%d\n", which, (int)getpid(), (int)getppid());
    dump_status("initial");
    if (capget2(before) != 0) {
        printf("CAPGET_FAIL errno=%d\n", errno);
        return 2;
    }
    initial = before[0].permitted;
    subset = REQ_MASK & initial;
    mask = add_dac ? (subset | (1u << CAP_DAC_READ_SEARCH)) : subset;
    printf("INITIAL_PERM_LO=%08x EFF_LO=%08x INH_LO=%08x\n",
           before[0].permitted, before[0].effective, before[0].inheritable);
    printf("INITIAL_PERM_HI=%08x REQ=%08x SUBSET=%08x MASK=%08x ADD_DAC=%d\n",
           before[1].permitted, REQ_MASK, subset, mask, add_dac);
    drop_bounding();
    dump_status("after_bounding_drop");
    memset(req, 0, sizeof req);
    req[0].effective = mask;
    req[0].permitted = mask;
    req[0].inheritable = 0;
    errno = 0;
    rc = capset2(req);
    printf("CAPSET rc=%d errno=%d mask=%08x\n", rc, rc == 0 ? 0 : errno, mask);
    if (capget2(after) == 0) {
        printf("AFTER_PERM_LO=%08x EFF_LO=%08x INH_LO=%08x\n",
               after[0].permitted, after[0].effective, after[0].inheritable);
    } else {
        printf("AFTER_CAPGET_FAIL errno=%d\n", errno);
    }
    dump_status("final");
    printf("CHILD_END %s\n", which);
    fflush(stdout);
    return 0;
}

int main(void) {
    pid_t a, b;
    int st;
    printf("DEADLINE_EACH_CHILD_S 10\n");
    printf("LABEL reconstructed container; children isolated by fork from undropped parent\n");
    dump_status("parent_before");
    a = fork();
    if (a == 0) _exit(child_main("subset", 0));
    if (a < 0) { perror("fork_subset"); return 1; }
    if (waitpid(a, &st, 0) < 0) perror("wait_subset");
    printf("PARENT_WAIT subset pid=%d status=%d\n", (int)a, st);
    dump_status("parent_after_subset_child");
    b = fork();
    if (b == 0) _exit(child_main("subset_plus_dac_read_search", 1));
    if (b < 0) { perror("fork_dac"); return 1; }
    if (waitpid(b, &st, 0) < 0) perror("wait_dac");
    printf("PARENT_WAIT dac pid=%d status=%d\n", (int)b, st);
    dump_status("parent_after_both");
    fflush(stdout);
    return 0;
}
