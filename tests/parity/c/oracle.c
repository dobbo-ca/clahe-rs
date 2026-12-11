/*
 * Test oracle around the unchanged Graphics Gems IV clahe.c (upstream/clahe.c).
 * Built twice: with -DBYTE_IMAGE (8-bit pixels) and without (16-bit pixels, 12-bit range).
 *
 *   oracle -gen DIR        write the parity inputs (DIR/<name>.case)
 *   oracle IN OUT          run CLAHE on every IN/*.case of this build's pixel size and write
 *                          OUT/<name>.out (the pixels) or OUT/<name>.err (an error token)
 *   oracle -bench          time CLAHE on the bench images (tests/parity/bench.sh)
 *
 * A .case file is one text line "bits width height min max nrx nry bins clipbits" (clipbits:
 * the IEEE-754 bits of the f32 clip limit) and then width*height little-endian pixels.
 * The Rust side is examples/oracle.rs and examples/bench.rs; docs/parity.md describes both.
 */
#include <dirent.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "upstream/clahe.c"

static uint64_t rng_state;
static uint64_t rng(void) {
    rng_state ^= rng_state << 13;
    rng_state ^= rng_state >> 7;
    rng_state ^= rng_state << 17;
    return rng_state;
}

static int write_case(const char *dir, int idx, unsigned bits, unsigned w, unsigned h,
                      unsigned min, unsigned max, unsigned nrx, unsigned nry, unsigned bins,
                      float clip, unsigned pattern) {
    char path[4096];
    uint32_t clipbits;
    unsigned span = max > min ? max - min + 1 : 1;
    memcpy(&clipbits, &clip, 4);
    snprintf(path, sizeof path, "%s/c%04d-u%u.case", dir, idx, bits);
    FILE *f = fopen(path, "wb");
    if (!f) return -1;
    fprintf(f, "%u %u %u %u %u %u %u %u %u\n", bits, w, h, min, max, nrx, nry, bins, clipbits);
    for (unsigned y = 0; y < h; y++) {
        for (unsigned x = 0; x < w; x++) {
            unsigned v;
            switch (pattern) {
            case 0: v = rng() % span; break;                                   /* uniform */
            case 1: v = (unsigned)((uint64_t)x * span / (w + 1)); break;       /* gradient */
            case 2: v = rng() % 50 == 0 ? rng() % span : span / 3; break;      /* flat, sparse noise */
            case 3: v = ((x / 7 + y / 5) & 1) ? span - 1 : span / 8; break;   /* two levels */
            default: v = (unsigned)(((uint64_t)x * span / (w + 1) + rng() % (span / 4 + 1)) % span);
            }
            v += min;
            if (bits == 8) {
                unsigned char b = (unsigned char)v;
                fwrite(&b, 1, 1, f);
            } else {
                unsigned char b[2] = {(unsigned char)(v & 0xff), (unsigned char)(v >> 8)};
                fwrite(b, 1, 2, f);
            }
        }
    }
    return fclose(f);
}

