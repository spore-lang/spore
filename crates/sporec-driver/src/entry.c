#include <inttypes.h>
#include <stdio.h>

extern int32_t spore_main(int64_t *out);

int main(int argc, char **argv) {
    if (argc > 1) {
        fputs("standalone scripts do not accept arguments\n", stderr);
        return 2;
    }
    int64_t value;
    if (spore_main(&value) != 0) {
        fputs("native arithmetic outside the signed 64-bit domain\n", stderr);
        return 1;
    }
#if defined(SPORE_INT)
    int written = printf("%" PRId64 "\n", value);
#elif defined(SPORE_BOOL)
    int written = puts(value ? "true" : "false");
#elif defined(SPORE_UNIT)
    int written = puts("()");
#endif
    return written < 0 || fflush(stdout) != 0;
}
