#include <GLES2/gl2.h>
#include <libweston/libweston.h>
#include <stdio.h>

static void sample(struct wl_listener *listener, void *data) {
    struct timespec start, end;
    unsigned char rgba[4] = {0};
    clock_gettime(CLOCK_MONOTONIC, &start);
    glReadPixels(625, 520, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, rgba);
    clock_gettime(CLOCK_MONOTONIC, &end);
    fprintf(stderr, "sample %ld %ld %d %d %d\n", start.tv_sec * 1000000 + start.tv_nsec / 1000,
            (end.tv_sec - start.tv_sec) * 1000000 + (end.tv_nsec - start.tv_nsec) / 1000,
            256 * rgba[1] + ((rgba[1] & 1) ? 255 - rgba[0] : rgba[0]), rgba[2], glGetError());
}

int wet_module_init(struct weston_compositor *compositor, int *argc, char **argv) {
    static struct wl_listener frame = {.notify = sample};
    struct weston_output *output;
    wl_list_for_each(output, &compositor->output_list, link) {
        wl_signal_add(&output->frame_signal, &frame);
        return 0;
    }
    return -1;
}