static int gen(const char *dir) {
    static const unsigned bins_list[] = {0, 1, 2, 3, 7, 16, 64, 100, 128, 256, 1000, 4096};
    static const float clip_list[] = {-1.0f, 0.0f, 0.5f, 0.99f, 1.0f, 1.01f, 1.5f, 2.0f, 2.0f,
                                      2.5f, 3.0f, 3.0f, 4.0f, 4.0f, 8.0f, 40.0f, 1e6f};
    int idx = 0;
    rng_state = 0x2545F4914F6CDD1DULL;
    /* Fixed cases: realistic sizes, one-pixel-wide regions, and AHE (clip 0) where the fixed
     * 16384 limit still clips (65536 pixels in 4 bins). */
    if (write_case(dir, idx++, 8, 512, 512, 0, 255, 8, 8, 256, 2.0f, 4)) return 1;
    if (write_case(dir, idx++, 16, 512, 512, 0, 4095, 8, 8, 4096, 2.0f, 4)) return 1;
    if (write_case(dir, idx++, 16, 640, 480, 100, 3000, 16, 16, 128, 3.0f, 0)) return 1;
    if (write_case(dir, idx++, 8, 3, 4, 0, 255, 3, 2, 128, 2.0f, 0)) return 1;
    if (write_case(dir, idx++, 8, 16, 32, 0, 255, 16, 16, 128, 2.0f, 0)) return 1;
    if (write_case(dir, idx++, 8, 512, 512, 0, 255, 2, 2, 4, 0.0f, 0)) return 1;
    if (write_case(dir, idx++, 16, 512, 512, 0, 4095, 2, 2, 4, -1.0f, 1)) return 1;
    while (idx < 800) {
        unsigned bits = rng() % 2 ? 16 : 8;
        unsigned top = bits == 8 ? 255 : 4095;
        unsigned n[2], s[2], dim[2];
        for (int a = 0; a < 2; a++) {
            unsigned r = rng() % 40;
            n[a] = r == 0 ? 1 : r == 1 ? 17 : r == 2 ? 20 : 2 + rng() % 15;
            /* Region height 1 crashes clahe.c on LP64 (docs/c-differences.md): heights from 2. */
            s[a] = 1 + a + rng() % 24;
            if (rng() % 30 == 0) s[a] = 33 + rng() % 40;
            dim[a] = n[a] * s[a] + (rng() % 40 == 0 ? 1 : 0);
        }
        unsigned min = rng() % (top / 4);
        unsigned max = min + 1 + rng() % (top - min);
        if (rng() % 40 == 0) max = min - (min > 0 && rng() % 2);
        unsigned bins = bins_list[rng() % (sizeof bins_list / sizeof bins_list[0])];
        /* clahe.c divides by zero for 8-bit, one bin and the range 0..=255 (docs/c-differences.md). */
        if (bits == 8 && bins == 1 && max - min == 255) bins = 2;
        float clip = clip_list[rng() % (sizeof clip_list / sizeof clip_list[0])];
        if (write_case(dir, idx++, bits, dim[0], dim[1], min, max, n[0], n[1], bins, clip, rng() % 5))
            return 1;
    }
    printf("%d cases\n", idx);
    return 0;
}

static const char *token(int rc) {
    switch (rc) {
    case -1: case -2: return "too-many-regions";
    case -3: case -4: return "not-multiple";
    case -5: case -6: return "invalid-range";
    case -7: return "too-few-regions";
    case -8: return "out-of-memory";
    default: return "other";
    }
}

static void write_file(const char *path, const void *data, size_t len) {
    FILE *f = fopen(path, "wb");
    if (!f || fwrite(data, 1, len, f) != len || fclose(f)) {
        perror(path);
        exit(2);
    }
}

/* One case in a child process: clahe.c loops forever when the clip limit cannot hold a region,
 * so a child that is still running after 2 s is reported as "clip-stall". */
static int run_case(const char *in, const char *out, const char *name) {
    char path[4096];
    unsigned bits, w, h, min, max, nrx, nry, bins, clipbits;
    float clip;
    snprintf(path, sizeof path, "%s/%s", in, name);
    FILE *f = fopen(path, "rb");
    if (!f) return -1;
    if (fscanf(f, "%u %u %u %u %u %u %u %u %u", &bits, &w, &h, &min, &max, &nrx, &nry, &bins,
               &clipbits) != 9 || fgetc(f) != '\n') {
        fclose(f);
        return -1;
    }
    if (bits != 8 * sizeof(kz_pixel_t)) {
        fclose(f);
        return 0;
    }
    size_t len = (size_t)w * h * sizeof(kz_pixel_t);
    kz_pixel_t *img = malloc(len ? len : 1);
    if (!img || fread(img, 1, len, f) != len) {
        fclose(f);
        return -1;
    }
    fclose(f);
    memcpy(&clip, &clipbits, 4);
    size_t stem = strlen(name) - strlen(".case");
    char base[4096];
    snprintf(base, sizeof base, "%s/%.*s", out, (int)stem, name);

    pid_t pid = fork();
    if (pid < 0) return -1;
    if (pid == 0) {
        alarm(2);
        int rc = CLAHE(img, w, h, (kz_pixel_t)min, (kz_pixel_t)max, nrx, nry, bins, clip);
        if (rc < 0) {
            snprintf(path, sizeof path, "%s.err", base);
            write_file(path, token(rc), strlen(token(rc)));
        } else {
            snprintf(path, sizeof path, "%s.out", base);
            write_file(path, img, len);
        }
        _exit(0);
    }
    int st;
    free(img);
    if (waitpid(pid, &st, 0) < 0) return -1;
    if (WIFEXITED(st) && WEXITSTATUS(st) == 0) return 0;
    const char *t = WIFSIGNALED(st) && WTERMSIG(st) == SIGALRM ? "clip-stall" : "crash";
    snprintf(path, sizeof path, "%s.err", base);
    write_file(path, t, strlen(t));
    return 0;
}

