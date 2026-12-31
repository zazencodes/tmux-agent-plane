// Native Antigravity presence and Codex process fixture. No models or credentials.
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

static volatile sig_atomic_t child = 0;

static void stop(int sig) {
    if (child > 0) kill(child, SIGTERM);
    _exit(128 + sig);
}

int main(int argc, char **argv) {
    const char *kind = strrchr(argv[0], '/');
    kind = kind ? kind + 1 : argv[0];
    const char *root = getenv("PLANE_NESTED_ROOT");
    const char *name = argc > 1 ? argv[argc - 1] : "codex";
    if (strcmp(kind, "codex") == 0) {
        printf("\033]2;Fixture Codex\007");
        fflush(stdout);
        for (;;) pause();
    }
    const char *id = strcmp(name, "owner-one") == 0
        ? "11111111-1111-4111-8111-111111111111"
        : "22222222-2222-4222-8222-222222222222";
    char path[4096], marker[4096];
    snprintf(path, sizeof(path), "%s/.gemini/antigravity-cli/presence/%s.lock", getenv("HOME"), id);
    int presence = open(path, O_CREAT | O_RDWR, 0600);
    if (presence < 0) return 1;
    signal(SIGHUP, stop);
    signal(SIGTERM, stop);
    snprintf(path, sizeof(path), "%s/%s.child", root, name);
    snprintf(marker, sizeof(marker), "%s/%s.pid", root, name);
    for (;;) {
        if (access(path, F_OK) == 0 && child == 0) {
            child = fork();
            if (child < 0) return 2;
            if (child == 0) {
                execlp("codex", "codex", "helper", (char *)NULL);
                _exit(3);
            }
            FILE *output = fopen(marker, "w");
            if (!output) return 4;
            fprintf(output, "%d", child);
            fclose(output);
        } else if (access(path, F_OK) != 0 && child > 0) {
            kill(child, SIGTERM);
            waitpid(child, NULL, 0);
            child = 0;
            if (unlink(marker) != 0) return 5;
        }
        usleep(50000);
    }
}
