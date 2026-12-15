// Offscreen Core Animation strip atlas. See docs/vinyl-3d/renderer.md.
// Each band has a single tall texture. Contents rectangles select a frame
// without another rotation or filtering of already antialiased edges.
#import <Foundation/Foundation.h>
#import <QuartzCore/QuartzCore.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
enum { W = 1320, H = 720 };
typedef struct {
    size_t off, len;
} Span;
typedef struct {
    size_t count, step;
    Span *span;
    uint8_t *data;
} Track;
static CGColorSpaceRef cs;
static void releaseData(void *info, const void *data, size_t n) { free((void *)data); }
static id image(uint8_t *px, int w, int h) {
    CGDataProviderRef pr = CGDataProviderCreateWithData(NULL, px, w * h * 4, releaseData);
    CGImageRef im = CGImageCreate(w, h, 8, 32, 4 * w, cs, (CGBitmapInfo)kCGImageAlphaPremultipliedLast, pr, NULL, NO,
                                  kCGRenderingIntentDefault);
    CGDataProviderRelease(pr);
    return CFBridgingRelease(im);
}
static uint64_t get64(uint8_t **x) {
    uint64_t n;
    memcpy(&n, *x, 8);
    *x += 8;
    return n;
}
int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc < 2 || argc > 3) {
            fprintf(stderr, "usage: retained_cycle FILE [--verify]\n");
            return 2;
        }
        int band = 8;
        BOOL verify = argc == 3;
        if (verify && strcmp(argv[2], "--verify"))
            return 2;
        int fd = open(argv[1], O_RDONLY);
        struct stat st;
        if (fd < 0 || fstat(fd, &st) || st.st_size < 8 + W * H * 4 || st.st_size > 512 * 1024 * 1024)
            return 2;
        uint8_t *input = mmap(NULL, st.st_size, PROT_READ, MAP_PRIVATE, fd, 0);
        if (input == MAP_FAILED)
            return 2;
        close(fd);
        uint8_t *p = input;
        if (get64(&p) != W * H * 4)
            return 2;
        uint8_t *base = malloc(W * H * 4);
        memcpy(base, p, W * H * 4);
        p += W * H * 4;
        cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CALayer *root = [CALayer layer];
        root.frame = CGRectMake(0, 0, W, H);
        [CATransaction begin];
        [CATransaction setDisableActions:YES];
        Track tracks[2] = {0};
        int periods[] = {300, 33};
        NSMutableArray *lists = [NSMutableArray array];
        long bytes = 0;
        for (int k = 0; k < 2; k++) {
            Track *t = &tracks[k];
            if (input + st.st_size - p < 8)
                return 2;
            t->count = get64(&p);
            if (t->count > (size_t)(input + st.st_size - p) / sizeof(Span) || t->count > W * H)
                return 2;
            t->span = (Span *)p;
            p += sizeof(Span) * t->count;
            t->data = p;
            for (int i = 0; i < t->count; i++) {
                Span s = t->span[i];
                if (s.off >= W * H * 4 || s.off % 4 || s.len % 4 || s.len == 0 || s.len > W * 4 - s.off % (W * 4))
                    return 2;
                if (i && s.off < t->span[i - 1].off + t->span[i - 1].len)
                    return 2;
                memset(base + s.off, 0, s.len);
                t->step += s.len;
            }
            if (t->step * periods[k] > (size_t)(input + st.st_size - p))
                return 2;
            p += t->step * periods[k];
            for (int y = 0; y < H; y += band) {
                @autoreleasepool {
                    int x0 = W, x1 = 0, y0 = H, y1 = 0;
                    for (int i = 0; i < t->count; i++) {
                        Span s = t->span[i];
                        int row = s.off / 4 / W, x = s.off / 4 % W;
                        if (row >= y && row < y + band) {
                            x0 = MIN(x0, x);
                            x1 = MAX(x1, x + (int)s.len / 4);
                            y0 = MIN(y0, row);
                            y1 = MAX(y1, row + 1);
                        }
                    }
                    if (x1 <= x0)
                        continue;
                    int w = x1 - x0, h = y1 - y0;
                    bytes += (long)w * h * 4 * periods[k];
                    CALayer *l = [CALayer layer];
                    l.frame = CGRectMake(x0, H - y1, w, h);
                    [root addSublayer:l];
                    NSMutableArray *arr = [NSMutableArray array];
                    if (bytes > 256 * 1024 * 1024)
                        return 2;
                    uint8_t *atlas = calloc(w * h * periods[k], 4);
                    for (int f = 0; f < periods[k]; f++) {
                        uint8_t *tile = atlas + 4 * w * h * f;
                        uint8_t *src = t->data + f * t->step;
                        for (int i = 0; i < t->count; i++) {
                            Span s = t->span[i];
                            int row = s.off / 4 / W, x = s.off / 4 % W;
                            if (row >= y0 && row < y1)
                                memcpy(tile + 4 * ((row - y0) * w + x - x0), src, s.len);
                            src += s.len;
                        }
                        // Core Animation measures the crop from the opposite vertical edge.
                        [arr addObject:[NSValue valueWithRect:CGRectMake(0, (double)(periods[k] - 1 - f) / periods[k],
                                                                         1, 1. / periods[k])]];
                    }
                    l.contents = image(atlas, w, h * periods[k]);
                    l.contentsRect = [arr[0] rectValue];
                    l.magnificationFilter = kCAFilterNearest;
                    l.minificationFilter = kCAFilterNearest;
                    [lists addObject:arr];
                }
            }
        }
        if (p != input + st.st_size)
            return 2;
        root.contents = image(base, W, H);
        [CATransaction commit];
        fprintf(stderr, "planes=%lu backing=%ld\n", lists.count, bytes);
        // Exercise the same source rectangles deterministically. A detached layer
        // tree does not measure display-server playback or presentation timing.
        if (verify) {
            int bad = 0;
            long diff = 0;
            uint8_t *want = malloc(W * H * 4);
            memcpy(want, input + 8, W * H * 4);
            CGContextRef c =
                CGBitmapContextCreate(NULL, W, H, 8, W * 4, cs, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
            for (int f = 300; f < 3600; f++) {
                @autoreleasepool {
                    [CATransaction begin];
                    [CATransaction setDisableActions:YES];
                    for (int j = 0; j < lists.count; j++) {
                        NSArray *values = lists[j];
                        root.sublayers[j].contentsRect = [values[f % values.count] rectValue];
                    }
                    [CATransaction commit];
                    CGContextClearRect(c, root.bounds);
                    [root renderInContext:c];
                    CGContextFlush(c);
                    for (int k = 0; k < 2; k++) {
                        Track t = tracks[k];
                        uint8_t *src = t.data + (f % periods[k]) * t.step;
                        for (int j = 0; j < t.count; j++) {
                            Span s = t.span[j];
                            memcpy(want + s.off, src, s.len);
                            src += s.len;
                        }
                    }
                    uint8_t *out = CGBitmapContextGetData(c);
                    if (memcmp(want, out, W * H * 4)) {
                        bad++;
                        for (int j = 0; j < W * H * 4; j++)
                            diff += want[j] != out[j];
                    }
                }
            }
            fprintf(stderr, "bad=%d/3300 bytes=%ld\n", bad, diff);
            return bad != 0;
        }
        munmap(input, st.st_size);
        double start = CACurrentMediaTime() + 0.1;
        for (int j = 0; j < lists.count; j++) {
            NSArray *values = lists[j];
            CAKeyframeAnimation *a = [CAKeyframeAnimation animationWithKeyPath:@"contentsRect"];
            a.calculationMode = kCAAnimationDiscrete;
            a.values = values;
            a.duration = values.count / 60.;
            a.beginTime = start;
            a.repeatCount = HUGE_VALF;
            [root.sublayers[j] addAnimation:a forKey:@"cycle"];
        }
        [CATransaction flush];
        fprintf(stderr, "installed %lu\n", root.sublayers.count);
        [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:45]];
        fprintf(stderr, "still retained %lu\n", root.sublayers.count);
    }
}