static int cmp_name(const void *a, const void *b) {
    return strcmp(*(char *const *)a, *(char *const *)b);
}

static int run_dir(const char *in, const char *out) {
    DIR *d = opendir(in);
    if (!d) return 1;
    char **names = NULL;
    size_t n = 0;
    struct dirent *e;
    while ((e = readdir(d))) {
        size_t l = strlen(e->d_name);
        if (l > 5 && strcmp(e->d_name + l - 5, ".case") == 0) {
            names = realloc(names, (n + 1) * sizeof *names);
            names[n++] = strdup(e->d_name);
        }
    }
    closedir(d);
    qsort(names, n, sizeof *names, cmp_name);
    for (size_t i = 0; i < n; i++) {
        if (run_case(in, out, names[i])) {
            fprintf(stderr, "%s: cannot run\n", names[i]);
            return 1;
        }
    }
    return 0;
}

/* The bench images; examples/bench.rs makes the same pixels. */
static double now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e3 + t.tv_nsec / 1e6;
}

static void bench_one(const char *name, unsigned w, unsigned h, unsigned max, unsigned nr,
                      unsigned bins, float clip) {
    size_t n = (size_t)w * h;
    kz_pixel_t *src = malloc(n * sizeof *src), *img = malloc(n * sizeof *img);
    rng_state = 0x9E3779B97F4A7C15ULL;
    for (size_t i = 0; i < n; i++) {
        uint64_t x = i % w, y = i / w;
        src[i] = (kz_pixel_t)((x * (max + 1) / w / 2 + y * (max + 1) / h / 4 + rng() % (max / 4 + 1)) % (max + 1));
    }
    double best = 1e300;
    for (int it = 0; it < 7; it++) {
        memcpy(img, src, n * sizeof *img);
        double t0 = now_ms();
        if (CLAHE(img, w, h, 0, (kz_pixel_t)max, nr, nr, bins, clip) < 0) exit(3);
        double t = now_ms() - t0;
        if (t < best) best = t;
    }
    printf("%s %.3f\n", name, best);
    free(src);
    free(img);
}

static int bench(void) {
#ifdef BYTE_IMAGE
    bench_one("u8-2048x2048-8x8", 2048, 2048, 255, 8, 256, 2.0f);
    bench_one("u8-4096x4096-16x16", 4096, 4096, 255, 16, 128, 3.0f);
#else
    bench_one("u12-2048x2048-8x8", 2048, 2048, 4095, 8, 4096, 2.0f);
    bench_one("u12-4096x4096-16x16", 4096, 4096, 4095, 16, 1024, 3.0f);
#endif
    return 0;
}

int main(int argc, char **argv) {
    if (argc == 3 && strcmp(argv[1], "-gen") == 0) return gen(argv[2]);
    if (argc == 2 && strcmp(argv[1], "-bench") == 0) return bench();
    if (argc == 3) return run_dir(argv[1], argv[2]);
    fprintf(stderr, "usage: oracle -gen DIR | oracle IN OUT | oracle -bench\n");
    return 2;
}
